use google_youtube3::hyper_rustls;
use google_youtube3::{
    YouTube,
    common::NoToken,
    hyper_rustls::HttpsConnector,
    hyper_util::{
        client::legacy::{Client, connect::HttpConnector},
        rt::TokioExecutor,
    },
};
use std::fmt::Debug;
use tracing::{error, info, instrument, trace, warn};

mod metadata_utils;
pub mod playlist_metadata;
pub mod video_metadata;

use playlist_metadata::PlaylistMetadata;
use video_metadata::VideoMetadata;

#[derive(Debug)]
pub enum YoutubeMetadata {
    Track(VideoMetadata),
    Playlist(PlaylistMetadata),
}

const SINGLE_URI: &str = "https://youtube.com/watch?v=";
const PLAYLIST_URI: &str = "https://youtube.com/playlist?list=";

const PLAYLIST_CAP: u32 = 50;
/// The most items the YouTube API returns in one page.
const MAX_PAGE_SIZE: u32 = 50;

/// How many items to request in the next page, or `None` once `collected` reaches `n_items`.
fn next_page_size(collected: usize, n_items: u32) -> Option<u32> {
    let remaining = (n_items as usize)
        .checked_sub(collected)
        .filter(|&r| r > 0)?;
    Some(remaining.min(MAX_PAGE_SIZE as usize) as u32)
}

#[derive(thiserror::Error, Debug)]
pub enum YoutubeError {
    #[error("Failed to extract video information from results.")]
    Conversion,

    #[error("Requested resource not found.")]
    NotFound,

    #[error("{0}")]
    Api(google_youtube3::Error),

    #[error("Invalid Youtube URL provided.")]
    Url,

    #[error("Unsupported Error: {0}")]
    Unsupported(String),
}

#[derive(Clone)]
pub struct YoutubeClient {
    api_key: String,
    client: YouTube<HttpsConnector<HttpConnector>>,
}

impl Debug for YoutubeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YoutubeClient")
            .field("client", &"<...>")
            .finish_non_exhaustive()
    }
}

impl YoutubeClient {
    pub fn new(api_key: &str) -> Self {
        let client = Client::builder(TokioExecutor::new());
        let connector = hyper_rustls::HttpsConnectorBuilder::new()
            .with_native_roots()
            .unwrap()
            .https_only()
            .enable_http1()
            .build();

        let client = client.build(connector);
        let hub = YouTube::new(client, NoToken);

        Self {
            api_key: api_key.to_string(),
            client: hub,
        }
    }

    #[instrument]
    pub async fn process_url(&self, url: &str) -> Result<YoutubeMetadata, YoutubeError> {
        trace!("Processing URL.");
        let parsed_url = url::Url::parse(url).map_err(|e| {
            trace!(err=%e, "Could not parse URL.");
            YoutubeError::Url
        })?;

        // Attempt to extract a video ID first
        if let Some(id) = Self::extract_video_id(&parsed_url) {
            trace!(video_id=%id, "URL designated as video.");
            let metadata = self.get_video_metadata(&id).await?;
            trace!(metadata=%metadata, "Video metadata retrieved.");
            return Ok(YoutubeMetadata::Track(metadata));
        }

        // Fallback to attempting to extract a playlist ID
        if let Some(id) = Self::extract_playlist_id(&parsed_url) {
            trace!(playlist_id=%id, "URL designated as playlist.");
            let metadata = self.get_playlist_metadata(&id).await?;
            trace!(metadata=%metadata, "Playlist metadata retrieved.");
            return Ok(YoutubeMetadata::Playlist(metadata));
        }

        // If neither worked, the URL format is unsupported
        trace!(url=?parsed_url, "Reporting URL as error.");
        Err(YoutubeError::Url)
    }

    #[instrument(skip(self))]
    pub async fn search_video(&self, query: &str) -> Result<VideoMetadata, YoutubeError> {
        trace!("Searching for video");
        let (_, list) = self
            .client
            .search()
            .list(&vec!["snippet".to_string()])
            .q(query)
            .param("key", &self.api_key)
            .add_type("video")
            .max_results(1)
            .doit()
            .await
            .map_err(|e| {
                error!(err=%e, "Failed searching for video resource.");
                YoutubeError::Api(e)
            })?;

        let top_result = list
            .items
            .as_ref()
            .and_then(|items| items.first())
            .ok_or_else(|| {
                info!("Failed to find video resource with given search query.");
                YoutubeError::NotFound
            })?;

        VideoMetadata::try_from(top_result)
    }

    #[instrument(skip(self))]
    pub async fn search_playlist(
        &self,
        query: &str,
        n_items: u32,
    ) -> Result<PlaylistMetadata, YoutubeError> {
        trace!("Searching for playlist");
        let (_, list) = self
            .client
            .search()
            .list(&vec!["snippet".to_string()])
            .q(query)
            .param("key", &self.api_key)
            .add_type("playlist")
            .max_results(1)
            .doit()
            .await
            .map_err(|e| {
                error!(err=%e, "Failed searching for playlist resource.");
                YoutubeError::Api(e)
            })?;

        let top_result = list
            .items
            .as_ref()
            .and_then(|items| items.first())
            .ok_or_else(|| {
                info!("Failed to find playlist matching given query");
                YoutubeError::NotFound
            })?;

        let mut metadata = PlaylistMetadata::try_from(top_result)?;
        let items = self.fetch_playlist_items(&metadata.id, n_items).await?;
        metadata.items.extend(items);

        Ok(metadata)
    }

    #[instrument(skip(self))]
    pub async fn get_video_metadata(&self, video_id: &str) -> Result<VideoMetadata, YoutubeError> {
        trace!("Requested video metadata");
        let (_, list) = self
            .client
            .videos()
            .list(&vec!["snippet".to_string()])
            .add_id(video_id)
            .param("key", &self.api_key)
            .doit()
            .await
            .map_err(|e| {
                error!(err=%e, "Error fetching resource.");
                YoutubeError::Api(e)
            })?;

        let video = list
            .items
            .as_ref()
            .and_then(|items| items.first())
            .ok_or_else(|| {
                error!("Failed to requested video resource by ID.");
                YoutubeError::NotFound
            })?;

        VideoMetadata::try_from(video)
    }

    #[instrument(skip(self))]
    pub async fn get_playlist_metadata(
        &self,
        playlist_id: &str,
    ) -> Result<PlaylistMetadata, YoutubeError> {
        trace!("Requested playlist metadata");
        let metadata_request = self
            .client
            .playlists()
            .list(&vec!["snippet".to_string()])
            .add_id(playlist_id)
            .param("key", &self.api_key)
            .max_results(1);

        // Run concurrently
        let (playlist_res, items_res) = tokio::join!(
            metadata_request.doit(),
            self.fetch_playlist_items(playlist_id, PLAYLIST_CAP)
        );

        // Map and clean up
        let (_, list) = playlist_res.map_err(|e| {
            error!(err=%e, "Error fetching playlist resource.");
            YoutubeError::Api(e)
        })?;

        let items = items_res?;

        let playlist = list
            .items
            .as_ref()
            .and_then(|items| items.first())
            .ok_or_else(|| {
                error!("Failed to requested playlist resource by ID.");
                YoutubeError::NotFound
            })?;

        let mut metadata = PlaylistMetadata::try_from(playlist)?;
        metadata.items.extend(items);
        Ok(metadata)
    }

    async fn fetch_playlist_items(
        &self,
        playlist_id: &str,
        n_items: u32,
    ) -> Result<Vec<VideoMetadata>, YoutubeError> {
        let mut page_token: Option<String> = None;
        let mut playlist_items = Vec::new();

        while let Some(page_size) = next_page_size(playlist_items.len(), n_items) {
            let mut request = self
                .client
                .playlist_items()
                .list(&vec!["snippet".to_string()])
                .playlist_id(playlist_id)
                .param("key", &self.api_key)
                .max_results(page_size);

            if let Some(ref token) = page_token {
                request = request.page_token(token);
            }

            let (_, response) = request.doit().await.map_err(YoutubeError::Api)?;

            if let Some(items) = response.items {
                let valid_metadata = items.into_iter().filter_map(|item| {
                    VideoMetadata::try_from(&item)
                        .map_err(|_| trace!("Skipped playlist item"))
                        .ok()
                });
                playlist_items.extend(valid_metadata);
            }

            // Skipped items can leave a page short, so keep paging until n_items are collected or
            // the playlist runs out.
            let Some(next_token) = response.next_page_token else {
                break;
            };
            page_token = Some(next_token);
        }

        playlist_items.truncate(n_items as usize);
        Ok(playlist_items)
    }

    /// Fetches a related video for radio mode.
    /// Note: YouTube officially deprecated the `relatedToVideoId` search parameter, so we use a
    /// workaround.
    #[instrument(skip(self))]
    pub async fn get_related_video(&self, url: &str) -> Result<VideoMetadata, YoutubeError> {
        use rand::seq::SliceRandom;
        const N_ITEMS: u32 = 10;

        trace!("Requested related video for radio mode.");
        let parsed_url = url::Url::parse(url).map_err(|e| {
            trace!(err=%e, "Could not parse seed URL.");
            YoutubeError::Url
        })?;

        let seed_id = Self::extract_video_id(&parsed_url).ok_or_else(|| {
            trace!("Could not extract video ID from seed URL.");
            YoutubeError::Url
        })?;

        let seed_metadata = self.get_video_metadata(&seed_id).await?;

        let query = format!("{} playlist", seed_metadata.title);
        let playlist_mix = self.search_playlist(&query, N_ITEMS).await.map_err(|e| {
            error!(err=%e, "Radio mode failed to find a valid anchor playlist.");
            e
        })?;

        trace!(playlist=%playlist_mix, "Retrieved a playlist to pull a similar track from.");

        let mut rng = rand::rng();
        let mut indices: Vec<usize> = (0..playlist_mix.items.len()).collect();
        indices.shuffle(&mut rng);

        let related_track = indices
            .iter()
            .find_map(|&i| {
                let item = playlist_mix.items.get(i)?;
                if !item.url.contains(&seed_id) {
                    Some(item.clone())
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                // What are the chances?
                warn!("Playlist search succeeded, but all tracks were duplicates of the seed.");
                YoutubeError::NotFound
            })?;

        trace!(
            ?related_track,
            "Successfully extracted a curated track from playlist."
        );
        Ok(related_track)
    }

    /// Robustly extracts a YouTube video ID from various URL formats.
    fn extract_video_id(url: &url::Url) -> Option<String> {
        let domain = url.domain().unwrap_or("");

        if domain == "youtu.be" {
            return url
                .path_segments()?
                .next()
                .filter(|id| id.len() == 11)
                .map(String::from);
        }

        if domain != "youtube.com" && !domain.ends_with(".youtube.com") {
            return None;
        }

        if let Some((_, arg)) = url.query_pairs().find(|(q, _)| q == "v")
            && arg.len() == 11
        {
            return Some(arg.into_owned());
        }

        let mut segments = url.path_segments()?;
        let prefix = segments.next()?;

        if matches!(prefix, "shorts" | "embed" | "v" | "live") {
            return segments
                .next()
                .filter(|id| id.len() == 11)
                .map(String::from);
        }

        None
    }

    /// Extracts a playlist ID, supports Mixes and Albums.
    fn extract_playlist_id(url: &url::Url) -> Option<String> {
        let domain = url.domain().unwrap_or("");

        // Playlists are almost exclusively on the main domain or subdomains
        if domain == "youtube.com" || domain.ends_with(".youtube.com") {
            url.query_pairs()
                .find(|(q, _)| q == "list")
                .map(|(_, arg)| arg.into_owned())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::YoutubeClient;

    const VIDEO_ID: &str = "dQw4w9WgXcQ";
    const PLAYLIST_ID: &str = "PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI";

    fn video_id(url: &str) -> Option<String> {
        YoutubeClient::extract_video_id(&url::Url::parse(url).expect("test URL must parse"))
    }

    fn playlist_id(url: &str) -> Option<String> {
        YoutubeClient::extract_playlist_id(&url::Url::parse(url).expect("test URL must parse"))
    }

    #[test]
    fn extracts_video_id_from_supported_urls() {
        let urls = [
            format!("https://www.youtube.com/watch?v={VIDEO_ID}"),
            format!("https://youtube.com/watch?v={VIDEO_ID}"),
            format!("https://m.youtube.com/watch?v={VIDEO_ID}"),
            format!("https://music.youtube.com/watch?v={VIDEO_ID}"),
            format!("https://www.youtube.com/watch?feature=share&v={VIDEO_ID}&t=42"),
            format!("https://youtu.be/{VIDEO_ID}"),
            format!("https://youtu.be/{VIDEO_ID}?si=abcdef"),
            format!("https://www.youtube.com/shorts/{VIDEO_ID}"),
            format!("https://www.youtube.com/embed/{VIDEO_ID}"),
            format!("https://www.youtube.com/v/{VIDEO_ID}"),
            format!("https://www.youtube.com/live/{VIDEO_ID}"),
        ];

        for url in urls {
            assert_eq!(video_id(&url).as_deref(), Some(VIDEO_ID), "url: {url}");
        }
    }

    #[test]
    fn rejects_non_youtube_and_malformed_video_urls() {
        let urls = [
            format!("https://example.com/watch?v={VIDEO_ID}"),
            format!("https://notyoutube.com/watch?v={VIDEO_ID}"),
            format!("https://youtube.com.evil.com/watch?v={VIDEO_ID}"),
            "https://www.youtube.com/watch?v=tooshort".to_string(),
            format!("https://www.youtube.com/watch?v={VIDEO_ID}extra"),
            "https://youtu.be/tooshort".to_string(),
            format!("https://www.youtube.com/channel/{VIDEO_ID}"),
            "https://www.youtube.com/".to_string(),
        ];

        for url in urls {
            assert_eq!(video_id(&url), None, "url: {url}");
        }
    }

    #[test]
    fn extracts_playlist_id() {
        let url = format!("https://www.youtube.com/playlist?list={PLAYLIST_ID}");
        assert_eq!(playlist_id(&url).as_deref(), Some(PLAYLIST_ID));
        assert_eq!(video_id(&url), None);

        let music = format!("https://music.youtube.com/playlist?list={PLAYLIST_ID}");
        assert_eq!(playlist_id(&music).as_deref(), Some(PLAYLIST_ID));
    }

    #[test]
    fn watch_url_with_playlist_has_both_ids() {
        // process_url checks for a video first, so these play the single video.
        let url = format!("https://www.youtube.com/watch?v={VIDEO_ID}&list={PLAYLIST_ID}");
        assert_eq!(video_id(&url).as_deref(), Some(VIDEO_ID));
        assert_eq!(playlist_id(&url).as_deref(), Some(PLAYLIST_ID));
    }

    #[test]
    fn rejects_playlist_ids_outside_youtube() {
        let other_site = format!("https://example.com/playlist?list={PLAYLIST_ID}");
        assert_eq!(playlist_id(&other_site), None);

        let short_link = format!("https://youtu.be/{VIDEO_ID}?list={PLAYLIST_ID}");
        assert_eq!(playlist_id(&short_link), None);

        assert_eq!(playlist_id("https://www.youtube.com/playlist"), None);
    }

    #[test]
    fn page_size_asks_only_for_what_is_still_needed() {
        use super::next_page_size;

        // Radio asks for 10: one page of 10, not 50.
        assert_eq!(next_page_size(0, 10), Some(10));
        // Some items were skipped, so ask for the rest.
        assert_eq!(next_page_size(7, 10), Some(3));
        assert_eq!(next_page_size(10, 10), None);
        assert_eq!(next_page_size(12, 10), None);
    }

    #[test]
    fn page_size_is_capped_by_the_api_limit() {
        use super::next_page_size;

        assert_eq!(next_page_size(0, 120), Some(50));
        assert_eq!(next_page_size(100, 120), Some(20));
        assert_eq!(next_page_size(0, 0), None);
    }
}

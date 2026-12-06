use std::{fmt::Debug, time::Duration};
use tracing::{debug, info, instrument, trace, warn};

mod metadata_utils;
pub mod mix;
mod oembed;
pub mod playlist_metadata;
pub mod video_metadata;
mod ytdlp;

use playlist_metadata::PlaylistMetadata;
use video_metadata::VideoMetadata;

#[derive(Debug)]
pub enum YoutubeMetadata {
    Track(VideoMetadata),
    Playlist(PlaylistMetadata),
}

const SINGLE_URI: &str = "https://youtube.com/watch?v=";
const PLAYLIST_URI: &str = "https://youtube.com/playlist?list=";

/// The most tracks queued from one playlist.
const PLAYLIST_CAP: usize = 200;
/// How many search results to read, so a live stream at the top doesn't fail the search.
const SEARCH_RESULTS: usize = 5;
/// YouTube's results filter for playlists only.
const PLAYLIST_FILTER: &str = "EgIQAw==";
/// How long an oEmbed request may take before falling back to yt-dlp.
const OEMBED_TIMEOUT: Duration = Duration::from_secs(5);

/// The first playlist in playlist search results. Mixes (`RD…`) are skipped: they're generated
/// from a single video, not the playlist the search was for.
fn first_playlist_id(entries: &[ytdlp::FlatEntry]) -> Option<&str> {
    entries
        .iter()
        .filter_map(|entry| entry.id.as_deref())
        .find(|id| !id.starts_with("RD"))
}

/// Parses a pasted link, adding `https://` when it has no scheme (`youtu.be/…`).
fn parse_link(link: &str) -> Option<url::Url> {
    let link = link.trim();
    url::Url::parse(link)
        .ok()
        .filter(|url| url.has_host())
        .or_else(|| url::Url::parse(&format!("https://{link}")).ok())
}

#[derive(thiserror::Error, Debug)]
pub enum YoutubeError {
    #[error("Not a YouTube video or playlist link.")]
    Url,

    #[error("Nothing playable found.")]
    NotFound,

    #[error("Live streams can't be played.")]
    Live,

    #[error("{0}")]
    Lookup(#[from] ytdlp::LookupError),
}

impl YoutubeError {
    /// What to tell the user, for errors caused by what they asked for rather than by the bot.
    pub fn user_message(&self) -> Option<&'static str> {
        match self {
            Self::Url => Some("That isn't a YouTube video or playlist link."),
            Self::NotFound => Some(
                "Couldn't find anything playable. The video or playlist may be private, deleted \
                 or unavailable.",
            ),
            Self::Live => Some("Live streams can't be played yet."),
            Self::Lookup(_) => None,
        }
    }
}

/// Maps a yt-dlp lookup that YouTube refused (a missing, private or unavailable video or
/// playlist) to [`YoutubeError::NotFound`], keeping timeouts and spawn failures as bot errors.
fn not_found_if_refused(err: ytdlp::LookupError) -> YoutubeError {
    match err {
        ytdlp::LookupError::Failed(reason) => {
            info!(%reason, "YouTube refused the lookup.");
            YoutubeError::NotFound
        }
        other => YoutubeError::Lookup(other),
    }
}

/// Loads YouTube videos, playlists and search results, with no API key: oEmbed for single videos,
/// yt-dlp for everything else.
#[derive(Clone)]
pub struct YoutubeClient {
    http: reqwest::Client,
}

impl Debug for YoutubeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YoutubeClient").finish_non_exhaustive()
    }
}

impl Default for YoutubeClient {
    fn default() -> Self {
        Self::new()
    }
}

impl YoutubeClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .https_only(true)
            .timeout(OEMBED_TIMEOUT)
            .build()
            .expect("the HTTP client's settings are fixed, so building it can't fail");
        Self { http }
    }

    #[instrument]
    pub async fn process_url(&self, url: &str) -> Result<YoutubeMetadata, YoutubeError> {
        trace!("Processing URL.");
        let parsed_url = parse_link(url).ok_or_else(|| {
            trace!("Could not parse URL.");
            YoutubeError::Url
        })?;

        // A watch URL that also names a playlist plays the video.
        if let Some(id) = Self::extract_video_id(&parsed_url) {
            trace!(video_id=%id, "URL designated as video.");
            let metadata = self.get_video_metadata(&id).await?;
            trace!(metadata=%metadata, "Video metadata retrieved.");
            return Ok(YoutubeMetadata::Track(metadata));
        }

        if let Some(id) = Self::extract_playlist_id(&parsed_url) {
            trace!(playlist_id=%id, "URL designated as playlist.");
            let metadata = self.get_playlist_metadata(&id).await?;
            trace!(metadata=%metadata, "Playlist metadata retrieved.");
            return Ok(YoutubeMetadata::Playlist(metadata));
        }

        trace!(url=?parsed_url, "Reporting URL as error.");
        Err(YoutubeError::Url)
    }

    /// Finds the top playable video for `query` with yt-dlp.
    #[instrument(skip(self))]
    pub async fn search_video(&self, query: &str) -> Result<VideoMetadata, YoutubeError> {
        trace!("Searching for video");
        let target = format!("ytsearch{SEARCH_RESULTS}:{query}");
        ytdlp::flat_listing(&target, SEARCH_RESULTS)
            .await?
            .into_iter()
            .find_map(ytdlp::FlatEntry::into_track)
            .ok_or_else(|| {
                info!("Failed to find video resource with given search query.");
                YoutubeError::NotFound
            })
    }

    /// Finds the top playlist for `query` with yt-dlp, then loads it like a playlist link.
    #[instrument(skip(self))]
    pub async fn search_playlist(&self, query: &str) -> Result<PlaylistMetadata, YoutubeError> {
        trace!("Searching for playlist");
        let target = url::Url::parse_with_params(
            "https://www.youtube.com/results",
            &[("search_query", query), ("sp", PLAYLIST_FILTER)],
        )
        .map_err(|_| YoutubeError::Url)?;

        let entries = ytdlp::flat_listing(target.as_str(), SEARCH_RESULTS).await?;
        let playlist_id = first_playlist_id(&entries).ok_or_else(|| {
            info!("Failed to find playlist matching given query");
            YoutubeError::NotFound
        })?;

        self.get_playlist_metadata(playlist_id).await
    }

    /// Looks the video up with oEmbed, or with yt-dlp (about 3 s) when oEmbed can't describe it:
    /// a video whose owner disabled embedding, or an oEmbed failure.
    #[instrument(skip(self))]
    pub async fn get_video_metadata(&self, video_id: &str) -> Result<VideoMetadata, YoutubeError> {
        trace!("Requested video metadata");
        match oembed::video(&self.http, video_id).await {
            Ok(oembed::Lookup::Found(metadata)) => return Ok(metadata),
            Ok(oembed::Lookup::Missing) => return Err(YoutubeError::NotFound),
            Ok(oembed::Lookup::Refused(status)) => {
                debug!(%status, "oEmbed refused the video; looking it up with yt-dlp.");
            }
            Err(e) => warn!(err = %e, "oEmbed request failed; looking the video up with yt-dlp."),
        }

        let entry = ytdlp::video(&format!("{SINGLE_URI}{video_id}"))
            .await
            .map_err(not_found_if_refused)?;
        if entry.is_live() {
            return Err(YoutubeError::Live);
        }
        entry.into_track().ok_or(YoutubeError::NotFound)
    }

    /// Loads the playlist and its first [`PLAYLIST_CAP`] playable tracks with yt-dlp.
    #[instrument(skip(self))]
    pub async fn get_playlist_metadata(
        &self,
        playlist_id: &str,
    ) -> Result<PlaylistMetadata, YoutubeError> {
        trace!("Requested playlist metadata");
        let listing = ytdlp::listing(&format!("{PLAYLIST_URI}{playlist_id}"), PLAYLIST_CAP)
            .await
            .map_err(not_found_if_refused)?;

        listing
            .into_playlist()
            .filter(|playlist| !playlist.items.is_empty())
            .ok_or_else(|| {
                info!("Playlist has no playable tracks.");
                YoutubeError::NotFound
            })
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
    fn links_without_a_scheme_get_https() {
        use super::parse_link;

        let id =
            |link: &str| parse_link(link).and_then(|url| YoutubeClient::extract_video_id(&url));
        assert_eq!(
            id(&format!("youtu.be/{VIDEO_ID}")).as_deref(),
            Some(VIDEO_ID)
        );
        assert_eq!(
            id(&format!("www.youtube.com/watch?v={VIDEO_ID}")).as_deref(),
            Some(VIDEO_ID)
        );
        assert_eq!(
            id(&format!(" https://youtu.be/{VIDEO_ID} ")).as_deref(),
            Some(VIDEO_ID)
        );
        assert_eq!(id("not a link"), None);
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
    fn playlist_search_takes_the_first_loadable_playlist() {
        use super::{first_playlist_id, ytdlp::parse_listing};

        let json = br#"{"entries": [
            null,
            {"_type": "url", "id": "RDmix0000000", "title": "Mix"},
            {"_type": "url", "id": "PLfirst", "title": "First"},
            {"_type": "url", "id": "PLsecond", "title": "Second"}
        ]}"#;
        let entries = parse_listing(json).expect("valid JSON").entries;
        assert_eq!(first_playlist_id(&entries), Some("PLfirst"));

        let empty = parse_listing(br#"{"entries": []}"#)
            .expect("valid JSON")
            .entries;
        assert_eq!(first_playlist_id(&empty), None);
    }

    #[test]
    fn video_search_skips_results_that_cannot_play() {
        use super::ytdlp::{FlatEntry, parse_listing};

        let json = br#"{"entries": [
            {"id": "live0000000", "title": "Live now", "channel": "C", "live_status": "is_live"},
            {"id": "private0000", "title": "[Private video]"},
            {"id": "playable000", "title": "Playable", "channel": "C"}
        ]}"#;
        let top = parse_listing(json)
            .expect("valid JSON")
            .entries
            .into_iter()
            .find_map(FlatEntry::into_track);
        assert_eq!(top.map(|t| t.id), Some("playable000".to_string()));
    }
}

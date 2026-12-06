//! YouTube: video links are looked up with oEmbed, and playlists, searches and Mixes with yt-dlp.

use std::collections::VecDeque;

use tracing::{debug, info, instrument, trace, warn};

mod metadata_utils;
pub mod mix;
mod oembed;

use super::{
    MediaError, Platform, playlist_metadata::PlaylistMetadata, refused,
    track_metadata::TrackMetadata, ytdlp,
};
use crate::models::QueueElement;

const SINGLE_URI: &str = "https://youtube.com/watch?v=";
const PLAYLIST_URI: &str = "https://youtube.com/playlist?list=";

/// The most tracks queued from one playlist.
const PLAYLIST_CAP: usize = 200;
/// How many search results to read, so a live stream at the top doesn't fail the search.
const SEARCH_RESULTS: usize = 5;
/// YouTube's results filter for playlists only.
const PLAYLIST_FILTER: &str = "EgIQAw==";
/// The channel shown for playlists without one, such as YouTube's own Mixes.
const FALLBACK_CHANNEL: &str = "YouTube";

/// The first playlist in playlist search results. Mixes (`RD…`) are skipped: they're generated
/// from a single video, not the playlist the search was for.
fn first_playlist_id(entries: &[ytdlp::FlatEntry]) -> Option<&str> {
    entries
        .iter()
        .filter_map(|entry| entry.id.as_deref())
        .find(|id| !id.starts_with("RD"))
}

/// A listing entry as a playable track, or `None` for live and upcoming streams and entries
/// without the details a track needs, such as deleted or private videos.
fn track(entry: ytdlp::FlatEntry) -> Option<TrackMetadata> {
    if entry.is_live() {
        return None;
    }

    let id = entry.id.as_deref()?;
    let thumbnail = entry
        .best_thumbnail()
        .map(str::to_string)
        .unwrap_or_else(|| metadata_utils::default_thumbnail(id));

    let track = metadata_utils::assemble_metadata(
        Some(id),
        entry.title.as_deref(),
        entry.uploader_name(),
        Some(&thumbnail),
    );
    if track.is_none() {
        trace!(id, "Skipped an entry without a title or channel.");
    }
    track
}

/// A listing as a playlist of its playable entries, counting the ones left out, or `None`
/// without an ID or title. Playlists without a channel (Mixes) show [`FALLBACK_CHANNEL`], and
/// playlists without a thumbnail show their first track's.
fn playlist(listing: ytdlp::Listing) -> Option<PlaylistMetadata> {
    let listed = listing.entries.len();
    let items: VecDeque<TrackMetadata> = listing.entries.into_iter().filter_map(track).collect();

    let thumbnail = ytdlp::widest(&listing.thumbnails)
        .map(str::to_string)
        .or_else(|| items.front().map(|t| t.thumbnail_url.clone()));
    let channel = listing
        .channel
        .as_deref()
        .or(listing.uploader.as_deref())
        .unwrap_or(FALLBACK_CHANNEL);

    let mut playlist = metadata_utils::assemble_playlist_metadata(
        listing.id.as_deref(),
        listing.title.as_deref(),
        Some(channel),
        thumbnail.as_deref(),
    )?;
    playlist.skipped = listed - items.len();
    playlist.items = items;
    Some(playlist)
}

/// Loads what a YouTube link points to: a video, or a playlist and its tracks. `http` is used
/// for oEmbed lookups of video links.
#[instrument(skip(http))]
pub(super) async fn load(
    http: &reqwest::Client,
    url: &url::Url,
) -> Result<QueueElement, MediaError> {
    // A watch URL that also names a playlist plays the video.
    if let Some(id) = extract_video_id(url) {
        trace!(video_id=%id, "URL designated as video.");
        let metadata = get_video_metadata(http, &id).await?;
        trace!(metadata=%metadata, "Video metadata retrieved.");
        return Ok(QueueElement::Track(metadata));
    }

    if let Some(id) = extract_playlist_id(url) {
        trace!(playlist_id=%id, "URL designated as playlist.");
        let metadata = get_playlist_metadata(&id).await?;
        trace!(metadata=%metadata, "Playlist metadata retrieved.");
        return Ok(QueueElement::Playlist(metadata));
    }

    trace!(url=?url, "Reporting URL as error.");
    Err(MediaError::Url)
}

/// Finds the top playable video for `query` with yt-dlp.
#[instrument]
pub(super) async fn search_track(query: &str) -> Result<TrackMetadata, MediaError> {
    trace!("Searching for video");
    let target = format!("ytsearch{SEARCH_RESULTS}:{query}");
    ytdlp::flat_listing(&target, SEARCH_RESULTS)
        .await?
        .into_iter()
        .find_map(track)
        .ok_or_else(|| {
            info!("Failed to find video resource with given search query.");
            MediaError::NoResults(Platform::YouTube)
        })
}

/// Finds the top playlist for `query` with yt-dlp, then loads it like a playlist link.
#[instrument]
pub(super) async fn search_playlist(query: &str) -> Result<PlaylistMetadata, MediaError> {
    trace!("Searching for playlist");
    let target = url::Url::parse_with_params(
        "https://www.youtube.com/results",
        &[("search_query", query), ("sp", PLAYLIST_FILTER)],
    )
    .map_err(|_| MediaError::Url)?;

    let entries = ytdlp::flat_listing(target.as_str(), SEARCH_RESULTS).await?;
    let playlist_id = first_playlist_id(&entries).ok_or_else(|| {
        info!("Failed to find playlist matching given query");
        MediaError::NoResults(Platform::YouTube)
    })?;

    get_playlist_metadata(playlist_id).await
}

/// Looks the video up with oEmbed, or with yt-dlp (about 3 s) when oEmbed can't describe it:
/// a video whose owner disabled embedding, or an oEmbed failure.
#[instrument(skip(http))]
async fn get_video_metadata(
    http: &reqwest::Client,
    video_id: &str,
) -> Result<TrackMetadata, MediaError> {
    trace!("Requested video metadata");
    match oembed::video(http, video_id).await {
        Ok(oembed::Lookup::Found(metadata)) => return Ok(metadata),
        Ok(oembed::Lookup::Missing) => return Err(MediaError::NotFound),
        Ok(oembed::Lookup::Refused(status)) => {
            debug!(%status, "oEmbed refused the video; looking it up with yt-dlp.");
        }
        Err(e) => warn!(err = %e, "oEmbed request failed; looking the video up with yt-dlp."),
    }

    let entry = ytdlp::video(&format!("{SINGLE_URI}{video_id}"))
        .await
        .map_err(refused)?;
    if entry.is_live() {
        return Err(MediaError::Live);
    }
    track(entry).ok_or(MediaError::NotFound)
}

/// Loads the playlist and its first [`PLAYLIST_CAP`] playable tracks with yt-dlp.
#[instrument]
async fn get_playlist_metadata(playlist_id: &str) -> Result<PlaylistMetadata, MediaError> {
    trace!("Requested playlist metadata");
    let listing = ytdlp::listing(&format!("{PLAYLIST_URI}{playlist_id}"), PLAYLIST_CAP)
        .await
        .map_err(refused)?;

    let playlist = playlist(listing).ok_or(MediaError::NotFound)?;
    if playlist.items.is_empty() {
        info!(
            skipped = playlist.skipped,
            "Playlist has no playable tracks."
        );
        return Err(if playlist.skipped > 0 {
            MediaError::NothingPlayable
        } else {
            MediaError::NotFound
        });
    }
    Ok(playlist)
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

#[cfg(test)]
mod tests {
    use super::{extract_playlist_id, extract_video_id};

    const VIDEO_ID: &str = "dQw4w9WgXcQ";
    const PLAYLIST_ID: &str = "PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI";

    fn video_id(url: &str) -> Option<String> {
        extract_video_id(&url::Url::parse(url).expect("test URL must parse"))
    }

    fn playlist_id(url: &str) -> Option<String> {
        extract_playlist_id(&url::Url::parse(url).expect("test URL must parse"))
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
        use super::{track, ytdlp::parse_listing};

        let json = br#"{"entries": [
            {"id": "live0000000", "title": "Live now", "channel": "C", "live_status": "is_live"},
            {"id": "private0000", "title": "[Private video]"},
            {"id": "playable000", "title": "Playable", "channel": "C"}
        ]}"#;
        let top = parse_listing(json)
            .expect("valid JSON")
            .entries
            .into_iter()
            .find_map(track);
        assert_eq!(top.map(|t| t.id), Some("playable000".to_string()));
    }

    fn entry(id: &str) -> String {
        format!(r#"{{"id": "{id}", "title": "Title {id}", "channel": "Channel {id}"}}"#)
    }

    #[test]
    fn playlist_keeps_its_details_and_counts_skipped_entries() {
        use super::{playlist, ytdlp::parse_listing};

        let json = format!(
            r#"{{"id": "PL1", "title": "Hits & more", "channel": "Chillax",
                "thumbnails": [{{"url": "small", "width": 168}}, {{"url": "large", "width": 336}}],
                "entries": [{}, null, {{"id": "private0000", "title": "[Private video]"}}, {}]}}"#,
            entry("aaaaaaaaaaa"),
            entry("bbbbbbbbbbb")
        );
        let playlist = playlist(parse_listing(json.as_bytes()).expect("valid JSON"))
            .expect("a complete playlist");

        assert_eq!(playlist.id, "PL1");
        assert_eq!(playlist.platform, super::Platform::YouTube);
        assert_eq!(playlist.title, "Hits & more");
        assert_eq!(playlist.channel, "Chillax");
        assert_eq!(playlist.thumbnail_url, "large");
        assert_eq!(playlist.url, "https://youtube.com/playlist?list=PL1");
        let ids: Vec<_> = playlist.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert_eq!(playlist.skipped, 1, "the private video is skipped");
    }

    #[test]
    fn playlist_without_channel_or_thumbnail_falls_back() {
        use super::{playlist, ytdlp::parse_listing};

        let json = format!(
            r#"{{"id": "RDaaaaaaaaaaa", "title": "Mix", "entries": [{}]}}"#,
            entry("aaaaaaaaaaa")
        );
        let playlist = playlist(parse_listing(json.as_bytes()).expect("valid JSON"))
            .expect("a complete playlist");

        assert_eq!(playlist.channel, "YouTube");
        assert_eq!(
            playlist.thumbnail_url,
            "https://i.ytimg.com/vi/aaaaaaaaaaa/hqdefault.jpg"
        );
    }

    #[test]
    fn playlist_without_a_title_is_rejected() {
        use super::{playlist, ytdlp::parse_listing};

        let listing = parse_listing(br#"{"id": "PL1", "entries": []}"#).expect("valid JSON");
        assert!(playlist(listing).is_none());
    }

    #[test]
    fn live_video_lookup_is_not_a_track() {
        let live: super::ytdlp::FlatEntry = serde_json::from_str(
            r#"{"id": "live0000000", "title": "Radio", "channel": "C", "live_status": "is_live"}"#,
        )
        .expect("valid JSON");
        assert!(super::track(live).is_none());
    }
}

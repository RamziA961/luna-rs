//! Reads YouTube metadata with yt-dlp: listings (playlists, search results and Mixes) with
//! `--flat-playlist`, and single videos with a full lookup.
//!
//! None of this uses the YouTube API or a key. yt-dlp only reads YouTube's pages, not media, so a
//! lookup is a lighter request than the playback pipe already makes for every track.

use std::{collections::VecDeque, process::Stdio, time::Duration};

use serde::Deserialize;
use tokio::process::Command;
use tracing::{instrument, trace};

use super::{metadata_utils, playlist_metadata::PlaylistMetadata, video_metadata::VideoMetadata};

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);

/// The channel shown for playlists without one, such as YouTube's own Mixes.
const FALLBACK_CHANNEL: &str = "YouTube";

#[derive(thiserror::Error, Debug)]
pub enum LookupError {
    #[error("Failed to run yt-dlp: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("yt-dlp did not finish within {0:?}")]
    Timeout(Duration),
    #[error("yt-dlp failed: {0}")]
    Failed(String),
    #[error("Could not parse yt-dlp output: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Runs yt-dlp with `args`, then `target` (after `--`, so it can never be read as a flag), and
/// returns its JSON output.
async fn run(args: &[&str], target: &str) -> Result<Vec<u8>, LookupError> {
    let mut command = Command::new("yt-dlp");
    command
        .args(["--no-warnings", "--dump-single-json"])
        .args(args)
        .arg("--")
        .arg(target)
        .stdin(Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(LOOKUP_TIMEOUT, command.output())
        .await
        .map_err(|_| LookupError::Timeout(LOOKUP_TIMEOUT))?
        .map_err(LookupError::Spawn)?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no error output")
            .to_string();
        return Err(LookupError::Failed(reason));
    }

    Ok(output.stdout)
}

/// Reads a listing and its first `max_items` entries: a playlist or search URL, or a yt-dlp
/// search such as `ytsearch5:<query>`.
#[instrument]
pub(super) async fn listing(target: &str, max_items: usize) -> Result<Listing, LookupError> {
    let items = format!("1:{max_items}");
    let json = run(&["--flat-playlist", "--playlist-items", &items], target).await?;
    let listing = parse_listing(&json)?;
    trace!(count = listing.entries.len(), "Read listing.");
    Ok(listing)
}

/// The first `max_items` entries of a listing. See [`listing`].
pub(super) async fn flat_listing(
    target: &str,
    max_items: usize,
) -> Result<Vec<FlatEntry>, LookupError> {
    Ok(listing(target, max_items).await?.entries)
}

/// Looks up one video in full. Slower than a listing (about 3 s, as yt-dlp loads the watch page
/// and solves YouTube's challenge), so it's only the fallback for links oEmbed can't describe.
#[instrument]
pub(super) async fn video(url: &str) -> Result<FlatEntry, LookupError> {
    let json = run(&["--skip-download", "--no-playlist"], url).await?;
    Ok(serde_json::from_slice(&json)?)
}

/// A listing: a playlist's own details, and its entries.
#[derive(Deserialize, Debug)]
pub(super) struct Listing {
    id: Option<String>,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    #[serde(default)]
    thumbnails: Vec<Thumbnail>,
    #[serde(default, deserialize_with = "skip_null_entries")]
    pub entries: Vec<FlatEntry>,
}

/// yt-dlp lists unavailable entries as `null`.
fn skip_null_entries<'de, D>(deserializer: D) -> Result<Vec<FlatEntry>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let entries = Vec::<Option<FlatEntry>>::deserialize(deserializer)?;
    Ok(entries.into_iter().flatten().collect())
}

/// One entry of a listing, or a single video: a video, or a playlist in playlist search results.
#[derive(Deserialize, Debug)]
pub(super) struct FlatEntry {
    pub id: Option<String>,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    live_status: Option<String>,
    #[serde(default)]
    thumbnails: Vec<Thumbnail>,
}

#[derive(Deserialize, Debug)]
struct Thumbnail {
    url: String,
    width: Option<u32>,
}

/// The URL of the widest thumbnail.
fn widest(thumbnails: &[Thumbnail]) -> Option<&str> {
    thumbnails
        .iter()
        .max_by_key(|t| t.width.unwrap_or(0))
        .map(|t| t.url.as_str())
}

/// Parses yt-dlp's `--flat-playlist --dump-single-json` output.
pub(super) fn parse_listing(json: &[u8]) -> Result<Listing, serde_json::Error> {
    serde_json::from_slice(json)
}

impl Listing {
    /// The listing as a playlist of its playable entries, or `None` without an ID or title.
    /// Playlists without a channel (Mixes) show [`FALLBACK_CHANNEL`], and playlists without a
    /// thumbnail show their first track's.
    pub fn into_playlist(self) -> Option<PlaylistMetadata> {
        let items: VecDeque<VideoMetadata> = self
            .entries
            .into_iter()
            .filter_map(FlatEntry::into_track)
            .collect();

        let thumbnail = widest(&self.thumbnails)
            .map(str::to_string)
            .or_else(|| items.front().map(|t| t.thumbnail_url.clone()));
        let channel = self
            .channel
            .as_deref()
            .or(self.uploader.as_deref())
            .unwrap_or(FALLBACK_CHANNEL);

        let mut playlist = metadata_utils::assemble_playlist_metadata(
            self.id.as_deref(),
            self.title.as_deref(),
            Some(channel),
            thumbnail.as_deref(),
        )?;
        playlist.items = items;
        Some(playlist)
    }
}

impl FlatEntry {
    /// Whether the entry is a live or upcoming stream, which the pipe can't play.
    pub fn is_live(&self) -> bool {
        matches!(self.live_status.as_deref(), Some("is_live" | "is_upcoming"))
    }

    /// The entry as a playable track, or `None` for live and upcoming streams and entries
    /// without the details a track needs, such as deleted or private videos.
    pub fn into_track(self) -> Option<VideoMetadata> {
        if self.is_live() {
            return None;
        }

        let id = self.id.as_deref()?;
        let thumbnail = widest(&self.thumbnails)
            .map(str::to_string)
            .unwrap_or_else(|| metadata_utils::default_thumbnail(id));

        let track = metadata_utils::assemble_metadata(
            Some(id),
            self.title.as_deref(),
            self.channel.as_deref().or(self.uploader.as_deref()),
            Some(&thumbnail),
        );
        if track.is_none() {
            trace!(id, "Skipped an entry without a title or channel.");
        }
        track
    }
}

#[cfg(test)]
mod tests {
    use super::parse_listing;

    fn entry(id: &str) -> String {
        format!(r#"{{"id": "{id}", "title": "Title {id}", "channel": "Channel {id}"}}"#)
    }

    #[test]
    fn playlist_keeps_its_details_and_playable_entries() {
        let json = format!(
            r#"{{"id": "PL1", "title": "Hits &amp; more", "channel": "Chillax",
                "thumbnails": [{{"url": "small", "width": 168}}, {{"url": "large", "width": 336}}],
                "entries": [{}, null, {{"id": "private0000", "title": "[Private video]"}}, {}]}}"#,
            entry("aaaaaaaaaaa"),
            entry("bbbbbbbbbbb")
        );
        let playlist = parse_listing(json.as_bytes())
            .expect("valid JSON")
            .into_playlist()
            .expect("a complete playlist");

        assert_eq!(playlist.id, "PL1");
        assert_eq!(playlist.title, "Hits & more");
        assert_eq!(playlist.channel, "Chillax");
        assert_eq!(playlist.thumbnail_url, "large");
        assert_eq!(playlist.url, "https://youtube.com/playlist?list=PL1");
        let ids: Vec<_> = playlist.items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
    }

    #[test]
    fn playlist_without_channel_or_thumbnail_falls_back() {
        let json = format!(
            r#"{{"id": "RDaaaaaaaaaaa", "title": "Mix", "entries": [{}]}}"#,
            entry("aaaaaaaaaaa")
        );
        let playlist = parse_listing(json.as_bytes())
            .expect("valid JSON")
            .into_playlist()
            .expect("a complete playlist");

        assert_eq!(playlist.channel, "YouTube");
        assert_eq!(
            playlist.thumbnail_url,
            "https://i.ytimg.com/vi/aaaaaaaaaaa/hqdefault.jpg"
        );
    }

    #[test]
    fn playlist_without_a_title_is_rejected() {
        let listing = parse_listing(br#"{"id": "PL1", "entries": []}"#).expect("valid JSON");
        assert!(listing.into_playlist().is_none());
    }

    #[test]
    fn single_video_lookup_parses_as_an_entry() {
        let live: super::FlatEntry = serde_json::from_str(
            r#"{"id": "live0000000", "title": "Radio", "channel": "C", "live_status": "is_live",
                "formats": [], "duration": null}"#,
        )
        .expect("valid JSON");
        assert!(live.is_live());
        assert!(live.into_track().is_none());
    }
}

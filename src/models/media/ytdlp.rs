//! Reads metadata with yt-dlp: quick `--flat-playlist` listings (playlists, searches and Mixes),
//! and full lookups of single videos.
//!
//! None of this needs an API key. yt-dlp only reads pages and metadata, not media, so a lookup is
//! a lighter request than the playback pipe already makes for every track. Turning entries into
//! tracks is up to each platform's module.

use std::{process::Stdio, time::Duration};

use serde::Deserialize;
use tokio::process::Command;
use tracing::{instrument, trace};

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);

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

/// Reads a listing and its first `max_items` entries, without looking each entry up: a
/// playlist or search URL, or a yt-dlp search such as `ytsearch5:<query>`.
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

/// Looks one video or track up in full. On YouTube this is slower than a listing (about 3 s, as
/// yt-dlp loads the watch page and solves YouTube's challenge), so it's only the fallback for
/// links oEmbed can't describe.
#[instrument]
pub(super) async fn video(url: &str) -> Result<FlatEntry, LookupError> {
    let json = run(&["--skip-download", "--no-playlist"], url).await?;
    Ok(serde_json::from_slice(&json)?)
}

/// A listing: a playlist's own details, and its entries.
#[derive(Deserialize, Debug)]
pub(super) struct Listing {
    pub id: Option<String>,
    pub title: Option<String>,
    pub channel: Option<String>,
    pub uploader: Option<String>,
    #[serde(default)]
    pub thumbnails: Vec<Thumbnail>,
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

/// One entry of a listing, or a single video: a video, or a playlist in playlist search
/// results. Flat entries carry fewer details than full lookups.
#[derive(Deserialize, Debug)]
pub(super) struct FlatEntry {
    pub id: Option<String>,
    pub title: Option<String>,
    pub channel: Option<String>,
    pub uploader: Option<String>,
    pub live_status: Option<String>,
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub thumbnails: Vec<Thumbnail>,
}

#[derive(Deserialize, Debug)]
pub(super) struct Thumbnail {
    url: String,
    width: Option<u32>,
}

/// The URL of the widest thumbnail.
pub(super) fn widest(thumbnails: &[Thumbnail]) -> Option<&str> {
    thumbnails
        .iter()
        .max_by_key(|t| t.width.unwrap_or(0))
        .map(|t| t.url.as_str())
}

/// Parses a listing from yt-dlp's `--dump-single-json` output.
pub(super) fn parse_listing(json: &[u8]) -> Result<Listing, serde_json::Error> {
    serde_json::from_slice(json)
}

impl FlatEntry {
    /// Whether the entry is a live or upcoming stream, which the pipe can't play.
    pub fn is_live(&self) -> bool {
        matches!(self.live_status.as_deref(), Some("is_live" | "is_upcoming"))
    }

    /// The uploader's name: the channel, or the uploader when there's no channel.
    pub fn uploader_name(&self) -> Option<&str> {
        self.channel.as_deref().or(self.uploader.as_deref())
    }

    /// The best thumbnail: the widest listed, or the single one a full lookup gives.
    pub fn best_thumbnail(&self) -> Option<&str> {
        widest(&self.thumbnails).or(self.thumbnail.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::{FlatEntry, parse_listing};

    #[test]
    fn listing_drops_null_entries() {
        let listing =
            parse_listing(br#"{"id": "PL1", "entries": [{"id": "a"}, null, {"id": "b"}]}"#)
                .expect("valid JSON");
        let ids: Vec<_> = listing
            .entries
            .iter()
            .filter_map(|e| e.id.as_deref())
            .collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn live_and_upcoming_streams_are_detected() {
        let entry = |status: &str| -> FlatEntry {
            serde_json::from_str(&format!(r#"{{"id": "a", "live_status": "{status}"}}"#))
                .expect("valid JSON")
        };
        assert!(entry("is_live").is_live());
        assert!(entry("is_upcoming").is_live());
        assert!(!entry("not_live").is_live());
    }

    #[test]
    fn best_thumbnail_prefers_the_widest() {
        let entry: FlatEntry = serde_json::from_str(
            r#"{"id": "a", "thumbnail": "single",
                "thumbnails": [{"url": "small", "width": 168}, {"url": "large", "width": 336}]}"#,
        )
        .expect("valid JSON");
        assert_eq!(entry.best_thumbnail(), Some("large"));

        let single: FlatEntry =
            serde_json::from_str(r#"{"id": "a", "thumbnail": "single"}"#).expect("valid JSON");
        assert_eq!(single.best_thumbnail(), Some("single"));
    }
}

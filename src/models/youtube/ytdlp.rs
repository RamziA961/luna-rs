//! Reads YouTube listings (search results and Mixes) with `yt-dlp --flat-playlist`.
//!
//! This uses no YouTube API quota. yt-dlp only reads the listing page (titles and IDs), not media,
//! so it is a lighter request than the playback pipe already makes for every track.

use std::{process::Stdio, time::Duration};

use serde::Deserialize;
use tokio::process::Command;
use tracing::{instrument, trace};

use super::{metadata_utils, video_metadata::VideoMetadata};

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

/// Reads the first `max_items` entries of a listing: a playlist or search URL, or a yt-dlp search
/// such as `ytsearch5:<query>`.
#[instrument]
pub(super) async fn flat_listing(
    target: &str,
    max_items: usize,
) -> Result<Vec<FlatEntry>, LookupError> {
    let items = format!("1:{max_items}");

    let mut command = Command::new("yt-dlp");
    command
        .args(["--flat-playlist", "--no-warnings", "--dump-single-json"])
        .args(["--playlist-items", &items])
        // Ends option parsing, so a target can never be read as a flag.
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

    let entries = parse_listing(&output.stdout)?;
    trace!(count = entries.len(), "Read listing.");
    Ok(entries)
}

#[derive(Deserialize)]
struct FlatListing {
    #[serde(default)]
    entries: Vec<Option<FlatEntry>>,
}

/// One entry of a flat listing: a video, or a playlist in playlist search results.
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

/// Parses yt-dlp's `--flat-playlist --dump-single-json` output, dropping null entries.
pub(super) fn parse_listing(json: &[u8]) -> Result<Vec<FlatEntry>, serde_json::Error> {
    let listing: FlatListing = serde_json::from_slice(json)?;
    Ok(listing.entries.into_iter().flatten().collect())
}

impl FlatEntry {
    /// The entry as a playable track, or `None` for live and upcoming streams (which the pipe
    /// can't play) and entries without the details a track needs, such as deleted or private
    /// videos.
    pub fn into_track(self) -> Option<VideoMetadata> {
        if matches!(self.live_status.as_deref(), Some("is_live" | "is_upcoming")) {
            return None;
        }

        let id = self.id.as_deref()?;
        let thumbnail = self
            .thumbnails
            .iter()
            .max_by_key(|t| t.width.unwrap_or(0))
            .map(|t| t.url.clone())
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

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

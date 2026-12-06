//! Radio mode's source of related tracks: YouTube's own Mix playlist (`RD<video id>`) for a seed
//! video, read with yt-dlp.
//!
//! This uses no YouTube API quota. yt-dlp only reads the playlist page (titles and IDs), not
//! media, so it is a lighter request than the playback pipe already makes for every track.

use std::{process::Stdio, time::Duration};

use serde::Deserialize;
use tokio::process::Command;
use tracing::{instrument, trace, warn};

use super::{metadata_utils, video_metadata::VideoMetadata};

/// How many related tracks to read from a Mix, after the seed itself.
const MIX_SIZE: usize = 25;
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(thiserror::Error, Debug)]
pub enum MixError {
    #[error("Failed to run yt-dlp: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("yt-dlp did not finish within {0:?}")]
    Timeout(Duration),
    #[error("yt-dlp failed: {0}")]
    Failed(String),
    #[error("Could not parse yt-dlp output: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Reads up to [`MIX_SIZE`] tracks from the YouTube Mix for `seed_id`, in Mix order, without the
/// seed itself.
#[instrument]
pub async fn fetch_mix(seed_id: &str) -> Result<Vec<VideoMetadata>, MixError> {
    let url = format!("https://www.youtube.com/watch?v={seed_id}&list=RD{seed_id}");
    // The first entry of a Mix is the seed, so read one extra.
    let items = format!("1:{}", MIX_SIZE + 1);

    trace!(%url, "Reading YouTube Mix.");
    let mut command = Command::new("yt-dlp");
    command
        .args(["--flat-playlist", "--no-warnings", "--dump-single-json"])
        .args(["--playlist-items", &items])
        .arg(&url)
        .stdin(Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(LOOKUP_TIMEOUT, command.output())
        .await
        .map_err(|_| MixError::Timeout(LOOKUP_TIMEOUT))?
        .map_err(MixError::Spawn)?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no error output")
            .to_string();
        return Err(MixError::Failed(reason));
    }

    let tracks = parse_mix(&output.stdout, seed_id)?;
    trace!(count = tracks.len(), "Read YouTube Mix.");
    Ok(tracks)
}

#[derive(Deserialize)]
struct FlatPlaylist {
    #[serde(default)]
    entries: Vec<Option<FlatEntry>>,
}

#[derive(Deserialize)]
struct FlatEntry {
    id: Option<String>,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    live_status: Option<String>,
    #[serde(default)]
    thumbnails: Vec<Thumbnail>,
}

#[derive(Deserialize)]
struct Thumbnail {
    url: String,
    width: Option<u32>,
}

/// Turns yt-dlp's `--flat-playlist --dump-single-json` output into tracks. Skips the seed, live
/// and upcoming streams (which the pipe can't play), and entries without the details a track
/// needs, such as deleted or private videos.
fn parse_mix(json: &[u8], seed_id: &str) -> Result<Vec<VideoMetadata>, serde_json::Error> {
    let playlist: FlatPlaylist = serde_json::from_slice(json)?;

    let tracks = playlist
        .entries
        .into_iter()
        .flatten()
        .filter(|entry| entry.id.as_deref() != Some(seed_id))
        .filter(|entry| {
            !matches!(
                entry.live_status.as_deref(),
                Some("is_live" | "is_upcoming")
            )
        })
        .filter_map(|entry| {
            let id = entry.id.as_deref()?;
            let thumbnail = entry
                .thumbnails
                .iter()
                .max_by_key(|t| t.width.unwrap_or(0))
                .map(|t| t.url.clone())
                .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));

            let track = metadata_utils::assemble_metadata(
                Some(id),
                entry.title.as_deref(),
                entry.channel.as_deref().or(entry.uploader.as_deref()),
                Some(&thumbnail),
            );
            if track.is_none() {
                warn!(id, "Skipped a Mix entry without a title or channel.");
            }
            track
        })
        .collect();

    Ok(tracks)
}

#[cfg(test)]
mod tests {
    use super::parse_mix;

    const SEED: &str = "aaaaaaaaaaa";

    fn entry(id: &str, title: &str) -> String {
        format!(
            r#"{{"id": "{id}", "title": "{title}", "channel": "Channel {id}", "live_status": null,
                "thumbnails": [
                    {{"url": "https://i.ytimg.com/vi/{id}/small.jpg", "width": 168}},
                    {{"url": "https://i.ytimg.com/vi/{id}/large.jpg", "width": 336}}
                ]}}"#
        )
    }

    fn playlist(entries: &[String]) -> Vec<u8> {
        format!(
            r#"{{"_type": "playlist", "id": "RD{SEED}", "entries": [{}]}}"#,
            entries.join(",")
        )
        .into_bytes()
    }

    #[test]
    fn parses_tracks_in_order_without_the_seed() {
        let json = playlist(&[
            entry(SEED, "Seed"),
            entry("bbbbbbbbbbb", "Second"),
            entry("ccccccccccc", "Third &amp; last"),
        ]);

        let tracks = parse_mix(&json, SEED).expect("valid JSON");
        let ids: Vec<_> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["bbbbbbbbbbb", "ccccccccccc"]);

        let second = &tracks[0];
        assert_eq!(second.title, "Second");
        assert_eq!(second.channel, "Channel bbbbbbbbbbb");
        assert_eq!(second.url, "https://youtube.com/watch?v=bbbbbbbbbbb");
        assert_eq!(
            second.thumbnail_url, "https://i.ytimg.com/vi/bbbbbbbbbbb/large.jpg",
            "the widest thumbnail is used"
        );
        assert_eq!(tracks[1].title, "Third & last", "HTML entities are decoded");
    }

    #[test]
    fn skips_live_streams_and_incomplete_entries() {
        let live = entry("lllllllllll", "Live")
            .replace(r#""live_status": null"#, r#""live_status": "is_live""#);
        let upcoming = entry("uuuuuuuuuuu", "Upcoming")
            .replace(r#""live_status": null"#, r#""live_status": "is_upcoming""#);
        let private = r#"{"id": "ppppppppppp", "title": "[Private video]", "channel": null}"#;

        let json = playlist(&[
            live,
            upcoming,
            private.to_string(),
            "null".to_string(),
            entry("kkkkkkkkkkk", "Kept"),
        ]);

        let tracks = parse_mix(&json, SEED).expect("valid JSON");
        let ids: Vec<_> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["kkkkkkkkkkk"]);
    }

    #[test]
    fn falls_back_to_uploader_and_a_default_thumbnail() {
        let json = playlist(&[
            r#"{"id": "bbbbbbbbbbb", "title": "No channel", "uploader": "Uploader"}"#.to_string(),
        ]);

        let tracks = parse_mix(&json, SEED).expect("valid JSON");
        assert_eq!(tracks[0].channel, "Uploader");
        assert_eq!(
            tracks[0].thumbnail_url,
            "https://i.ytimg.com/vi/bbbbbbbbbbb/hqdefault.jpg"
        );
    }

    #[test]
    fn invalid_output_is_an_error() {
        assert!(parse_mix(b"WARNING: not json", SEED).is_err());
    }
}

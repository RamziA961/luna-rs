//! Looks up a video's title, channel and thumbnail with YouTube's oEmbed endpoint: one fast HTTP
//! request (well under 100 ms), with no API key or quota.
//!
//! oEmbed can't say whether a video is live (the stream pipe refuses those), and YouTube refuses
//! it for videos whose owners disabled embedding, which yt-dlp can still play.

use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use tracing::{instrument, trace};

use super::{super::track_metadata::TrackMetadata, metadata_utils};

const ENDPOINT: &str = "https://www.youtube.com/oembed";
/// How long a lookup may take before the caller falls back to yt-dlp.
const TIMEOUT: Duration = Duration::from_secs(5);

/// What oEmbed said about a video.
#[derive(Debug)]
pub(super) enum Lookup {
    Found(TrackMetadata),
    /// The video doesn't exist, or was deleted.
    Missing,
    /// YouTube refused to describe it (private, or embedding disabled), with this status.
    Refused(StatusCode),
}

#[derive(thiserror::Error, Debug)]
pub(super) enum OembedError {
    #[error("oEmbed request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Could not parse the oEmbed response: {0}")]
    Parse(#[from] serde_json::Error),
}

#[derive(Deserialize)]
struct Response {
    title: String,
    author_name: String,
    thumbnail_url: Option<String>,
}

/// Looks up the video `id`.
#[instrument(skip(client))]
pub(super) async fn video(client: &reqwest::Client, id: &str) -> Result<Lookup, OembedError> {
    let video_url = format!("{}{id}", super::SINGLE_URI);
    let response = client
        .get(ENDPOINT)
        .query(&[("format", "json"), ("url", video_url.as_str())])
        .timeout(TIMEOUT)
        .send()
        .await?;

    let status = response.status();
    if matches!(status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND) {
        trace!(%status, "oEmbed has no such video.");
        return Ok(Lookup::Missing);
    }
    if !status.is_success() {
        trace!(%status, "oEmbed refused the video.");
        return Ok(Lookup::Refused(status));
    }

    let body: Response = serde_json::from_slice(&response.bytes().await?)?;
    Ok(into_lookup(id, body))
}

fn into_lookup(id: &str, body: Response) -> Lookup {
    let thumbnail = body
        .thumbnail_url
        .unwrap_or_else(|| metadata_utils::default_thumbnail(id));
    metadata_utils::assemble_metadata(
        Some(id),
        Some(&body.title),
        Some(&body.author_name),
        Some(&thumbnail),
    )
    .map_or(Lookup::Missing, Lookup::Found)
}

#[cfg(test)]
mod tests {
    use super::{Lookup, Response, into_lookup};

    #[test]
    fn response_becomes_a_track() {
        let body: Response = serde_json::from_str(
            r#"{"title": "Never Gonna Give You Up", "author_name": "Rick Astley",
                "author_url": "https://www.youtube.com/@RickAstleyYT", "type": "video",
                "thumbnail_url": "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"}"#,
        )
        .expect("valid JSON");

        let Lookup::Found(track) = into_lookup("dQw4w9WgXcQ", body) else {
            panic!("expected a track");
        };
        assert_eq!(track.title, "Never Gonna Give You Up");
        assert_eq!(track.channel, "Rick Astley");
        assert_eq!(track.url, "https://youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(
            track.thumbnail_url,
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
    }

    #[test]
    fn missing_thumbnail_uses_the_default() {
        let body: Response =
            serde_json::from_str(r#"{"title": "T", "author_name": "A"}"#).expect("valid JSON");
        let Lookup::Found(track) = into_lookup("dQw4w9WgXcQ", body) else {
            panic!("expected a track");
        };
        assert_eq!(
            track.thumbnail_url,
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
    }
}

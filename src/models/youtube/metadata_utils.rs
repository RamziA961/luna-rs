use crate::models::{
    PlaylistMetadata, VideoMetadata,
    youtube::{PLAYLIST_URI, SINGLE_URI},
};
use google_youtube3::api::ThumbnailDetails;
use html_escape::decode_html_entities;
use std::collections::VecDeque;

/// Safely evaluates if the live broadcast state implies an active live stream.
pub fn is_live_stream(live_content: Option<&String>) -> bool {
    live_content.is_some_and(|status| status != "none")
}

/// Cascades down thumbnail options from highest resolution to lowest fallback.
pub fn extract_thumbnail(details: Option<&ThumbnailDetails>) -> Option<&str> {
    let d = details?;
    d.maxres
        .as_ref()
        .or(d.high.as_ref())
        .or(d.medium.as_ref())
        .or(d.standard.as_ref())
        .or(d.default.as_ref())
        .and_then(|t| t.url.as_deref())
}

/// Houses the shared core assembly logic for constructing VideoMetadata structures.
pub fn assemble_metadata(
    id: Option<&str>,
    title: Option<&str>,
    channel: Option<&str>,
    thumbnail_url: Option<&str>,
) -> Option<VideoMetadata> {
    let (id, title, channel, thumb) = (id?, title?, channel?, thumbnail_url?);

    Some(VideoMetadata {
        id: id.to_string(),
        title: decode_html_entities(title).to_string(),
        channel: decode_html_entities(channel).to_string(),
        url: format!("{SINGLE_URI}{id}"),
        thumbnail_url: thumb.to_string(),
    })
}

/// Core assembly constructor for PlaylistMetadata structures.
pub fn assemble_playlist_metadata(
    id: Option<&str>,
    title: Option<&str>,
    channel: Option<&str>,
    thumbnail_url: Option<&str>,
) -> Option<PlaylistMetadata> {
    let (id, title, channel, thumb) = (id?, title?, channel?, thumbnail_url?);

    Some(PlaylistMetadata {
        id: id.to_string(),
        title: decode_html_entities(title).to_string(),
        channel: decode_html_entities(channel).to_string(),
        url: format!("{PLAYLIST_URI}{id}"),
        thumbnail_url: thumb.to_string(),
        items: VecDeque::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use google_youtube3::api::Thumbnail;

    fn thumb(url: &str) -> Option<Thumbnail> {
        Some(Thumbnail {
            url: Some(url.to_string()),
            ..Default::default()
        })
    }

    #[test]
    fn live_stream_detection() {
        assert!(!is_live_stream(None));
        assert!(!is_live_stream(Some(&"none".to_string())));
        assert!(is_live_stream(Some(&"live".to_string())));
        assert!(is_live_stream(Some(&"upcoming".to_string())));
    }

    #[test]
    fn thumbnail_prefers_highest_resolution() {
        let details = ThumbnailDetails {
            default: thumb("default"),
            medium: thumb("medium"),
            high: thumb("high"),
            maxres: thumb("maxres"),
            ..Default::default()
        };
        assert_eq!(extract_thumbnail(Some(&details)), Some("maxres"));

        let details = ThumbnailDetails {
            default: thumb("default"),
            medium: thumb("medium"),
            ..Default::default()
        };
        assert_eq!(extract_thumbnail(Some(&details)), Some("medium"));
    }

    #[test]
    fn thumbnail_missing() {
        assert_eq!(extract_thumbnail(None), None);
        assert_eq!(extract_thumbnail(Some(&ThumbnailDetails::default())), None);
    }

    #[test]
    fn video_metadata_decodes_entities_and_builds_url() {
        let metadata = assemble_metadata(
            Some("dQw4w9WgXcQ"),
            Some("Rock &amp; Roll &#39;Live&#39;"),
            Some("Tom &quot;T&quot;"),
            Some("https://i.ytimg.com/thumb.jpg"),
        )
        .expect("all fields present");

        assert_eq!(metadata.title, "Rock & Roll 'Live'");
        assert_eq!(metadata.channel, "Tom \"T\"");
        assert_eq!(metadata.url, "https://youtube.com/watch?v=dQw4w9WgXcQ");
    }

    #[test]
    fn video_metadata_requires_every_field() {
        let full = [Some("id"), Some("title"), Some("channel"), Some("thumb")];
        for missing in 0..full.len() {
            let mut fields = full;
            fields[missing] = None;
            assert!(
                assemble_metadata(fields[0], fields[1], fields[2], fields[3]).is_none(),
                "missing field index {missing}"
            );
        }
    }

    #[test]
    fn playlist_metadata_builds_url_with_no_items() {
        let metadata = assemble_playlist_metadata(
            Some("PL123"),
            Some("Mix &amp; Match"),
            Some("Channel"),
            Some("https://i.ytimg.com/thumb.jpg"),
        )
        .expect("all fields present");

        assert_eq!(metadata.title, "Mix & Match");
        assert_eq!(metadata.url, "https://youtube.com/playlist?list=PL123");
        assert!(metadata.items.is_empty());
    }
}

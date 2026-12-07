use super::{PLAYLIST_URI, SINGLE_URI};
use crate::models::{Platform, PlaylistMetadata, TrackMetadata};
use std::collections::VecDeque;

/// YouTube's standard thumbnail for a video, which every video has.
pub fn default_thumbnail(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")
}

/// Builds a YouTube track, or `None` if any detail is missing.
pub fn assemble_metadata(
    id: Option<&str>,
    title: Option<&str>,
    channel: Option<&str>,
    thumbnail_url: Option<&str>,
) -> Option<TrackMetadata> {
    let (id, title, channel, thumb) = (id?, title?, channel?, thumbnail_url?);

    Some(TrackMetadata {
        id: id.to_string(),
        platform: Platform::YouTube,
        title: title.to_string(),
        channel: channel.to_string(),
        url: format!("{SINGLE_URI}{id}"),
        thumbnail_url: thumb.to_string(),
    })
}

/// Builds a YouTube playlist with no tracks yet, or `None` if any detail is missing.
pub fn assemble_playlist_metadata(
    id: Option<&str>,
    title: Option<&str>,
    channel: Option<&str>,
    thumbnail_url: Option<&str>,
) -> Option<PlaylistMetadata> {
    let (id, title, channel, thumb) = (id?, title?, channel?, thumbnail_url?);

    Some(PlaylistMetadata {
        id: id.to_string(),
        platform: Platform::YouTube,
        title: title.to_string(),
        channel: channel.to_string(),
        url: format!("{PLAYLIST_URI}{id}"),
        thumbnail_url: thumb.to_string(),
        items: VecDeque::new(),
        skipped: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_thumbnail_is_hqdefault() {
        assert_eq!(
            default_thumbnail("dQw4w9WgXcQ"),
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
    }

    #[test]
    fn video_metadata_keeps_text_as_given_and_builds_url() {
        // oEmbed and yt-dlp return plain text, so a literal "&amp;" in a title is part of it.
        let metadata = assemble_metadata(
            Some("dQw4w9WgXcQ"),
            Some("Rock & Roll &amp; 'Live'"),
            Some("Tom \"T\""),
            Some("https://i.ytimg.com/thumb.jpg"),
        )
        .expect("all fields present");

        assert_eq!(metadata.title, "Rock & Roll &amp; 'Live'");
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
            Some("Mix & Match"),
            Some("Channel"),
            Some("https://i.ytimg.com/thumb.jpg"),
        )
        .expect("all fields present");

        assert_eq!(metadata.title, "Mix & Match");
        assert_eq!(metadata.url, "https://youtube.com/playlist?list=PL123");
        assert!(metadata.items.is_empty());
    }
}

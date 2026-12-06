use crate::models::{
    PlaylistMetadata, VideoMetadata,
    youtube::{PLAYLIST_URI, SINGLE_URI},
};
use html_escape::decode_html_entities;
use std::collections::VecDeque;

/// YouTube's standard thumbnail for a video, which every video has.
pub fn default_thumbnail(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")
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

    #[test]
    fn default_thumbnail_is_hqdefault() {
        assert_eq!(
            default_thumbnail("dQw4w9WgXcQ"),
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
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

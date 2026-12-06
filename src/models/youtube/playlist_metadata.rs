use super::video_metadata::VideoMetadata;
use std::{collections::VecDeque, fmt::Display};

#[derive(Debug, Clone)]
pub struct PlaylistMetadata {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub url: String,
    pub thumbnail_url: String,
    pub items: VecDeque<VideoMetadata>,
}

impl Display for PlaylistMetadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Playlist: {} - {} with {} remaining tracks",
            self.title,
            self.channel,
            self.items.len()
        )
    }
}

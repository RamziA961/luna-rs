use super::{Platform, track_metadata::TrackMetadata};
use std::{collections::VecDeque, fmt::Display};

#[derive(Debug, Clone)]
pub struct PlaylistMetadata {
    pub id: String,
    pub platform: Platform,
    pub title: String,
    /// Who made it, such as a YouTube channel.
    pub channel: String,
    pub url: String,
    /// Empty when the playlist has no artwork.
    pub thumbnail_url: String,
    pub items: VecDeque<TrackMetadata>,
    /// How many of its tracks were left out because they can't be played, such as deleted or
    /// private videos.
    pub skipped: usize,
}

impl Display for PlaylistMetadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Playlist: {} - {} ({}) with {} remaining tracks, {} skipped",
            self.title,
            self.channel,
            self.platform.name(),
            self.items.len(),
            self.skipped
        )
    }
}

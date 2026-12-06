use std::fmt::Display;

use super::Platform;

/// A playable track, from any platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackMetadata {
    /// The platform's ID for the track, such as a YouTube video ID.
    pub id: String,
    pub platform: Platform,
    pub title: String,
    /// Who uploaded it, such as a YouTube channel.
    pub channel: String,
    /// The track's page, which is also what yt-dlp streams.
    pub url: String,
    /// Empty when the track has no artwork.
    pub thumbnail_url: String,
}

impl TrackMetadata {
    /// What identifies the track across platforms, for radio's recently-played list.
    pub fn key(&self) -> (Platform, &str) {
        (self.platform, &self.id)
    }
}

impl Display for TrackMetadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Track: {} - {} ({})",
            self.title,
            self.channel,
            self.platform.name()
        )
    }
}

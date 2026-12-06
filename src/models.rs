mod guild_state;
mod playback_state;
mod queue_element;

pub mod youtube;

pub use guild_state::GuildState;
pub use playback_state::{NextStep, PlaybackState, TrackSource};
pub use queue_element::QueueElement;

pub use youtube::{
    YoutubeMetadata, mix, playlist_metadata::PlaylistMetadata, video_metadata::VideoMetadata,
};

use crate::models::youtube::YoutubeError;

#[derive(thiserror::Error, Debug)]
pub enum LunaError {
    #[error("Initialization Failure. {0}")]
    Initialization(#[from] std::io::Error),
    #[error("Configuration Error. {0}")]
    Configuration(#[from] config::ConfigError),
    #[error("Runtime Error. {0}")]
    Runtime(#[from] Box<RuntimeError>),
}

#[derive(thiserror::Error, Debug)]
pub enum RuntimeError {
    #[error("Internal error occurred. {0}")]
    Internal(#[from] InternalError),

    #[error("Discord error occurred. {0}")]
    Discord(#[from] DiscordError),

    #[error("Youtube error occurred. {0}")]
    Youtube(YoutubeError),

    #[error("{0}")]
    User(String),
}

impl From<YoutubeError> for RuntimeError {
    /// Errors the user caused (a bad link, a private video) are shown to them as they are;
    /// lookup failures stay bot errors.
    fn from(err: YoutubeError) -> Self {
        match err.user_message() {
            Some(message) => Self::User(message.to_string()),
            None => Self::Youtube(err),
        }
    }
}

#[derive(thiserror::Error, Debug)]
pub enum DiscordError {
    #[error("Gateway error: {0}")]
    Gateway(#[from] poise::serenity_prelude::Error),

    #[error("Voice Channel Join Error: {0}")]
    Join(#[from] songbird::error::JoinError),
}

#[derive(thiserror::Error, Debug)]
pub enum InternalError {
    #[error("Guild information missing.")]
    GuildInformationMissing,

    #[error("Unable to locate voice channel.")]
    VoiceChannelMissing,

    #[error("Bad guild state.")]
    BadGuildState,

    #[error("Missing dependency: {0}")]
    DependencyMissing(String),

    #[error("Failed to build the HTTP client: {0}")]
    HttpClient(#[source] reqwest::Error),
}

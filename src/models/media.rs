//! Finds what to play: tracks and playlists by link or search, and related tracks for radio, on
//! each platform the bot supports. Nothing here needs an API key.

pub mod playlist_metadata;
pub mod track_metadata;
pub mod youtube;
mod ytdlp;

use tracing::{info, instrument};

use super::QueueElement;
use playlist_metadata::PlaylistMetadata;
use track_metadata::TrackMetadata;

/// Where a track or playlist comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, strum::IntoStaticStr)]
pub enum Platform {
    #[default]
    #[strum(serialize = "youtube")]
    YouTube,
}

impl Platform {
    /// The platform's name, as users know it.
    pub fn name(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
        }
    }

    /// What the platform calls whoever uploaded a track.
    pub fn uploader_label(self) -> &'static str {
        match self {
            Self::YouTube => "Channel",
        }
    }

    /// The platform a link belongs to, from its host.
    fn of(url: &url::Url) -> Option<Self> {
        let host = url.host_str()?;
        let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
        (host == "youtu.be" || on("youtube.com")).then_some(Self::YouTube)
    }
}

#[derive(thiserror::Error, Debug)]
pub enum MediaError {
    #[error("Not a supported link.")]
    Url,

    #[error("Nothing playable found.")]
    NotFound,

    #[error("No playable search results on {}.", .0.name())]
    NoResults(Platform),

    #[error("Live streams can't be played.")]
    Live,

    #[error("None of the playlist's tracks can be played.")]
    NothingPlayable,

    #[error("{0}")]
    Lookup(#[from] ytdlp::LookupError),
}

impl MediaError {
    /// What to tell the user, for errors caused by what they asked for rather than by the bot.
    pub fn user_message(&self) -> Option<&'static str> {
        Some(match self {
            Self::Url => "That isn't a YouTube video or playlist link.",
            Self::NotFound => {
                "Couldn't find anything playable there. It may be private, deleted or unavailable."
            }
            Self::NoResults(Platform::YouTube) => "Nothing playable on YouTube for that search.",
            Self::Live => "Live streams can't be played yet.",
            Self::NothingPlayable => {
                "None of that playlist's tracks can be played: they're private, deleted or \
                 unavailable."
            }
            Self::Lookup(_) => return None,
        })
    }
}

/// Maps a lookup the platform refused (a missing, private or unavailable video or playlist) to
/// [`MediaError::NotFound`], keeping timeouts and spawn failures as bot errors.
fn refused(err: ytdlp::LookupError) -> MediaError {
    match err {
        ytdlp::LookupError::Failed(reason) => {
            info!(%reason, "The platform refused the lookup.");
            MediaError::NotFound
        }
        other => MediaError::Lookup(other),
    }
}

/// Parses a pasted link, adding `https://` when it has no scheme (`youtu.be/…`).
fn parse_link(link: &str) -> Option<url::Url> {
    let link = link.trim();
    url::Url::parse(link)
        .ok()
        .filter(|url| url.has_host())
        .or_else(|| url::Url::parse(&format!("https://{link}")).ok())
}

/// Loads what a pasted link points to: a track, or a playlist and its playable tracks. `http`
/// looks YouTube videos up with oEmbed.
#[instrument(skip(http))]
pub async fn process_url(http: &reqwest::Client, link: &str) -> Result<QueueElement, MediaError> {
    let url = parse_link(link).ok_or(MediaError::Url)?;
    match Platform::of(&url) {
        Some(Platform::YouTube) => youtube::load(http, &url).await,
        None => Err(MediaError::Url),
    }
}

/// Finds the top playable track for `query` on `platform`.
pub async fn search_track(platform: Platform, query: &str) -> Result<TrackMetadata, MediaError> {
    match platform {
        Platform::YouTube => youtube::search_track(query).await,
    }
}

/// Finds the top playlist for `query` on `platform`, and loads it.
pub async fn search_playlist(
    platform: Platform,
    query: &str,
) -> Result<PlaylistMetadata, MediaError> {
    match platform {
        Platform::YouTube => youtube::search_playlist(query).await,
    }
}

/// Tracks related to `seed`, from its own platform, for radio: YouTube's Mix for it.
pub async fn related_tracks(seed: &TrackMetadata) -> Result<Vec<TrackMetadata>, MediaError> {
    match seed.platform {
        Platform::YouTube => Ok(youtube::mix::fetch_mix(&seed.id).await?),
    }
}

#[cfg(test)]
mod tests {
    use super::{MediaError, Platform, parse_link, refused, ytdlp::LookupError};

    fn platform(link: &str) -> Option<Platform> {
        Platform::of(&parse_link(link).expect("a parseable link"))
    }

    #[test]
    fn links_are_routed_by_host() {
        assert_eq!(
            platform("https://youtu.be/dQw4w9WgXcQ"),
            Some(Platform::YouTube)
        );
        assert_eq!(
            platform("music.youtube.com/watch?v=x"),
            Some(Platform::YouTube)
        );
        assert_eq!(
            platform("https://www.youtube.com/watch?v=x"),
            Some(Platform::YouTube)
        );
        assert_eq!(platform("https://notyoutube.com/watch?v=x"), None);
        assert_eq!(platform("https://youtube.com.evil.com/watch?v=x"), None);
        assert_eq!(platform("https://example.com"), None);
    }

    #[test]
    fn links_without_a_scheme_get_https() {
        let url = parse_link(" youtu.be/dQw4w9WgXcQ ").expect("a parseable link");
        assert_eq!(url.as_str(), "https://youtu.be/dQw4w9WgXcQ");
        assert!(parse_link("not a link").is_none());
    }

    #[test]
    fn refusals_are_not_found_and_other_failures_are_bot_errors() {
        assert!(matches!(
            refused(LookupError::Failed(
                "ERROR: [youtube:tab] PL1: The playlist does not exist.".to_string()
            )),
            MediaError::NotFound
        ));
        assert!(matches!(
            refused(LookupError::Timeout(std::time::Duration::from_secs(1))),
            MediaError::Lookup(_)
        ));
    }

    #[test]
    fn every_user_caused_error_has_a_message() {
        let errors = [
            MediaError::Url,
            MediaError::NotFound,
            MediaError::NoResults(Platform::YouTube),
            MediaError::Live,
            MediaError::NothingPlayable,
        ];
        for err in errors {
            assert!(err.user_message().is_some(), "{err:?} has no message");
        }
        let lookup = MediaError::Lookup(LookupError::Failed("x".to_string()));
        assert!(lookup.user_message().is_none());
    }

    #[test]
    fn metric_labels_are_lowercase_names() {
        assert_eq!(<&str>::from(Platform::YouTube), "youtube");
    }
}

use std::time::Instant;

use async_trait::async_trait;
use songbird::{Event, EventContext, EventHandler};
use tracing::debug;

use crate::{luna_metric_histogram_record, models::Platform};

/// The `/play` subcommand that started a track. Its name is the metric label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
pub enum PlayCommand {
    Url,
    Search,
}

/// What started a track. Its name (`command`, `queue` or `radio`) is the metric label.
#[derive(Debug, Clone, Copy, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
pub enum PlayTrigger {
    /// A `/play` subcommand started it, at `invoked_at`.
    Command {
        command: PlayCommand,
        invoked_at: Instant,
    },
    /// The previous track ended or was skipped, and this one was next in the queue.
    Queue,
    /// Radio mode picked it after the queue ran out.
    Radio,
}

impl PlayTrigger {
    /// A trigger for `command`, invoked now.
    pub fn command(command: PlayCommand) -> Self {
        Self::Command {
            command,
            invoked_at: Instant::now(),
        }
    }
}

/// Records how long a track took to become playable, when songbird fires
/// [`TrackEvent::Playable`] for it: from the bot starting the track, and for a track a `/play`
/// command started, from the command itself. Runs once, then removes itself.
///
/// [`TrackEvent::Playable`]: songbird::TrackEvent::Playable
#[derive(Debug)]
pub struct PlayableTimer {
    trigger: PlayTrigger,
    platform: Platform,
    requested_at: Instant,
}

impl PlayableTimer {
    /// Starts timing a track from `platform` that the bot is starting now.
    pub fn start(trigger: PlayTrigger, platform: Platform) -> Self {
        Self {
            trigger,
            platform,
            requested_at: Instant::now(),
        }
    }
}

#[async_trait]
impl EventHandler for PlayableTimer {
    async fn act(&self, _: &EventContext<'_>) -> Option<Event> {
        let track_start = self.requested_at.elapsed().as_secs_f64();
        let trigger: &'static str = self.trigger.into();
        let platform: &'static str = self.platform.into();
        luna_metric_histogram_record!(
            TrackStartDuration,
            track_start,
            "playback",
            trigger,
            "platform" => platform
        );

        if let PlayTrigger::Command {
            command,
            invoked_at,
        } = self.trigger
        {
            let command: &'static str = command.into();
            let play_to_audio = invoked_at.elapsed().as_secs_f64();
            luna_metric_histogram_record!(
                PlayToAudioDuration,
                play_to_audio,
                "playback",
                command,
                "platform" => platform
            );
            debug!(
                command,
                platform, play_to_audio, track_start, "Track playable."
            );
        } else {
            debug!(trigger, platform, track_start, "Track playable.");
        }

        Some(Event::Cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::{PlayCommand, PlayTrigger};

    #[test]
    fn labels_are_the_variant_names() {
        let label = |trigger: PlayTrigger| -> &'static str { trigger.into() };
        assert_eq!(label(PlayTrigger::command(PlayCommand::Url)), "command");
        assert_eq!(label(PlayTrigger::Queue), "queue");
        assert_eq!(label(PlayTrigger::Radio), "radio");

        let command = |command: PlayCommand| -> &'static str { command.into() };
        assert_eq!(command(PlayCommand::Url), "url");
        assert_eq!(command(PlayCommand::Search), "search");
    }
}

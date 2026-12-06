use std::time::Instant;

use async_trait::async_trait;
use songbird::{Event, EventContext, EventHandler};
use tracing::debug;

use crate::luna_metric_histogram_record;

/// What started a track, for the latency metrics' labels.
#[derive(Debug, Clone, Copy)]
pub enum PlayTrigger {
    /// A `/play` subcommand (`url` or `search`) started it, at `invoked_at`.
    Command {
        name: &'static str,
        invoked_at: Instant,
    },
    /// The previous track ended or was skipped, and this one was next in the queue.
    Queue,
    /// Radio mode picked it after the queue ran out.
    Radio,
}

impl PlayTrigger {
    fn label(&self) -> &'static str {
        match self {
            Self::Command { .. } => "command",
            Self::Queue => "queue",
            Self::Radio => "radio",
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
    requested_at: Instant,
}

impl PlayableTimer {
    /// Starts timing a track the bot is starting now.
    pub fn start(trigger: PlayTrigger) -> Self {
        Self {
            trigger,
            requested_at: Instant::now(),
        }
    }
}

#[async_trait]
impl EventHandler for PlayableTimer {
    async fn act(&self, _: &EventContext<'_>) -> Option<Event> {
        let track_start = self.requested_at.elapsed().as_secs_f64();
        let trigger = self.trigger.label();
        luna_metric_histogram_record!(TrackStartDuration, track_start, "playback", trigger);

        if let PlayTrigger::Command { name, invoked_at } = self.trigger {
            let play_to_audio = invoked_at.elapsed().as_secs_f64();
            luna_metric_histogram_record!(PlayToAudioDuration, play_to_audio, "playback", name);
            debug!(
                command = name,
                play_to_audio, track_start, "Track playable."
            );
        } else {
            debug!(trigger, track_start, "Track playable.");
        }

        Some(Event::Cancel)
    }
}

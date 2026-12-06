use async_trait::async_trait;
use poise::serenity_prelude::{self, ChannelId, CreateMessage};
use songbird::{Event, EventContext, EventHandler, tracks::PlayMode};
use tracing::{error, instrument};

use crate::models::{Platform, TrackMetadata};

/// Tells the channel a track couldn't be played, when songbird fires
/// [`TrackEvent::Error`] for it. Attached to each track as it starts, so the message goes to the
/// same channel as its "Now Playing" announcement. The failed track also ends, which moves the
/// queue on.
///
/// [`TrackEvent::Error`]: songbird::TrackEvent::Error
pub struct ErrorHandler {
    serenity_ctx: serenity_prelude::Context,
    channel_id: ChannelId,
    title: String,
    platform: Platform,
}

impl ErrorHandler {
    pub fn new(
        serenity_ctx: serenity_prelude::Context,
        channel_id: ChannelId,
        track: &TrackMetadata,
    ) -> Self {
        Self {
            serenity_ctx,
            channel_id,
            title: track.title.clone(),
            platform: track.platform,
        }
    }
}

/// What to tell users about a track that failed, by platform. On YouTube a live stream is the
/// usual cause for a link, since the stream pipe refuses them and oEmbed can't tell them apart
/// beforehand.
fn failure_message(title: &str, platform: Platform) -> String {
    match platform {
        Platform::YouTube => format!(
            "Couldn't play **{title}**. Live streams can't be played yet, and some videos can't \
             be streamed."
        ),
    }
}

#[async_trait]
impl EventHandler for ErrorHandler {
    #[instrument(skip_all, fields(title = %self.title))]
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let EventContext::Track(track_events) = ctx else {
            error!("Generic or driver error event fired.");
            return None;
        };

        for (state, handle) in *track_events {
            if let PlayMode::Errored(err) = &state.playing {
                error!(err = %err, "Track playback error detected.");
                let embed =
                    crate::embeds::create_error_embed(&failure_message(&self.title, self.platform));
                if let Err(e) = self
                    .channel_id
                    .send_message(&self.serenity_ctx, CreateMessage::default().embed(embed))
                    .await
                {
                    error!(err = %e, "Failed to send the playback error message.");
                }
                let _ = handle.stop();
            }
        }

        Some(Event::Cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::{Platform, failure_message};

    #[test]
    fn failure_message_names_the_track_and_likely_cause() {
        let youtube = failure_message("lofi hip hop radio", Platform::YouTube);
        assert!(youtube.starts_with("Couldn't play **lofi hip hop radio**."));
        assert!(youtube.contains("Live streams"));
    }
}

use async_trait::async_trait;
use poise::serenity_prelude::{self, CacheHttp, GuildChannel, GuildId};
use songbird::{Event, EventContext, EventHandler, input::Input};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{Mutex, RwLock};
use tracing::{error, instrument, trace};

use crate::{
    embeds,
    event_handlers::{
        error_handler::ErrorHandler,
        playable_timer::{PlayTrigger, PlayableTimer},
    },
    models::{GuildState, NextStep, TrackMetadata, TrackSource, media},
    stream::YtDlpPipe,
};

/// Plays tracks for one guild and moves the queue on when a track ends.
///
/// Each playing track carries its own handler, tagged with the [`PlaybackState`] generation it
/// was started with. End events from a track that is no longer current (after /stop, or after
/// another track replaced it) are ignored, so only the current track can advance the queue.
///
/// [`PlaybackState`]: crate::models::PlaybackState
#[derive(Debug, Clone)]
pub struct QueueHandler {
    serenity_ctx: serenity_prelude::Context,
    guild_id: GuildId,
    guild_channel: GuildChannel,
    guild_map: Arc<RwLock<HashMap<String, GuildState>>>,
    handler: Arc<Mutex<songbird::Call>>,
    generation: u64,
}

impl QueueHandler {
    pub fn new(
        serenity_ctx: serenity_prelude::Context,
        guild_id: &GuildId,
        guild_channel: GuildChannel,
        guild_map: Arc<RwLock<HashMap<String, GuildState>>>,
        handler: Arc<Mutex<songbird::Call>>,
    ) -> Self {
        Self {
            serenity_ctx,
            guild_id: *guild_id,
            guild_channel,
            guild_map,
            handler,
            generation: 0,
        }
    }

    fn guild_key(&self) -> String {
        self.guild_id.to_string()
    }

    /// Plays `track` as the track for `generation`, optionally announcing it first. `trigger`
    /// says what started it, for the latency metrics.
    ///
    /// If playback moved on while the track was being set up (for example a /stop), the new
    /// track is stopped straight away instead of being recorded as current.
    #[instrument(skip(self, announcement), fields(guild_id = %self.guild_id))]
    pub async fn play(
        &self,
        track: TrackMetadata,
        generation: u64,
        announcement: Option<serenity_prelude::CreateEmbed>,
        trigger: PlayTrigger,
    ) {
        let timer = PlayableTimer::start(trigger, track.platform);

        if let Some(embed) = announcement
            && let Err(e) = self
                .guild_channel
                .send_message(
                    self.serenity_ctx.http(),
                    serenity_prelude::CreateMessage::default().embed(embed),
                )
                .await
        {
            error!(err = %e, "Failed to send playback embed notification.");
        }

        // The pipe starts when songbird begins playback; failures end the track with an error
        // event, which also fires TrackEvent::End and moves the queue on.
        let error_handler =
            ErrorHandler::new(self.serenity_ctx.clone(), self.guild_channel.id, &track);
        let track_input: Input = YtDlpPipe::new(track.url).into();
        let track_handle = self.handler.lock().await.play_input(track_input);

        let end_handler = Self {
            generation,
            ..self.clone()
        };
        if let Err(e) = track_handle.add_event(Event::Track(songbird::TrackEvent::End), end_handler)
        {
            error!(err = %e, "Failed to attach the end-of-track handler.");
        }
        if let Err(e) =
            track_handle.add_event(Event::Track(songbird::TrackEvent::Error), error_handler)
        {
            error!(err = %e, "Failed to attach the playback error handler.");
        }
        if let Err(e) = track_handle.add_event(Event::Track(songbird::TrackEvent::Playable), timer)
        {
            error!(err = %e, "Failed to attach the playback timer.");
        }

        let mut map_guard = self.guild_map.write().await;
        let is_current = map_guard
            .get_mut(&self.guild_key())
            .filter(|state| state.playback_state.is_current_generation(generation))
            .map(|state| {
                state
                    .playback_state
                    .set_track_handle(Some(track_handle.clone()))
            })
            .is_some();

        if !is_current {
            trace!(
                generation,
                "Playback moved on while starting the track; stopping it."
            );
            let _ = track_handle.stop();
        }
    }

    /// Reads tracks related to `seed` (on YouTube, its Mix) into the radio pool, and returns the
    /// first if it should still play.
    async fn fetch_radio_track(
        &self,
        seed: &TrackMetadata,
        generation: u64,
    ) -> Option<TrackMetadata> {
        trace!(%seed, "Queue and radio pool empty. Fetching related tracks.");

        let mix = match media::related_tracks(seed).await {
            Ok(tracks) => Some(tracks),
            Err(e) => {
                error!(err = %e, platform = seed.platform.name(), "Radio mode failed to read related tracks.");
                None
            }
        };

        let mut map_guard = self.guild_map.write().await;
        let state = map_guard.get_mut(&self.guild_key())?;
        let next = state.playback_state.radio_mix_fetched(generation, mix);
        if next.is_none() {
            trace!(
                generation,
                "No radio track to play; the fetch failed, had nothing new, or playback moved on."
            );
        }
        next
    }
}

#[async_trait]
impl EventHandler for QueueHandler {
    #[instrument(skip_all, fields(guild_id = %self.guild_id, generation = self.generation))]
    async fn act(&self, _e: &EventContext<'_>) -> Option<Event> {
        trace!("Track has ended. Handler called to action.");

        let next = {
            let mut map_guard = self.guild_map.write().await;
            let guild_state = map_guard.get_mut(&self.guild_key())?;
            guild_state.playback_state.on_track_end(self.generation)
        };

        match next {
            NextStep::Stale => {
                trace!("End event from a track that is no longer current; ignoring.");
            }
            NextStep::Stop => {
                trace!("No track to play, stopping playback.");
            }
            NextStep::Play {
                track,
                generation,
                source,
            } => {
                trace!(?track, ?source, "Next track resolved for playback.");
                let embed = match source {
                    TrackSource::Queue => embeds::create_playing_track_embed(&track),
                    TrackSource::Radio => embeds::create_radio_playing_embed(&track),
                };
                let trigger = match source {
                    TrackSource::Queue => PlayTrigger::Queue,
                    TrackSource::Radio => PlayTrigger::Radio,
                };
                self.play(track, generation, Some(embed), trigger).await;
            }
            NextStep::FetchRadio { seed, generation } => {
                if let Some(track) = self.fetch_radio_track(&seed, generation).await {
                    trace!(?track, "Radio track resolved for playback.");
                    let embed = embeds::create_radio_playing_embed(&track);
                    self.play(track, generation, Some(embed), PlayTrigger::Radio)
                        .await;
                }
            }
        }

        None
    }
}

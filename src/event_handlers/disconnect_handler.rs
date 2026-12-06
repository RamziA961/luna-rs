use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use poise::serenity_prelude::GuildId;
use songbird::{Event, EventContext, EventHandler};
use tokio::sync::RwLock;
use tracing::{error, instrument, trace};

use crate::models::GuildState;

#[derive(Debug)]
pub struct DisconnectHandler {
    guild_id: GuildId,
    guild_map: Arc<RwLock<HashMap<String, GuildState>>>,
    handler: Arc<songbird::Songbird>,
}

impl DisconnectHandler {
    pub fn new(
        guild_id: &GuildId,
        guild_map: Arc<RwLock<HashMap<String, GuildState>>>,
        handler: Arc<songbird::Songbird>,
    ) -> Self {
        Self {
            guild_id: *guild_id,
            guild_map,
            handler,
        }
    }
}

#[async_trait]
impl EventHandler for DisconnectHandler {
    #[instrument(skip_all, fields(guild_id = %self.guild_id))]
    async fn act(&self, _e: &EventContext<'_>) -> Option<Event> {
        trace!("Disconnected from a voice channel. Cleaning up guild state.");

        let guild_key = self.guild_id.to_string();

        // Scope the write lock block tightly to free it before the async .await call below
        {
            let mut guard = self.guild_map.write().await;
            if guard.remove(&guild_key).is_none() {
                trace!("Guild state was already cleared (likely by inactivity handler).");
            }
        } // `guard` is explicitly dropped here automatically

        // Each track's QueueHandler holds this Call, so a track left playing keeps the Call, and
        // with it the track and its yt-dlp/ffmpeg processes, alive after removal. Dropping the
        // tracks breaks that cycle. The guild state is already gone, so their end events are
        // ignored rather than starting the next track.
        if let Some(call) = self.handler.get(self.guild_id) {
            call.lock().await.stop();
        }

        // Ensure songbird removes its internal voice call handle regardless of map state
        if let Err(e) = self.handler.remove(self.guild_id).await {
            error!(err = %e, "Failed to remove guild songbird state from manager.");
        }

        None
    }
}

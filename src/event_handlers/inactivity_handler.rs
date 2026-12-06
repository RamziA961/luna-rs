use async_trait::async_trait;
use poise::serenity_prelude::GuildId;
use songbird::{Event, EventContext, EventHandler};
use std::sync::Arc;
use tracing::{error, instrument, trace};

#[derive(Debug)]
pub struct InactivityHandler {
    guild_id: GuildId,
    cache: Arc<poise::serenity_prelude::Cache>,
    handler: Arc<songbird::Songbird>,
}

impl InactivityHandler {
    pub fn new(
        guild_id: &GuildId,
        handler: Arc<songbird::Songbird>,
        cache: Arc<poise::serenity_prelude::Cache>,
    ) -> Self {
        Self {
            guild_id: *guild_id,
            handler,
            cache,
        }
    }
}

#[async_trait]
impl EventHandler for InactivityHandler {
    #[instrument(skip_all, fields(guild_id = %self.guild_id))]
    async fn act(&self, _e: &EventContext<'_>) -> Option<Event> {
        let should_leave = {
            let guild = self.cache.guild(self.guild_id)?;

            let bot_id = self.cache.current_user().id;
            let target_channel = guild.voice_states.get(&bot_id)?.channel_id?;

            // Voice states from the initial guild snapshot carry no member data, so fall back to
            // the member and user caches. Unknown users count as human so we never leave early.
            let is_bot = |vs: &poise::serenity_prelude::VoiceState| {
                vs.member
                    .as_ref()
                    .map(|m| m.user.bot)
                    .or_else(|| guild.members.get(&vs.user_id).map(|m| m.user.bot))
                    .or_else(|| self.cache.user(vs.user_id).map(|u| u.bot))
                    .unwrap_or(false)
            };

            let has_humans = guild
                .voice_states
                .values()
                .filter(|vs| vs.channel_id == Some(target_channel) && vs.user_id != bot_id)
                .any(|vs| !is_bot(vs));

            Some(!has_humans)
        }
        .unwrap_or(false);

        if should_leave {
            trace!("Voice channel is empty of humans. Leaving channel.");

            if let Err(e) = self.handler.leave(self.guild_id).await {
                error!(err = %e, "Could not leave voice channel");
            }
        }

        None
    }
}

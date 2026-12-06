use std::time::Duration;

use crate::{
    event_handlers::{
        disconnect_handler::DisconnectHandler, error_handler::ErrorHandler,
        inactivity_handler::InactivityHandler,
    },
    models::{DiscordError, InternalError, RuntimeError},
    server::Context,
};
use songbird::{CoreEvent, Event};
use tracing::{error, instrument, trace};

/// Joins the author's voice channel unless the bot is already in, or joining, a channel in this
/// guild.
///
/// Whether to join is decided from songbird's own connection state, under the call's lock.
/// `Call::join` records the target channel before it releases the lock, so of two simultaneous
/// `/play`s only the first joins and registers the event handlers; the second sees the
/// connection in progress and returns.
#[instrument(skip_all)]
pub async fn join_channel(ctx: Context<'_>) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    // Isolate the cache lookup inside a temporary scope block to avoid Send/Sync lifetime leaks.
    let channel_id = {
        ctx.guild()
            .as_deref()
            .and_then(|guild| guild.voice_states.get(&ctx.author().id))
            .and_then(|voice_state| voice_state.channel_id)
    }
    .ok_or(InternalError::VoiceChannelMissing)?;

    let manager = songbird::get(ctx.serenity_context())
        .await
        .ok_or_else(|| InternalError::DependencyMissing("Songbird Voice Client".to_string()))?;

    let call_lock = manager.get_or_insert(guild_id);

    let join = {
        let mut call = call_lock.lock().await;

        if let Some(current) = call.current_channel() {
            trace!(?current, "Already in or joining a voice channel.");
            return Ok(());
        }

        // A Call can outlive a connection; start from a clean set of handlers.
        call.remove_all_global_events();

        // Triggered when the bot is disconnected or kicked from the voice region channel
        call.add_global_event(
            Event::Core(CoreEvent::DriverDisconnect),
            DisconnectHandler::new(&guild_id, ctx.data().guild_map.clone(), manager.clone()),
        );

        // Run the inactivity check loop every 30s to see if humans left
        call.add_global_event(
            Event::Periodic(Duration::from_secs(30), None),
            InactivityHandler::new(
                &guild_id,
                manager.clone(),
                ctx.serenity_context().cache.clone(),
            ),
        );

        // Intercept media streaming decoding/io errors
        call.add_global_event(
            Event::Track(songbird::TrackEvent::Error),
            ErrorHandler::new(ctx.serenity_context().clone(), channel_id),
        );

        // Sends the join request. The connection is awaited below, after the lock is released,
        // because songbird needs the lock to process Discord's reply.
        call.join(channel_id).await
    };

    let joined = match join {
        Ok(connecting) => connecting.await,
        Err(e) => Err(e),
    };

    if let Err(e) = joined {
        error!(err = %e, "Could not join voice channel {channel_id} in guild {guild_id}");
        // songbird keeps the target channel after a failed join; forget it so the next /play
        // tries again instead of assuming the bot is connected.
        if let Err(e) = manager.remove(guild_id).await {
            error!(err = %e, "Failed to clean up after the failed join.");
        }
        return Err(DiscordError::Join(e).into());
    }

    Ok(())
}

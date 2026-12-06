use crate::{
    embeds::{self, create_info_embed},
    event_handlers::queue_handler::QueueHandler,
    models::{DiscordError, InternalError, QueueElement, RuntimeError},
    server::Context,
};
use tracing::{error, instrument, trace};

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn start_queue_playback(ctx: &Context<'_>) -> Result<(), RuntimeError> {
    trace!("Attempting to start queue playback");
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let channel = ctx
        .guild_channel()
        .await
        .ok_or(InternalError::GuildInformationMissing)?;

    let manager = songbird::get(ctx.serenity_context()).await.ok_or_else(|| {
        error!("Failed to get songbird manager from context.");
        InternalError::DependencyMissing("Songbird".to_string())
    })?;

    let started = {
        let mut map_guard = ctx.data().guild_map.write().await;
        let guild_state = map_guard
            .get_mut(&guild_id.to_string())
            .ok_or(InternalError::BadGuildState)?;
        guild_state.playback_state.start_if_idle()
    };

    let Some((track, generation)) = started else {
        trace!("Playback already in progress or nothing queued.");
        return Ok(());
    };

    let queue_handler = QueueHandler::new(
        ctx.serenity_context().clone(),
        &guild_id,
        channel,
        ctx.data().guild_map.clone(),
        manager.get_or_insert(guild_id),
        ctx.data().youtube_client.clone(),
    );

    // The command's reply already announces the first track.
    queue_handler.play(track, generation, None).await;

    Ok(())
}

#[instrument(skip(ctx), fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn add_element_to_queue(
    ctx: &Context<'_>,
    queue_element: QueueElement,
) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let mut map_guard = ctx.data().guild_map.write().await;
    let guild_state = map_guard.entry(guild_id.to_string()).or_default();
    guild_state.playback_state.enqueue(queue_element.clone());

    let is_playing = guild_state.playback_state.is_playing();

    drop(map_guard);

    let embed = match queue_element {
        QueueElement::Track(t) if is_playing => embeds::create_queued_track_embed(&t),
        QueueElement::Track(t) => embeds::create_playing_track_embed(&t),
        QueueElement::Playlist(p) if is_playing => embeds::create_queued_playlist_embed(&p),
        QueueElement::Playlist(p) => embeds::create_playing_playlist_embed(&p),
    };

    ctx.send(poise::CreateReply::default().embed(embed))
        .await
        .map_err(DiscordError::Gateway)?;
    Ok(())
}

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn stop(ctx: &Context<'_>) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    {
        let mut map_guard = ctx.data().guild_map.write().await;
        trace!(%guild_id, "Resetting guild state.");
        if let Some(state) = map_guard.get_mut(&guild_id.to_string()) {
            state.playback_state.reset();
        }
    }

    trace!("Stopping current track.");
    let handler = songbird::get(ctx.serenity_context())
        .await
        .and_then(|manager| manager.get(guild_id));

    let Some(handle) = handler else {
        trace!("Nothing currently playing.");
        return Err(RuntimeError::User(
            "Nothing is currently playing.".to_string(),
        ));
    };

    handle.lock().await.stop();

    ctx.send(poise::CreateReply::default().embed(create_info_embed(
        "Playback Stopped",
        "The queue has been cleared and playback has been halted.",
    )))
    .await
    .map_err(DiscordError::Gateway)?;

    Ok(())
}

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn pause(ctx: &Context<'_>) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let track_data = {
        let map_guard = ctx.data().guild_map.read().await;
        map_guard.get(&guild_id.to_string()).map(|state| {
            (
                state.playback_state.get_current_track().clone(),
                state.playback_state.get_track_handle().clone(),
            )
        })
    };

    let Some((Some(current_track), Some(track_handle))) = track_data else {
        return Err(RuntimeError::User(
            "Nothing is currently playing.".to_string(),
        ));
    };

    let _ = track_handle.pause();
    ctx.send(poise::CreateReply::default().embed(embeds::create_paused_embed(&current_track)))
        .await
        .map_err(DiscordError::Gateway)?;
    Ok(())
}

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn resume(ctx: &Context<'_>) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let track_data = {
        let map_guard = ctx.data().guild_map.read().await;
        map_guard.get(&guild_id.to_string()).map(|state| {
            (
                state.playback_state.get_current_track().clone(),
                state.playback_state.get_track_handle().clone(),
            )
        })
    };

    let Some((Some(current_track), Some(track_handle))) = track_data else {
        return Err(RuntimeError::User(
            "Nothing is currently playing.".to_string(),
        ));
    };

    let _ = track_handle.play();
    ctx.send(
        poise::CreateReply::default().embed(embeds::create_resume_track_embed(&current_track)),
    )
    .await
    .map_err(DiscordError::Gateway)?;

    Ok(())
}

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default(), user_id = %ctx.author().id))]
pub async fn skip(ctx: &Context<'_>, n: usize) -> Result<(), RuntimeError> {
    trace!("Skip executed with n={n}");

    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let mut map_guard = ctx.data().guild_map.write().await;
    let guild_state = map_guard
        .get_mut(&guild_id.to_string())
        .ok_or(InternalError::BadGuildState)?;

    let Some(track_handle) = guild_state.playback_state.get_track_handle().clone() else {
        return Err(RuntimeError::User("The queue is empty.".to_string()));
    };

    let mut skipped = 0;
    for _ in 0..(n.saturating_sub(1)) {
        guild_state.playback_state.dequeue();
        skipped += 1;
    }

    // Stopping the track fires its end event; the queue handler then starts whatever is next.
    let _ = track_handle.stop();
    skipped += 1;

    let next = guild_state.playback_state.peek_next_track().cloned();
    let is_radio = guild_state.playback_state.is_radio_mode_enabled();
    let remaining_queued = guild_state.playback_state.number_of_tracks_queued();

    drop(map_guard);
    trace!("Skipped {skipped} tracks of requested n={n}.");

    match next {
        Some(t) => {
            ctx.send(
                poise::CreateReply::default().embed(embeds::create_skip_track_embed(
                    &t,
                    skipped,
                    remaining_queued,
                )),
            )
            .await
        }
        None if is_radio => {
            ctx.send(poise::CreateReply::default().embed(create_info_embed(
                "Queue Empty",
                "Radio Mode is active. Searching for a new track...",
            )))
            .await
        }
        None => {
            ctx.send(poise::CreateReply::default().embed(create_info_embed(
                "Playback Stopped",
                &format!("Skipped {} track(s). The queue is exhausted.", skipped),
            )))
            .await
        }
    }
    .map_err(DiscordError::Gateway)?;

    Ok(())
}

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn show_queue(ctx: &Context<'_>) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let queue_info = {
        let map_guard = ctx.data().guild_map.read().await;
        let guild_state = map_guard
            .get(&guild_id.to_string())
            .ok_or(InternalError::BadGuildState)?;

        Some((
            guild_state.playback_state.next_items_queued(5),
            guild_state.playback_state.number_of_tracks_queued(),
            guild_state.playback_state.number_of_items_queued(),
        ))
    };

    let Some((next_tracks, n_tracks, n_items)) = queue_info else {
        return Err(RuntimeError::User("The queue is empty.".to_string()));
    };

    if n_items == 0 {
        return Err(RuntimeError::User("The queue is empty.".to_string()));
    } else {
        ctx.send(
            poise::CreateReply::default().embed(embeds::create_queue_overview_embed(
                &next_tracks,
                n_tracks,
                n_items,
            )),
        )
        .await
        .map_err(DiscordError::Gateway)?;
    }

    Ok(())
}

#[instrument(skip_all, fields(guild_id = %ctx.guild_id().unwrap_or_default()))]
pub async fn toggle_radio_mode(ctx: &Context<'_>) -> Result<(), RuntimeError> {
    let guild_id = ctx
        .guild_id()
        .map(|gid| gid.to_string())
        .ok_or(InternalError::GuildInformationMissing)?;

    let (is_radio_on, seed_track) = {
        let mut map_guard = ctx.data().guild_map.write().await;
        let guild_state = map_guard
            .get_mut(&guild_id)
            .ok_or(InternalError::GuildInformationMissing)?;

        guild_state.playback_state.toggle_radio_mode();
        guild_state.playback_state.is_radio_mode_enabled();

        (
            guild_state.playback_state.is_radio_mode_enabled(),
            guild_state.playback_state.get_current_track().clone(),
        )
    };

    ctx.send(
        poise::CreateReply::default()
            .embed(embeds::create_radio_embed(is_radio_on, seed_track.as_ref())),
    )
    .await
    .map_err(DiscordError::Gateway)?;

    Ok(())
}

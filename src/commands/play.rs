use crate::{
    actions::{channel_actions, playback_actions},
    checks::{author_in_shared_voice_channel, author_in_voice_channel},
    event_handlers::playable_timer::{PlayCommand, PlayTrigger},
    models::{DiscordError, Platform, QueueElement, RuntimeError, media},
    server::Context,
};
use tracing::{instrument, trace};

#[derive(Debug, Default, poise::ChoiceParameter)]
pub enum ResourceType {
    #[default]
    Track,
    Playlist,
}

#[poise::command(slash_command, subcommands("url", "search"))]
pub async fn play(_: Context<'_>) -> Result<(), RuntimeError> {
    Ok(())
}

/// Play a track or playlist using a URL or search query.
#[instrument(skip(ctx))]
#[poise::command(
    slash_command,
    check = "author_in_voice_channel",
    check = "author_in_shared_voice_channel"
)]
pub async fn url(
    ctx: Context<'_>,
    #[description = "URL of the desired resource."] path: String,
) -> Result<(), RuntimeError> {
    let trigger = PlayTrigger::command(PlayCommand::Url);
    // Joining voice can take seconds; defer first so Discord's 3 s response window isn't missed.
    ctx.defer().await.map_err(DiscordError::Gateway)?;
    channel_actions::join_channel(ctx).await?;

    let queue_element = media::process_url(&ctx.data().http, &path).await?;

    trace!(queue_element=%queue_element, "Adding queue element to queue.");
    playback_actions::add_element_to_queue(&ctx, queue_element).await?;
    playback_actions::start_queue_playback(&ctx, trigger).await?;
    Ok(())
}

/// Search for a resource to play using a query. The default resource type is a video/track.
#[instrument(skip(ctx))]
#[poise::command(
    slash_command,
    check = "author_in_voice_channel",
    check = "author_in_shared_voice_channel"
)]
pub async fn search(
    ctx: Context<'_>,

    #[description = "The type of the desired resource for a search query."] resource_type: Option<
        ResourceType,
    >,

    #[description = "Search query to the requested track or playlist."] query: String,
) -> Result<(), RuntimeError> {
    let trigger = PlayTrigger::command(PlayCommand::Search);
    // Joining voice can take seconds; defer first so Discord's 3 s response window isn't missed.
    ctx.defer().await.map_err(DiscordError::Gateway)?;
    channel_actions::join_channel(ctx).await?;

    let platform = Platform::YouTube;
    let queue_element = match resource_type.unwrap_or_default() {
        ResourceType::Track => media::search_track(platform, &query)
            .await
            .map(QueueElement::Track),
        ResourceType::Playlist => media::search_playlist(platform, &query)
            .await
            .map(QueueElement::Playlist),
    }?;

    trace!(queue_element=%queue_element, "Adding queue element to queue.");
    playback_actions::add_element_to_queue(&ctx, queue_element).await?;
    playback_actions::start_queue_playback(&ctx, trigger).await?;
    Ok(())
}

use poise::serenity_prelude::{self, Color, CreateEmbedFooter, Timestamp};

use crate::models::{Platform, PlaylistMetadata, QueueElement, TrackMetadata};

/// Base template with color and timestamp
fn create_embed_template() -> serenity_prelude::CreateEmbed {
    serenity_prelude::CreateEmbed::new()
        .color(Color::DARK_ORANGE)
        .timestamp(Timestamp::now())
}

/// Adds the artwork, when there is any (Discord refuses an empty thumbnail URL), and names the
/// platform in the footer.
fn with_artwork(
    embed: serenity_prelude::CreateEmbed,
    thumbnail_url: &str,
    platform: Platform,
) -> serenity_prelude::CreateEmbed {
    let embed = embed.footer(CreateEmbedFooter::new(platform.name()));
    if thumbnail_url.is_empty() {
        embed
    } else {
        embed.thumbnail(thumbnail_url)
    }
}

/// Helper to consistently format track data across all embeds
fn populate_track_info(
    embed: serenity_prelude::CreateEmbed,
    track: &TrackMetadata,
) -> serenity_prelude::CreateEmbed {
    let embed = embed
        .field("Track", format!("[{}]({})", track.title, track.url), false)
        .field(track.platform.uploader_label(), &track.channel, true);
    with_artwork(embed, &track.thumbnail_url, track.platform)
}

/// Helper to consistently format playlist data across all embeds
fn populate_playlist_info(
    embed: serenity_prelude::CreateEmbed,
    playlist: &PlaylistMetadata,
) -> serenity_prelude::CreateEmbed {
    let embed = embed
        .field(
            "Playlist",
            format!("[{}]({})", playlist.title, playlist.url),
            false,
        )
        .field(playlist.platform.uploader_label(), &playlist.channel, true);
    with_artwork(embed, &playlist.thumbnail_url, playlist.platform)
}

/// Use for general info or status updates
pub fn create_info_embed(title: &str, message: &str) -> serenity_prelude::CreateEmbed {
    create_embed_template().title(title).description(message)
}

/// Use for success confirmations
pub fn create_success_embed(title: &str, message: &str) -> serenity_prelude::CreateEmbed {
    create_embed_template()
        .color(Color::DARK_GREEN)
        .title(title)
        .description(message)
}

/// Use for errors or failed operations
pub fn create_error_embed(message: &str) -> serenity_prelude::CreateEmbed {
    create_embed_template()
        .color(Color::RED) // Immediate visual cue for an issue
        .title("Error")
        .description(message)
}

// --- Playlist Embeds ---

/// Says how many of the playlist's tracks were left out, if any.
fn with_skipped(
    embed: serenity_prelude::CreateEmbed,
    playlist: &PlaylistMetadata,
) -> serenity_prelude::CreateEmbed {
    match playlist.skipped {
        0 => embed,
        skipped => embed.field("Skipped", skipped_note(skipped), false),
    }
}

fn skipped_note(skipped: usize) -> String {
    let tracks = if skipped == 1 { "track" } else { "tracks" };
    format!("{skipped} {tracks} can't be played (private, deleted or unavailable).")
}

pub fn create_queued_playlist_embed(playlist: &PlaylistMetadata) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template().title("Playlist Queued");
    let embed = populate_playlist_info(embed, playlist).field(
        "Total Tracks",
        playlist.items.len().to_string(),
        true,
    );
    with_skipped(embed, playlist)
}

pub fn create_playing_playlist_embed(playlist: &PlaylistMetadata) -> serenity_prelude::CreateEmbed {
    let mut embed = create_embed_template().title("Now Playing Playlist");
    embed = populate_playlist_info(embed, playlist).field(
        "Total Tracks",
        playlist.items.len().to_string(),
        true,
    );
    embed = with_skipped(embed, playlist);

    if let Some(first) = playlist.items.front() {
        embed = embed.field(
            "Up Next",
            format!("[{}]({})", first.title, first.url),
            false,
        );
    }
    embed
}

// --- Track Embeds ---

pub fn create_queued_track_embed(track: &TrackMetadata) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template().title("Track Queued");
    populate_track_info(embed, track)
}

pub fn create_playing_track_embed(track: &TrackMetadata) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template().title("Now Playing");
    populate_track_info(embed, track)
}

pub fn create_resume_track_embed(track: &TrackMetadata) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template().title("Playback Resumed");
    populate_track_info(embed, track)
}

pub fn create_paused_embed(track: &TrackMetadata) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template().title("Playback Paused");
    populate_track_info(embed, track)
}

// --- Skip Embeds ---

pub fn create_skip_track_embed(
    track: &TrackMetadata,
    skipped: usize,
    remaining: usize,
) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template()
        .title("Track Skipped")
        .description(format!(
            "Skipped {skipped} track(s). Tracks remaining: {remaining}"
        ));
    populate_track_info(embed, track)
}

pub fn create_skip_playlist_embed(
    playlist: &PlaylistMetadata,
    skipped: usize,
    remaining: usize,
) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template()
        .title("Playlist Skipped")
        .description(format!(
            "Skipped {skipped} track(s). Tracks remaining: {remaining}"
        ));
    populate_playlist_info(embed, playlist)
}

// --- Queue Overview ---

pub fn create_queue_overview_embed(
    next_tracks: &[QueueElement],
    n_tracks: usize,
    n_items: usize,
) -> serenity_prelude::CreateEmbed {
    let mut embed = create_embed_template()
        .title("Queue Overview")
        .field("Queued Items", n_items.to_string(), true)
        .field("Queued Tracks", n_tracks.to_string(), true);

    for (i, element) in next_tracks.iter().enumerate() {
        match element {
            QueueElement::Track(track) => {
                if i == 0 {
                    embed = embed.thumbnail(&track.thumbnail_url);
                }
                embed = embed.field(
                    format!("{}. {}", i + 1, track.title),
                    format!("{} | [Link]({})", track.channel, track.url),
                    false,
                );
            }
            QueueElement::Playlist(playlist) => {
                if i == 0 {
                    embed = embed.thumbnail(&playlist.thumbnail_url);
                }
                embed = embed.field(
                    format!("{}. {} [Playlist]", i + 1, playlist.title),
                    format!(
                        "{} | {} tracks | [Link]({})",
                        playlist.channel,
                        playlist.items.len(),
                        playlist.url
                    ),
                    false,
                );
            }
        };
    }

    embed
}

// --- Radio Mode Embeds ---

pub fn create_radio_embed(
    is_enabled: bool,
    seed_track: Option<&TrackMetadata>,
) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template().title("Radio Mode");

    match (is_enabled, seed_track) {
        (false, _) => embed.description("Radio mode is now **OFF**."),
        (true, Some(track)) => {
            let embed = embed
                .description("Radio mode is now **ON**.")
                .field(
                    "Anchored To",
                    format!("[{}]({})", track.title, track.url),
                    false,
                )
                .field(track.platform.uploader_label(), &track.channel, true);
            with_artwork(embed, &track.thumbnail_url, track.platform)
        }
        (true, None) => embed.description(
            "Radio mode is **ON**.\nIt will start automatically queueing tracks once playback begins.",
        ),
    }
}

/// Where radio's picks come from, on each platform.
fn radio_source(platform: Platform) -> &'static str {
    match platform {
        Platform::YouTube => "Picked from YouTube's Mix for what you've been listening to.",
    }
}

pub fn create_radio_playing_embed(track: &TrackMetadata) -> serenity_prelude::CreateEmbed {
    let embed = create_embed_template()
        .title("Radio Auto-Play")
        .description(radio_source(track.platform));
    populate_track_info(embed, track)
}

#[cfg(test)]
mod tests {
    use super::{Platform, radio_source, skipped_note};

    #[test]
    fn skipped_note_counts_tracks() {
        assert!(skipped_note(1).starts_with("1 track can't"));
        assert!(skipped_note(12).starts_with("12 tracks can't"));
    }

    #[test]
    fn radio_names_its_source() {
        assert!(radio_source(Platform::YouTube).contains("YouTube's Mix"));
    }
}

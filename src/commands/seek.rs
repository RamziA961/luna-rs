use crate::{
    checks::{author_in_shared_voice_channel, author_in_voice_channel},
    models::{DiscordError, InternalError, RuntimeError},
    server::Context,
};
use tracing::instrument;

/// Seek a position in the track.
#[poise::command(slash_command, subcommands("absolute"))]
pub async fn seek(_: Context<'_>) -> Result<(), RuntimeError> {
    Ok(())
}

/// Seek an absolute position in the track using a timestamp with the format HH:MM:SS.
#[instrument(skip(ctx))]
#[poise::command(
    slash_command,
    check = "author_in_voice_channel",
    check = "author_in_shared_voice_channel"
)]
pub async fn absolute(
    ctx: Context<'_>,
    #[description = "The desired timestamp (HH:MM:SS) to seek to."] position: String,
) -> Result<(), RuntimeError> {
    ctx.defer().await.map_err(DiscordError::Gateway)?;

    let guild_id = ctx
        .guild_id()
        .ok_or(InternalError::GuildInformationMissing)?;

    let timestamp = parse_timestamp(&position);

    return if let Some(timestamp) = timestamp {
        let mut guard = ctx.data().guild_map.write().await;
        let state = guard.get_mut(&guild_id.to_string()).unwrap();
        let track_handle = state.playback_state.get_track_handle_mut();

        return if let Some(handle) = track_handle {
            _ = handle.seek(timestamp);
            Ok(())
        } else {
            Err(RuntimeError::User("Nothing currently playing".to_string()))
        };
    } else {
        Err(RuntimeError::User(format!(
            "{position} is not a valid timestamp. Please use the HH:MM:SS format"
        )))
    };
}

/// Parses an `HH:MM:SS` timestamp into a duration. Returns `None` for any other shape, for
/// non-numeric parts, and for values that would overflow.
pub fn parse_timestamp(position: &str) -> Option<std::time::Duration> {
    let parts = position
        .split(':')
        .map(|v| v.parse::<u64>().ok())
        .collect::<Option<Vec<u64>>>()?;

    let [hours, minutes, seconds] = parts[..] else {
        return None;
    };

    let total = hours
        .checked_mul(3600)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)?;

    Some(std::time::Duration::from_secs(total))
}

#[cfg(test)]
mod tests {
    use super::parse_timestamp;
    use std::time::Duration;

    #[test]
    fn parses_hours_minutes_seconds() {
        assert_eq!(parse_timestamp("00:00:00"), Some(Duration::ZERO));
        assert_eq!(parse_timestamp("00:01:30"), Some(Duration::from_secs(90)));
        assert_eq!(parse_timestamp("01:02:03"), Some(Duration::from_secs(3723)));
    }

    #[test]
    fn rejects_other_shapes() {
        for input in ["", "90", "01:30", "00:00:00:00", "::", "1:2:"] {
            assert_eq!(parse_timestamp(input), None, "input: {input:?}");
        }
    }

    #[test]
    fn rejects_non_numeric_and_negative_parts() {
        for input in ["aa:bb:cc", "00:-1:00", "00:01:3.5", " 00:01:30"] {
            assert_eq!(parse_timestamp(input), None, "input: {input:?}");
        }
    }

    #[test]
    fn rejects_overflow_instead_of_panicking() {
        assert_eq!(parse_timestamp(&format!("{}:00:00", u64::MAX)), None);
        assert_eq!(parse_timestamp(&format!("00:01:{}", u64::MAX)), None);
    }
}

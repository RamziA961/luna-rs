use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, ChildStderr, Command, Stdio},
    thread,
};

use async_trait::async_trait;
use songbird::input::{
    AudioStream, AudioStreamError, ChildContainer, Compose, Input, core::io::MediaSource,
    core::io::ReadOnlySource,
};
use tokio::time::Instant;
use tracing::{debug, warn};

use crate::{
    luna_metric_counter, luna_metric_counter_increment, luna_metric_histogram_record,
    metrics::instruments::instrumented_reader::InstrumentedReader,
};

/// yt-dlp format selection: Opus audio (format 251) when available, otherwise the best audio.
const YTDLP_FORMAT: &str = "251/bestaudio";

/// Refuses live streams, which never produce a finished stream for the pipe. Links are looked up
/// with oEmbed, which can't tell a live stream apart, so the pipe checks.
const YTDLP_MATCH_FILTER: &str = "!is_live";

/// YouTube clients for yt-dlp to impersonate, in order of preference.
///
/// yt-dlp's defaults include a TV client, which YouTube makes wait out the pre-roll ad before
/// serving media: yt-dlp sleeps for the ad's length, 5 to 6 seconds, before the first byte. The
/// visionOS client gets the same Opus audio with no wait. yt-dlp's current defaults (`default`)
/// stay as the fallback, so they keep tracking YouTube's changes as yt-dlp updates.
const YTDLP_CLIENTS: &str = "youtube:player_client=visionos,default";

#[derive(thiserror::Error, Debug)]
pub enum StreamError {
    #[error("Failed to spawn subprocess {0}: {1}")]
    Spawn(&'static str, std::io::Error),
    #[error("Failed to capture stdout from {0}")]
    Capture(&'static str),
}

/// A yt-dlp → ffmpeg pipe that songbird starts lazily.
///
/// songbird calls [`Compose::create`] when the track starts playing, and again when a backward
/// seek needs the stream from the beginning. Spawn failures therefore surface as track errors
/// (which also end the track) instead of failing the command that queued it. Both processes are
/// held in a [`ChildContainer`], which kills and reaps them when songbird drops the stream.
///
/// yt-dlp is kept as the downloader on purpose: songbird's built-in `YoutubeDl` input fetches
/// YouTube's media URLs over plain HTTP, which YouTube's anti-bot measures block.
#[derive(Debug, Clone)]
pub struct YtDlpPipe {
    url: String,
}

impl YtDlpPipe {
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }

    /// Spawns yt-dlp piped into ffmpeg and returns both processes, ffmpeg last, as songbird's
    /// [`ChildContainer`] expects.
    fn spawn(&self) -> Result<ChildContainer, StreamError> {
        let mut ytdl = Command::new("yt-dlp")
            .args([
                "--quiet",
                "--no-progress",
                "--extractor-args",
                YTDLP_CLIENTS,
                "--match-filter",
                YTDLP_MATCH_FILTER,
                "-f",
                YTDLP_FORMAT,
                "-o",
                "-",  // Stream to stdout
                "--", // Ends option parsing, so the URL can never be read as a flag.
                &self.url,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                luna_metric_counter!(StreamErrorsTotal, "stream_error", "yt-dlp");
                StreamError::Spawn("yt-dlp", e)
            })?;

        log_stderr("yt-dlp", ytdl.stderr.take());

        let Some(ytdl_stdout) = ytdl.stdout.take() else {
            luna_metric_counter!(StreamErrorsTotal, "stream_error", "yt-dlp_stdout");
            reap(ytdl);
            return Err(StreamError::Capture("yt-dlp"));
        };

        // Remux into Matroska without re-encoding. Unlike Ogg, Matroska can hold every audio
        // codec yt-dlp may fall back to (e.g. AAC), so the copy never fails on codec mismatch.
        let ffmpeg = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                "pipe:0",
                "-vn",
                "-c:a",
                "copy",
                "-f",
                "matroska",
                "pipe:1",
            ])
            .stdin(ytdl_stdout)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();

        let mut ffmpeg = match ffmpeg {
            Ok(child) => child,
            Err(e) => {
                luna_metric_counter!(StreamErrorsTotal, "stream_error", "ffmpeg");
                reap(ytdl);
                return Err(StreamError::Spawn("ffmpeg", e));
            }
        };

        log_stderr("ffmpeg", ffmpeg.stderr.take());

        if ffmpeg.stdout.is_none() {
            luna_metric_counter!(StreamErrorsTotal, "stream_error", "ffmpeg_stdout");
            // ChildContainer kills the last process and waits for all of them.
            drop(ChildContainer::new(vec![ytdl, ffmpeg]));
            return Err(StreamError::Capture("ffmpeg"));
        }

        Ok(ChildContainer::new(vec![ytdl, ffmpeg]))
    }
}

#[async_trait]
impl Compose for YtDlpPipe {
    fn create(&mut self) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        let start_time = Instant::now();
        debug!(url = %self.url, "Starting yt-dlp → ffmpeg pipe.");

        let children = self.spawn().map_err(|e| {
            warn!(err = %e, url = %self.url, "Failed to start audio stream.");
            AudioStreamError::Fail(Box::new(e))
        })?;

        luna_metric_counter!(StreamCreationTotal, "stream", "");
        Ok(AudioStream {
            input: Box::new(ReadOnlySource::new(instrument(children, start_time))),
        })
    }

    async fn create_async(
        &mut self,
    ) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        // Spawning processes is synchronous; songbird uses `create` because of
        // `should_create_async` below.
        Err(AudioStreamError::Unsupported)
    }

    fn should_create_async(&self) -> bool {
        false
    }
}

impl From<YtDlpPipe> for Input {
    fn from(pipe: YtDlpPipe) -> Self {
        Input::Lazy(Box::new(pipe))
    }
}

/// Wraps the pipe's output to record time to first byte and bytes streamed.
fn instrument(
    reader: impl Read + Send + Sync + 'static,
    start_time: Instant,
) -> impl Read + Send + Sync {
    let mut first_byte_recorded = false;
    InstrumentedReader::new(reader, move |bytes_read| {
        if !first_byte_recorded {
            luna_metric_histogram_record!(
                StreamStartupDuration,
                start_time.elapsed().as_secs_f64(),
                "stream",
                "ffmpeg"
            );
            first_byte_recorded = true;
        }

        luna_metric_counter_increment!(
            AudioBytesStreamedTotal,
            bytes_read as u64,
            "stream",
            "ffmpeg"
        );
    })
}

/// Forwards a process's stderr to the logs, line by line, until the process exits.
fn log_stderr(process: &'static str, stderr: Option<ChildStderr>) {
    let Some(stderr) = stderr else {
        return;
    };

    let spawned = thread::Builder::new()
        .name(format!("{process}-stderr"))
        .spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                if is_expected_shutdown_error(&line) {
                    debug!(process, "{line}");
                } else {
                    warn!(process, "{line}");
                }
            }
        });

    if let Err(e) = spawned {
        warn!(process, err = %e, "Could not start stderr logger.");
    }
}

/// Whether a stderr line is the expected result of stopping a track rather than a real failure.
///
/// Skipping or stopping a track kills ffmpeg first, so yt-dlp's next write to the pipe fails with
/// "Broken pipe" (EPIPE), and Python reports the same error again as it flushes stdout on exit,
/// under an "Exception ignored" header. Logging these as warnings would flag every skip as an
/// error.
fn is_expected_shutdown_error(line: &str) -> bool {
    line.contains("Broken pipe") || line.starts_with("Exception ignored while flushing sys.stdout")
}

/// Kills and waits for a process that won't be handed to a [`ChildContainer`].
fn reap(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::is_expected_shutdown_error;

    #[test]
    fn broken_pipe_is_expected_on_shutdown() {
        for line in [
            "ERROR: unable to write data: [Errno 32] Broken pipe",
            "Exception ignored while flushing sys.stdout:",
            "BrokenPipeError: [Errno 32] Broken pipe",
        ] {
            assert!(is_expected_shutdown_error(line), "line: {line}");
        }
    }

    #[test]
    fn other_errors_are_not_expected() {
        for line in [
            "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm you're not a bot",
            "WARNING: [youtube] [jsc:bun] bun version 1.4.5 is not supported!",
            "pipe:0: Invalid data found when processing input",
        ] {
            assert!(!is_expected_shutdown_error(line), "line: {line}");
        }
    }
}

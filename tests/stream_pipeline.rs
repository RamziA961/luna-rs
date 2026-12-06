//! Runs the real yt-dlp → ffmpeg pipe against locally generated audio and decodes the output with
//! songbird's codec registry, the same way playback does.
//!
//! These tests need `yt-dlp` and `ffmpeg` on PATH, so they are ignored by default:
//!
//! ```sh
//! cargo test --test stream_pipeline -- --ignored
//! ```

use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use luna_rs::stream::YtDlpPipe;
use songbird::input::{
    Input, LiveInput,
    codecs::{get_codec_registry, get_probe},
};
use symphonia::core::errors::Error as SymphoniaError;

const TONE_SECONDS: f64 = 5.0;

/// Generates a sine tone with ffmpeg in the given codec and container.
fn generate_tone(dir: &Path, file_name: &str, codec: &str, format: &str) -> PathBuf {
    let path = dir.join(file_name);
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("sine=frequency=440:duration={TONE_SECONDS}"))
        .args(["-c:a", codec, "-f", format])
        .arg(&path)
        .status()
        .expect("ffmpeg must be installed to run these tests");
    assert!(status.success(), "ffmpeg failed to generate {file_name}");
    path
}

fn fixture_dir(test_name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("luna-rs-{test_name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create fixture dir");
    dir
}

/// Serves files from `dir` over HTTP on a random local port. yt-dlp treats a direct media URL as
/// a single format, so this stands in for YouTube's media servers.
fn serve(dir: PathBuf) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let addr = listener.local_addr().expect("server address");

    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dir = dir.clone();
            thread::spawn(move || handle_request(stream, &dir));
        }
    });

    addr
}

fn handle_request(mut stream: TcpStream, dir: &Path) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    // Drain headers.
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
        line.clear();
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or("/").trim_start_matches('/');

    let Ok(body) = std::fs::read(dir.join(path)) else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        return;
    };

    let content_type = match Path::new(path).extension().and_then(|e| e.to_str()) {
        Some("weba") => "audio/webm",
        Some("m4a") => "audio/mp4",
        _ => "application/octet-stream",
    };

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if method != "HEAD" {
        let _ = stream.write_all(&body);
    }
}

/// Starts the pipe for `url` and decodes it fully, returning the decoded duration in seconds.
async fn decode_duration(url: String) -> Result<f64, String> {
    let input: Input = YtDlpPipe::new(url).into();
    let input = input
        .make_playable_async(get_codec_registry(), get_probe())
        .await
        .map_err(|e| format!("make_playable failed: {e}"))?;

    let Input::Live(LiveInput::Parsed(mut parsed), _) = input else {
        return Err("input was not parsed".to_string());
    };

    let mut frames = 0u64;
    let mut sample_rate = None;
    loop {
        let packet = match parsed.format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(e) => return Err(format!("demux failed: {e}")),
        };
        if packet.track_id() != parsed.track_id {
            continue;
        }
        let decoded = parsed
            .decoder
            .decode(&packet)
            .map_err(|e| format!("decode failed: {e}"))?;
        sample_rate.get_or_insert(decoded.spec().rate);
        frames += decoded.frames() as u64;
    }

    let rate = sample_rate.ok_or("no audio decoded")?;
    Ok(frames as f64 / f64::from(rate))
}

/// Lists this process's child processes, including zombies that haven't been reaped.
#[cfg(target_os = "linux")]
fn child_processes() -> Vec<String> {
    let mut children = Vec::new();
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        if let Ok(list) = std::fs::read_to_string(task.path().join("children")) {
            children.extend(list.split_whitespace().map(String::from));
        }
    }
    children
}

/// Waits for songbird's ChildContainer cleanup, which runs on a blocking task after drop.
#[cfg(target_os = "linux")]
async fn assert_no_child_processes() {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let children = child_processes();
        if children.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "child processes left behind: {children:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn assert_full_tone(duration: f64) {
    assert!(
        (duration - TONE_SECONDS).abs() < 0.5,
        "decoded {duration:.2}s, expected about {TONE_SECONDS}s"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs yt-dlp and ffmpeg"]
async fn opus_in_webm_plays_through_the_pipe() {
    let dir = fixture_dir("opus");
    generate_tone(&dir, "tone.weba", "libopus", "webm");
    let addr = serve(dir);

    let duration = decode_duration(format!("http://{addr}/tone.weba"))
        .await
        .expect("Opus stream should decode");
    assert_full_tone(duration);

    #[cfg(target_os = "linux")]
    assert_no_child_processes().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs yt-dlp and ffmpeg"]
async fn aac_fallback_plays_through_the_pipe() {
    // When YouTube has no Opus format, yt-dlp falls back to AAC. Ogg can't hold AAC, which is why
    // the pipe remuxes to Matroska.
    let dir = fixture_dir("aac");
    generate_tone(&dir, "tone.m4a", "aac", "ipod");
    let addr = serve(dir);

    let duration = decode_duration(format!("http://{addr}/tone.m4a"))
        .await
        .expect("AAC stream should decode");
    assert_full_tone(duration);

    #[cfg(target_os = "linux")]
    assert_no_child_processes().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs yt-dlp and ffmpeg"]
async fn missing_media_fails_without_leaving_processes() {
    let dir = fixture_dir("missing");
    let addr = serve(dir);

    let result = decode_duration(format!("http://{addr}/missing.weba")).await;
    assert!(result.is_err(), "a 404 should not decode");

    #[cfg(target_os = "linux")]
    assert_no_child_processes().await;
}

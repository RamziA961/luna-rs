pub mod instruments;

#[derive(Debug, Clone, Copy, strum::AsRefStr, strum::Display)]
#[strum(prefix = "luna_", serialize_all = "snake_case")]
pub enum Metric {
    CommandsInvokedTotal,
    CommandsCompletedTotal,
    CommandErrorsTotal,
    EventHandlerErrorsTotal,
    SystemErrorsTotal,

    // Stream related metrics (ffmpeg, yt-dlp)
    StreamCreationTotal,
    #[strum(serialize = "stream_startup_duration_seconds")]
    StreamStartupDuration,
    AudioBytesStreamedTotal,
    StreamErrorsTotal,

    // Playback latency, recorded when a track becomes playable
    /// From a `/play` command to audio, for the track it started.
    #[strum(serialize = "play_to_audio_duration_seconds")]
    PlayToAudioDuration,
    /// From the bot starting any track (command, queue or radio) to audio.
    #[strum(serialize = "track_start_duration_seconds")]
    TrackStartDuration,
}

/// Histogram buckets, in seconds, for every `*_duration_seconds` metric. They span a fast
/// stream start (under a second) to a stalled one, with most detail around the 2 to 12 seconds
/// tracks usually take.
pub const DURATION_BUCKETS: &[f64] = &[
    0.25, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 30.0, 60.0,
];

/// The Prometheus exporter, with [`DURATION_BUCKETS`] for every `*_duration_seconds` metric.
/// Buckets make durations real Prometheus histograms, which Grafana can aggregate over any time
/// range; without them they would be summaries over a rolling minute.
#[cfg(feature = "o11y")]
pub fn prometheus_builder() -> metrics_exporter_prometheus::PrometheusBuilder {
    use metrics_exporter_prometheus::{Matcher, PrometheusBuilder};

    PrometheusBuilder::new()
        .set_buckets_for_metric(
            Matcher::Suffix("_duration_seconds".to_string()),
            DURATION_BUCKETS,
        )
        .expect("DURATION_BUCKETS is not empty")
}

#[cfg(all(test, feature = "o11y"))]
mod tests {
    use super::prometheus_builder;
    use crate::luna_metric_histogram_record;

    #[test]
    fn durations_are_exported_as_histograms() {
        let recorder = prometheus_builder().build_recorder();
        let handle = recorder.handle();

        metrics::with_local_recorder(&recorder, || {
            luna_metric_histogram_record!(PlayToAudioDuration, 3.9, "playback", "url");
            luna_metric_histogram_record!(TrackStartDuration, 2.7, "playback", "queue");
            luna_metric_histogram_record!(StreamStartupDuration, 1.1, "stream", "ffmpeg");
        });

        let output = handle.render();
        for expected in [
            r#"luna_play_to_audio_duration_seconds_bucket{category="playback",target="url",le="4"} 1"#,
            r#"luna_play_to_audio_duration_seconds_bucket{category="playback",target="url",le="3"} 0"#,
            r#"luna_track_start_duration_seconds_bucket{category="playback",target="queue",le="3"} 1"#,
            r#"luna_stream_startup_duration_seconds_bucket{category="stream",target="ffmpeg",le="1.5"} 1"#,
        ] {
            assert!(
                output.contains(expected),
                "missing {expected} in:\n{output}"
            );
        }
        assert!(!output.contains("quantile="), "no summaries:\n{output}");
    }
}

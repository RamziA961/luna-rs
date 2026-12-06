//! Radio mode's source of related tracks: YouTube's own Mix playlist (`RD<video id>`) for a seed
//! video, read with yt-dlp. See [`super::ytdlp`].

use tracing::{instrument, trace};

use super::{
    video_metadata::VideoMetadata,
    ytdlp::{self, FlatEntry, LookupError},
};

/// How many related tracks to read from a Mix, after the seed itself.
const MIX_SIZE: usize = 25;

/// Reads up to [`MIX_SIZE`] tracks from the YouTube Mix for `seed_id`, in Mix order, without the
/// seed itself.
#[instrument]
pub async fn fetch_mix(seed_id: &str) -> Result<Vec<VideoMetadata>, LookupError> {
    let url = format!("https://www.youtube.com/watch?v={seed_id}&list=RD{seed_id}");
    // The first entry of a Mix is the seed, so read one extra.
    let entries = ytdlp::flat_listing(&url, MIX_SIZE + 1).await?;
    let tracks = mix_tracks(entries, seed_id);
    trace!(count = tracks.len(), "Read YouTube Mix.");
    Ok(tracks)
}

/// The playable tracks of a Mix, in order, without the seed.
fn mix_tracks(entries: Vec<FlatEntry>, seed_id: &str) -> Vec<VideoMetadata> {
    entries
        .into_iter()
        .filter(|entry| entry.id.as_deref() != Some(seed_id))
        .filter_map(FlatEntry::into_track)
        .collect()
}

#[cfg(test)]
fn parse_mix(json: &[u8], seed_id: &str) -> Result<Vec<VideoMetadata>, serde_json::Error> {
    ytdlp::parse_listing(json).map(|listing| mix_tracks(listing.entries, seed_id))
}

#[cfg(test)]
mod tests {
    use super::parse_mix;

    const SEED: &str = "aaaaaaaaaaa";

    fn entry(id: &str, title: &str) -> String {
        format!(
            r#"{{"id": "{id}", "title": "{title}", "channel": "Channel {id}", "live_status": null,
                "thumbnails": [
                    {{"url": "https://i.ytimg.com/vi/{id}/small.jpg", "width": 168}},
                    {{"url": "https://i.ytimg.com/vi/{id}/large.jpg", "width": 336}}
                ]}}"#
        )
    }

    fn playlist(entries: &[String]) -> Vec<u8> {
        format!(
            r#"{{"_type": "playlist", "id": "RD{SEED}", "entries": [{}]}}"#,
            entries.join(",")
        )
        .into_bytes()
    }

    #[test]
    fn parses_tracks_in_order_without_the_seed() {
        let json = playlist(&[
            entry(SEED, "Seed"),
            entry("bbbbbbbbbbb", "Second"),
            entry("ccccccccccc", "Third &amp; last"),
        ]);

        let tracks = parse_mix(&json, SEED).expect("valid JSON");
        let ids: Vec<_> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["bbbbbbbbbbb", "ccccccccccc"]);

        let second = &tracks[0];
        assert_eq!(second.title, "Second");
        assert_eq!(second.channel, "Channel bbbbbbbbbbb");
        assert_eq!(second.url, "https://youtube.com/watch?v=bbbbbbbbbbb");
        assert_eq!(
            second.thumbnail_url, "https://i.ytimg.com/vi/bbbbbbbbbbb/large.jpg",
            "the widest thumbnail is used"
        );
        assert_eq!(tracks[1].title, "Third & last", "HTML entities are decoded");
    }

    #[test]
    fn skips_live_streams_and_incomplete_entries() {
        let live = entry("lllllllllll", "Live")
            .replace(r#""live_status": null"#, r#""live_status": "is_live""#);
        let upcoming = entry("uuuuuuuuuuu", "Upcoming")
            .replace(r#""live_status": null"#, r#""live_status": "is_upcoming""#);
        let private = r#"{"id": "ppppppppppp", "title": "[Private video]", "channel": null}"#;

        let json = playlist(&[
            live,
            upcoming,
            private.to_string(),
            "null".to_string(),
            entry("kkkkkkkkkkk", "Kept"),
        ]);

        let tracks = parse_mix(&json, SEED).expect("valid JSON");
        let ids: Vec<_> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["kkkkkkkkkkk"]);
    }

    #[test]
    fn falls_back_to_uploader_and_a_default_thumbnail() {
        let json = playlist(&[
            r#"{"id": "bbbbbbbbbbb", "title": "No channel", "uploader": "Uploader"}"#.to_string(),
        ]);

        let tracks = parse_mix(&json, SEED).expect("valid JSON");
        assert_eq!(tracks[0].channel, "Uploader");
        assert_eq!(
            tracks[0].thumbnail_url,
            "https://i.ytimg.com/vi/bbbbbbbbbbb/hqdefault.jpg"
        );
    }

    #[test]
    fn invalid_output_is_an_error() {
        assert!(parse_mix(b"WARNING: not json", SEED).is_err());
    }
}

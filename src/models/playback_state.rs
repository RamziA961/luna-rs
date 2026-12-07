use songbird::tracks::TrackHandle;
use std::{collections::VecDeque, fmt::Display};

use super::{Platform, QueueElement, TrackMetadata};

#[derive(Debug, Clone, Default)]
pub struct PlaybackState {
    /// Increases every time playback moves to another track or is reset. Each track's end-event
    /// handler remembers the generation it was started with, so events and radio fetches that
    /// belong to an earlier track can be recognised and ignored.
    generation: u64,
    playing: bool,
    current_track: Option<TrackMetadata>,
    track_handle: Option<TrackHandle>,
    queue: VecDeque<QueueElement>,
    radio_mode: RadioMode,
}

#[derive(Debug, Clone, Default)]
pub enum RadioMode {
    On(RadioState),
    #[default]
    Off,
}

/// How many recently played tracks radio remembers, so new related tracks don't repeat them.
const RECENT_LIMIT: usize = 100;

#[derive(Debug, Clone, Default)]
pub struct RadioState {
    /// The track the next related tracks are found for: the last track played.
    seed: Option<TrackMetadata>,
    /// Related tracks that haven't played yet.
    pool: VecDeque<TrackMetadata>,
    /// Platforms and IDs of recently played tracks, newest last.
    recent: VecDeque<(Platform, String)>,
}

impl RadioState {
    fn played(&mut self, track: &TrackMetadata) {
        self.seed = Some(track.clone());
        self.recent
            .retain(|(platform, id)| (*platform, id.as_str()) != track.key());
        self.recent.push_back((track.platform, track.id.clone()));
        if self.recent.len() > RECENT_LIMIT {
            self.recent.pop_front();
        }
    }
}

/// Where a track to play came from, which decides how it is announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackSource {
    Queue,
    Radio,
}

/// What the end-event handler should do after the current track ends.
#[derive(Debug, Clone, PartialEq)]
pub enum NextStep {
    /// The event belongs to a track that is no longer current (stopped, reset or replaced).
    Stale,
    /// Play this track, from the queue or from the radio pool.
    Play {
        track: TrackMetadata,
        generation: u64,
        source: TrackSource,
    },
    /// The queue and the radio pool are empty and radio is on: fetch tracks related to `seed`,
    /// then call [`PlaybackState::radio_mix_fetched`] with `generation`.
    FetchRadio {
        seed: TrackMetadata,
        generation: u64,
    },
    /// Nothing left to play.
    Stop,
}

impl Display for PlaybackState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "PlaybackState {{ playing: {}, current_track: {:#?}, track_handle: {:#?}, queue: {} }}",
            self.playing,
            self.current_track,
            self.track_handle,
            self.queue.len()
        )
    }
}

impl PlaybackState {
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn set_playing(&mut self, play_state: bool) {
        self.playing = play_state;
    }

    pub fn get_current_track(&self) -> &Option<TrackMetadata> {
        &self.current_track
    }

    pub fn set_current_track(&mut self, current_track: Option<TrackMetadata>) {
        self.current_track = current_track;

        if let RadioMode::On(radio) = &mut self.radio_mode
            && let Some(t) = &self.current_track
        {
            radio.played(t);
        }
    }

    pub fn set_track_handle(&mut self, track_handle: Option<TrackHandle>) {
        self.track_handle = track_handle.clone();
    }

    pub fn get_track_handle(&self) -> &Option<TrackHandle> {
        &self.track_handle
    }

    pub fn get_track_handle_mut(&mut self) -> &mut Option<TrackHandle> {
        &mut self.track_handle
    }

    pub fn enqueue(&mut self, element: QueueElement) {
        self.queue.push_back(element)
    }

    pub fn next(&self) -> Option<&QueueElement> {
        self.queue.front()
    }

    pub fn dequeue(&mut self) -> Option<TrackMetadata> {
        match self.queue.pop_front() {
            Some(QueueElement::Track(t)) => Some(t),
            Some(QueueElement::Playlist(mut p)) => {
                let next = p.items.pop_front();
                if !p.items.is_empty() {
                    self.queue.push_front(QueueElement::Playlist(p));
                }
                next
            }
            None => None,
        }
    }

    pub fn number_of_tracks_queued(&self) -> usize {
        self.queue.iter().fold(0, |accum, curr| match curr {
            QueueElement::Track(_) => accum + 1,
            QueueElement::Playlist(p) => accum + p.items.len(),
        })
    }

    pub fn number_of_items_queued(&self) -> usize {
        self.queue.len()
    }

    pub fn next_items_queued(&self, n: usize) -> Vec<QueueElement> {
        self.queue.iter().take(n).cloned().collect()
    }

    pub fn play_next(&mut self) {
        let next = self.dequeue();
        // A queued track takes over from radio: the next Mix should follow it, not the old pool.
        if next.is_some()
            && let RadioMode::On(radio) = &mut self.radio_mode
        {
            radio.pool.clear();
        }
        self.generation += 1;
        self.set_playing(next.is_some());
        self.set_current_track(next);
        self.set_track_handle(None)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_current_generation(&self, generation: u64) -> bool {
        self.generation == generation
    }

    /// The track that will play after the current one, without consuming it: the next queued
    /// track, or else the next track in the radio pool.
    pub fn peek_next_track(&self) -> Option<&TrackMetadata> {
        match self.queue.front() {
            Some(QueueElement::Track(t)) => Some(t),
            Some(QueueElement::Playlist(p)) => p.items.front(),
            None => match &self.radio_mode {
                RadioMode::On(radio) => radio.pool.front(),
                RadioMode::Off => None,
            },
        }
    }

    /// Starts the next queued track if nothing is playing. Returns the track and its generation,
    /// or `None` if something is already playing (or about to) or the queue is empty.
    pub fn start_if_idle(&mut self) -> Option<(TrackMetadata, u64)> {
        if self.playing {
            return None;
        }
        self.play_next();
        self.current_track.clone().map(|t| (t, self.generation))
    }

    /// Decides what follows the end of the track started with `generation`. This is the only
    /// place that moves playback on after a track ends.
    pub fn on_track_end(&mut self, generation: u64) -> NextStep {
        if !self.is_current_generation(generation) {
            return NextStep::Stale;
        }

        self.play_next();
        let generation = self.generation;

        if let Some(track) = self.current_track.clone() {
            return NextStep::Play {
                track,
                generation,
                source: TrackSource::Queue,
            };
        }

        let RadioMode::On(radio) = &mut self.radio_mode else {
            return NextStep::Stop;
        };

        if let Some(track) = radio.pool.pop_front() {
            self.set_current_track(Some(track.clone()));
            self.playing = true;
            return NextStep::Play {
                track,
                generation,
                source: TrackSource::Radio,
            };
        }

        match radio.seed.clone() {
            Some(seed) => {
                // Stay marked as playing while related tracks are fetched, so a /play in the meantime
                // queues behind the radio track instead of starting a second track.
                self.playing = true;
                NextStep::FetchRadio { seed, generation }
            }
            None => NextStep::Stop,
        }
    }

    /// Records the result of a related-tracks fetch started by [`NextStep::FetchRadio`]: recently played
    /// tracks are dropped, the rest become the radio pool, and the first of them is returned to
    /// play. Returns `None` if the fetch failed, left nothing new, or playback moved on meanwhile.
    pub fn radio_mix_fetched(
        &mut self,
        generation: u64,
        mix: Option<Vec<TrackMetadata>>,
    ) -> Option<TrackMetadata> {
        if !self.is_current_generation(generation) {
            return None;
        }

        let next = match (&mut self.radio_mode, mix) {
            (RadioMode::On(radio), Some(mix)) => {
                radio.pool = mix
                    .into_iter()
                    .filter(|t| {
                        !radio
                            .recent
                            .iter()
                            .any(|(platform, id)| (*platform, id.as_str()) == t.key())
                    })
                    .collect();
                radio.pool.pop_front()
            }
            _ => None,
        };

        match &next {
            Some(track) => {
                self.set_current_track(Some(track.clone()));
                self.playing = true;
            }
            None => self.playing = false,
        }
        next
    }

    pub fn toggle_radio_mode(&mut self) {
        match &self.radio_mode {
            RadioMode::On(_) => {
                self.radio_mode = RadioMode::Off;
            }
            RadioMode::Off => {
                let mut radio = RadioState::default();
                if let Some(track) = &self.current_track {
                    radio.played(track);
                }
                self.radio_mode = RadioMode::On(radio);
            }
        }
    }

    /// The track radio will find related tracks for next.
    pub fn get_radio_seed(&self) -> Option<&TrackMetadata> {
        if let RadioMode::On(radio) = &self.radio_mode {
            radio.seed.as_ref()
        } else {
            None
        }
    }

    pub fn is_radio_mode_enabled(&self) -> bool {
        matches!(self.radio_mode, RadioMode::On(_))
    }

    pub fn reset(&mut self) {
        self.generation += 1;
        self.set_current_track(None);
        self.set_track_handle(None);
        self.set_playing(false);
        self.radio_mode = RadioMode::Off;
        self.queue.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::{NextStep, PlaybackState, TrackSource};
    use crate::models::{Platform, PlaylistMetadata, QueueElement, TrackMetadata};

    fn track(id: &str) -> TrackMetadata {
        TrackMetadata {
            id: id.to_string(),
            platform: Platform::YouTube,
            title: format!("Title {id}"),
            channel: "Channel".to_string(),
            url: format!("https://youtube.com/watch?v={id}"),
            thumbnail_url: "https://i.ytimg.com/thumb.jpg".to_string(),
        }
    }

    fn playlist(id: &str, track_ids: &[&str]) -> PlaylistMetadata {
        PlaylistMetadata {
            id: id.to_string(),
            platform: Platform::YouTube,
            title: format!("Playlist {id}"),
            channel: "Channel".to_string(),
            url: format!("https://youtube.com/playlist?list={id}"),
            thumbnail_url: "https://i.ytimg.com/thumb.jpg".to_string(),
            items: track_ids.iter().map(|t| track(t)).collect::<VecDeque<_>>(),
            skipped: 0,
        }
    }

    fn current_id(state: &PlaybackState) -> Option<&str> {
        state.get_current_track().as_ref().map(|t| t.id.as_str())
    }

    #[test]
    fn new_state_is_idle() {
        let state = PlaybackState::default();
        assert!(!state.is_playing());
        assert!(state.get_current_track().is_none());
        assert!(state.get_track_handle().is_none());
        assert_eq!(state.number_of_items_queued(), 0);
        assert_eq!(state.number_of_tracks_queued(), 0);
        assert!(!state.is_radio_mode_enabled());
        assert!(state.get_radio_seed().is_none());
    }

    #[test]
    fn tracks_dequeue_in_order() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Track(track("b")));

        assert_eq!(state.dequeue().map(|t| t.id), Some("a".to_string()));
        assert_eq!(state.dequeue().map(|t| t.id), Some("b".to_string()));
        assert!(state.dequeue().is_none());
    }

    #[test]
    fn playlist_yields_its_tracks_then_leaves_the_queue() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Playlist(playlist("p", &["a", "b"])));
        state.enqueue(QueueElement::Track(track("c")));

        assert_eq!(state.number_of_items_queued(), 2);
        assert_eq!(state.number_of_tracks_queued(), 3);

        assert_eq!(state.dequeue().map(|t| t.id), Some("a".to_string()));
        // The playlist stays at the front while it still has tracks.
        assert_eq!(state.number_of_items_queued(), 2);
        assert_eq!(state.number_of_tracks_queued(), 2);

        assert_eq!(state.dequeue().map(|t| t.id), Some("b".to_string()));
        // An exhausted playlist is removed rather than left empty in the queue.
        assert_eq!(state.number_of_items_queued(), 1);
        assert!(matches!(state.next(), Some(QueueElement::Track(t)) if t.id == "c"));

        assert_eq!(state.dequeue().map(|t| t.id), Some("c".to_string()));
        assert_eq!(state.number_of_items_queued(), 0);
    }

    #[test]
    fn empty_playlist_yields_nothing() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Playlist(playlist("p", &[])));

        assert!(state.dequeue().is_none());
        assert_eq!(state.number_of_items_queued(), 0);
    }

    #[test]
    fn next_items_queued_returns_at_most_n_items() {
        let mut state = PlaybackState::default();
        for id in ["a", "b", "c"] {
            state.enqueue(QueueElement::Track(track(id)));
        }

        assert_eq!(state.next_items_queued(2).len(), 2);
        assert_eq!(state.next_items_queued(10).len(), 3);
        // Peeking does not consume the queue.
        assert_eq!(state.number_of_items_queued(), 3);
    }

    #[test]
    fn play_next_moves_the_queue_head_to_current_track() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Track(track("b")));

        state.play_next();
        assert!(state.is_playing());
        assert_eq!(current_id(&state), Some("a"));
        assert_eq!(state.number_of_tracks_queued(), 1);
        assert!(state.get_track_handle().is_none());

        state.play_next();
        assert_eq!(current_id(&state), Some("b"));

        state.play_next();
        assert!(!state.is_playing());
        assert_eq!(current_id(&state), None);
    }

    #[test]
    fn radio_seed_follows_the_current_track() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Track(track("b")));
        state.play_next();

        state.toggle_radio_mode();
        assert!(state.is_radio_mode_enabled());
        assert_eq!(state.get_radio_seed().map(|t| t.id.as_str()), Some("a"));

        state.play_next();
        assert_eq!(state.get_radio_seed().map(|t| t.id.as_str()), Some("b"));

        // Running out of tracks keeps the last seed, so radio can pick a related one.
        state.play_next();
        assert_eq!(state.get_radio_seed().map(|t| t.id.as_str()), Some("b"));
    }

    #[test]
    fn radio_enabled_while_idle_has_no_seed_until_a_track_plays() {
        let mut state = PlaybackState::default();
        state.toggle_radio_mode();
        assert!(state.is_radio_mode_enabled());
        assert!(state.get_radio_seed().is_none());

        state.enqueue(QueueElement::Track(track("a")));
        state.play_next();
        assert_eq!(state.get_radio_seed().map(|t| t.id.as_str()), Some("a"));
    }

    #[test]
    fn toggling_radio_off_clears_the_seed() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.play_next();

        state.toggle_radio_mode();
        state.toggle_radio_mode();
        assert!(!state.is_radio_mode_enabled());
        assert!(state.get_radio_seed().is_none());
    }

    #[test]
    fn reset_clears_queue_current_track_and_radio() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Playlist(playlist("p", &["b", "c"])));
        state.play_next();
        state.toggle_radio_mode();

        state.reset();

        assert!(!state.is_playing());
        assert!(state.get_current_track().is_none());
        assert_eq!(state.number_of_items_queued(), 0);
        assert!(!state.is_radio_mode_enabled());
        assert!(state.get_radio_seed().is_none());
    }

    /// Starts playback from the queue, returning the generation of the first track.
    fn started(state: &mut PlaybackState) -> u64 {
        state
            .start_if_idle()
            .expect("a queued track should start")
            .1
    }

    #[test]
    fn start_if_idle_starts_only_once() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Track(track("b")));

        let (first, _) = state.start_if_idle().expect("idle state should start");
        assert_eq!(first.id, "a");
        assert!(state.is_playing());

        assert!(state.start_if_idle().is_none(), "already playing");
        assert_eq!(current_id(&state), Some("a"));
        assert_eq!(state.number_of_tracks_queued(), 1);
    }

    #[test]
    fn start_if_idle_with_empty_queue_does_nothing() {
        let mut state = PlaybackState::default();
        assert!(state.start_if_idle().is_none());
        assert!(!state.is_playing());
    }

    #[test]
    fn track_end_plays_the_next_queued_track() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Track(track("b")));
        let generation = started(&mut state);

        let NextStep::Play {
            track: next,
            generation: next_gen,
            source,
        } = state.on_track_end(generation)
        else {
            panic!("expected the next queued track");
        };
        assert_eq!(next.id, "b");
        assert_eq!(source, TrackSource::Queue);
        assert!(next_gen > generation);
        assert_eq!(current_id(&state), Some("b"));
    }

    #[test]
    fn track_end_with_empty_queue_stops() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        let generation = started(&mut state);

        assert_eq!(state.on_track_end(generation), NextStep::Stop);
        assert!(!state.is_playing());
        assert!(state.get_current_track().is_none());
    }

    #[test]
    fn a_second_end_event_for_the_same_track_is_stale() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        state.enqueue(QueueElement::Track(track("b")));
        state.enqueue(QueueElement::Track(track("c")));
        let generation = started(&mut state);

        assert!(matches!(
            state.on_track_end(generation),
            NextStep::Play { .. }
        ));
        assert_eq!(state.on_track_end(generation), NextStep::Stale);
        assert_eq!(
            current_id(&state),
            Some("b"),
            "the queue moved on only once"
        );
    }

    #[test]
    fn end_event_after_reset_is_stale() {
        let mut state = PlaybackState::default();
        state.enqueue(QueueElement::Track(track("a")));
        let generation = started(&mut state);

        state.reset();
        state.enqueue(QueueElement::Track(track("b")));

        assert_eq!(state.on_track_end(generation), NextStep::Stale);
        assert!(!state.is_playing());
        assert_eq!(
            state.number_of_tracks_queued(),
            1,
            "the new queue is untouched"
        );
    }

    /// Plays `a` with radio on and ends it, returning the generation of the Mix fetch.
    fn radio_fetch_after_a(state: &mut PlaybackState) -> u64 {
        state.enqueue(QueueElement::Track(track("a")));
        let generation = started(state);
        state.toggle_radio_mode();

        let NextStep::FetchRadio { seed, generation } = state.on_track_end(generation) else {
            panic!("expected a radio fetch");
        };
        assert_eq!(seed.id, "a", "related tracks are found for the last track");
        generation
    }

    fn mix(ids: &[&str]) -> Option<Vec<TrackMetadata>> {
        Some(ids.iter().map(|id| track(id)).collect())
    }

    #[test]
    fn empty_queue_with_radio_fetches_a_mix() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);
        assert!(
            state.is_playing(),
            "stays busy so /play queues behind the radio track"
        );
        assert!(state.start_if_idle().is_none());

        let first = state.radio_mix_fetched(generation, mix(&["r1", "r2", "r3"]));
        assert_eq!(first.map(|t| t.id), Some("r1".to_string()));
        assert_eq!(current_id(&state), Some("r1"));
        assert_eq!(state.get_radio_seed().map(|t| t.id.as_str()), Some("r1"));
    }

    #[test]
    fn later_radio_tracks_come_from_the_pool_without_a_fetch() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);
        state.radio_mix_fetched(generation, mix(&["r1", "r2"]));

        let NextStep::Play {
            track,
            generation,
            source,
        } = state.on_track_end(generation)
        else {
            panic!("expected the next pool track");
        };
        assert_eq!(track.id, "r2");
        assert_eq!(source, TrackSource::Radio);

        // Pool used up: the next Mix is built from the last radio track.
        let NextStep::FetchRadio { seed, .. } = state.on_track_end(generation) else {
            panic!("expected a new Mix once the pool is empty");
        };
        assert_eq!(seed.id, "r2");
    }

    #[test]
    fn a_new_mix_skips_recently_played_tracks() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);
        state.radio_mix_fetched(generation, mix(&["r1"]));

        let NextStep::FetchRadio { generation, .. } = state.on_track_end(generation) else {
            panic!("expected a radio fetch");
        };
        // A Mix of r1 typically contains a, which played before it.
        let next = state.radio_mix_fetched(generation, mix(&["a", "r1", "r4"]));
        assert_eq!(next.map(|t| t.id), Some("r4".to_string()));
    }

    #[test]
    fn a_mix_with_nothing_new_goes_idle() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);

        assert!(state.radio_mix_fetched(generation, mix(&["a"])).is_none());
        assert!(!state.is_playing());
    }

    #[test]
    fn failed_radio_fetch_goes_idle() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);

        assert!(state.radio_mix_fetched(generation, None).is_none());
        assert!(!state.is_playing());
    }

    #[test]
    fn radio_result_after_stop_is_discarded() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);
        state.reset();

        assert!(state.radio_mix_fetched(generation, mix(&["r1"])).is_none());
        assert!(state.get_current_track().is_none());
        assert!(!state.is_playing());
    }

    #[test]
    fn a_queued_track_replaces_the_radio_pool() {
        let mut state = PlaybackState::default();
        let generation = radio_fetch_after_a(&mut state);
        state.radio_mix_fetched(generation, mix(&["r1", "r2"]));
        assert_eq!(state.peek_next_track().map(|t| t.id.as_str()), Some("r2"));

        state.enqueue(QueueElement::Track(track("q")));
        assert_eq!(
            state.peek_next_track().map(|t| t.id.as_str()),
            Some("q"),
            "the queue comes before the pool"
        );

        let NextStep::Play { generation, .. } = state.on_track_end(generation) else {
            panic!("expected the queued track");
        };
        assert_eq!(current_id(&state), Some("q"));

        // Radio now follows the queued track instead of finishing the old Mix.
        let NextStep::FetchRadio { seed, .. } = state.on_track_end(generation) else {
            panic!("expected a new Mix seeded by the queued track");
        };
        assert_eq!(seed.id, "q");
    }

    #[test]
    fn peek_next_track_looks_into_playlists_without_consuming() {
        let mut state = PlaybackState::default();
        assert!(state.peek_next_track().is_none());

        state.enqueue(QueueElement::Playlist(playlist("p", &["x", "y"])));
        assert_eq!(state.peek_next_track().map(|t| t.id.as_str()), Some("x"));
        assert_eq!(state.number_of_tracks_queued(), 2);
    }
}

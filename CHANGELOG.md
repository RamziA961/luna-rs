# Changelog

All notable changes to luna-rs. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Removed

- **The YouTube API and its key.** Video links are looked up with YouTube's
  oEmbed endpoint, which needs no key, and playlists with yt-dlp, which
  searches and radio already used. `YOUTUBE_API_KEY` is no longer read; secrets
  files that still have it keep working.

### Changed

- Loading a playlist takes one yt-dlp request instead of up to five API calls,
  and there's no daily quota left to run out of.
- A bad link, or a private, deleted or missing video or playlist, now gets a
  message saying so, instead of "An unexpected internal error occurred".
- Live streams are refused by the stream itself, since oEmbed can't tell them
  apart: the track ends at once rather than never starting.
- A track that can't be played is reported in the channel where "Now Playing"
  appeared, naming the track and the likely cause. It used to go to the voice
  channel's chat, where it was easy to miss.
- Links pasted without `https://` (`youtu.be/…`) are accepted.
- A playlist with unplayable videos (private or deleted) says how many were
  skipped, and one with none playable says so.
- Track embeds name the platform in their footer, and the latency metrics have
  a `platform` label, ready for platforms beyond YouTube.

## [0.3.0] - 2026-12-06

A review and refactor of the whole bot: music starts about 5 seconds sooner,
radio and search no longer use YouTube API quota, and a long list of bugs is
fixed. Every change was tested live before it merged.

### Highlights

- **Music starts about 5 seconds sooner.** yt-dlp was waiting out YouTube's
  pre-roll ad before downloading every track. From `/play` to audio now takes
  about 4 s for a link and 7 s for a search, down from about 12 s. (#14)
- **Radio and search use no API quota.** Radio picks tracks from YouTube's own
  Mix for the last song, and `/play search` searches with yt-dlp. Each radio
  track used to cost about 102 of the 10,000 daily quota units and each search
  100, which capped either at roughly 100 a day. (#9, #10)
- **Playlists queue up to 200 tracks**, up from 50. (#10)
- **New profile pictures** in Tokyo Night colours, readable in Discord's light
  and dark themes. (#16)

### Fixed

- The bot left voice within 30 seconds if the listener was already in the
  channel when it joined, as after every restart. (#3)
- `/play` could fail with "The application did not respond" while joining a
  voice channel. (#8)
- Two `/play`s at once could both try to join voice. (#8)
- Every finished or skipped track left yt-dlp and ffmpeg processes behind until
  the bot restarted, and leaving voice mid-track leaked the track and its
  processes. (#5, #8)
- A track that failed to start stalled the queue instead of moving on. (#5)
- Tracks only available as AAC (no Opus) failed to play. (#5)
- A late or duplicate end-of-track event could restart playback after `/stop`
  or skip a second track. (#6)
- `/skip` never showed its "radio is searching" or "queue finished" replies.
  (#6)
- `/play` during a radio search started a second track instead of queueing.
  (#6)
- Radio fetched up to 50 playlist items when it needed 10. (#8)
- Huge `/seek` timestamps could overflow. (#4)
- A missing setting crashed the bot at startup instead of reporting what was
  missing. (#7)
- yt-dlp warned on every track that its JavaScript runtime (bun 1.4.5) was
  unsupported. (#13)

### Changed

- yt-dlp solves YouTube's challenges with deno 2.9.8 (the current LTS) instead
  of bun. (#13)
- The bot image runs Alpine 3.25 instead of Alpine 3.19, which was out of
  support. (#13)
- Built with Rust 1.100, and core dependencies upgraded: poise 0.7.1,
  songbird 0.6.1, config 0.15, metrics 0.25. OpenSSL is no longer needed.
  (#2, #15)
- Settings can come from environment variables (`DISCORD_TOKEN`,
  `YOUTUBE_API_KEY`, `GUILD_ID`), which override the secrets file. (#7)
- The bot no longer asks Discord for the privileged server members and
  presence intents. (#7)
- yt-dlp and ffmpeg errors are logged instead of discarded. (#5)

### Added

- **Grafana: playback latency.** New metrics for the time from `/play` to
  audio and from starting any track to audio, and a Playback Latency row on
  the dashboard. Timings are now Prometheus histograms, so Grafana shows
  percentiles over any time range. The stream success and error panels, which
  never showed data, are fixed. (#14)
- **Raspberry Pi deploys.** `mise run deploy` cross-compiles the bot and
  deploys it to the Pi, and `mise run deploy:rollback` restores the previous
  image. (#12)
- **mise** for development tools (Rust, yt-dlp, ffmpeg, deno) and tasks:
  `dev:up`, `lint`, `test`, `ci` and more. (#11)
- Templates for the secrets files, `Secrets.example.toml` and
  `Secrets.dev.example.toml`. (#12)
- Unit and integration tests, and CI that runs lint and tests on every pull
  request. (#4)

### Upgrade notes

- Grafana queries that filtered `luna_command_errors_total` by `user` no longer
  match: the label was removed, because it grew without limit. (#7)
- Duration metrics are histograms now (`_bucket`, `_sum`, `_count` series)
  instead of summaries with a `quantile` label. (#14)
- Upload the new `assets/profile.png` and `assets/profile-dev.png` to the bots
  in the Discord Developer Portal. (#16)

[Unreleased]: https://github.com/RamziA961/luna-rs/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/RamziA961/luna-rs/compare/b0d52af...v0.3.0

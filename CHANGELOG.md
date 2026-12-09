# Changelog

All notable changes to Tremor are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1] - 2026-12-09

### Fixed

- An event is no longer listed twice after USGS changes its preferred id. Tremor now reads
  each event's list of alternate ids and treats two records as one event when either lists
  the other's id. Before this fix the duplicate stayed in the table, the map and every
  count until the next 30-day fetch, up to 20 minutes later.
- A stale copy of an event from the hourly feed no longer replaces a newer copy from the
  30-day feed. Of the records for one event, the most recently updated is kept.

## [0.1.0] - 2026-12-09

First release.

### Added

- Live polling of the USGS `all_hour`, `all_day` and `all_month` feeds, with an on-disk
  cache so the app opens with the last data when the network is down.
- Feed status pill: live, retrying, stale, offline with cache, connecting, fixture.
- KPI row: events that need attention, largest magnitude, M4.5+ count and located events,
  each compared with the previous equal period.
- Dot-matrix world map, with a marker and a readout for the selected event.
- Dithered event-rate chart and stacked-square bars of M4.5+ events per day, both with a
  hover readout.
- Events table with magnitude and network filters, search on place, and a row menu to open
  the USGS page, copy coordinates or show the event on the map.
- Attention panel: PAGER alerts above green, USGS significance of 600 or more, 100 or more
  felt reports, and networks running above their 30-day baseline.
- Gauge showing the rank of the last 24 hours of M4.5+ events against earlier days.
- Keyboard shortcuts for search, period, refresh, theme, selection and the row menu, with a
  visible focus ring.
- Dark and light themes.
- `--dump` mode, and the `TREMOR_THEME`, `TREMOR_FIXTURE` and `TREMOR_FEED_BASE` variables.
- CI (format, lint, tests, fixture dump) and a release workflow that publishes an x86-64
  Linux archive with a checksum.

### Known limits

- Built and run on one machine only: Arch Linux with Hyprland on Wayland.
- No automated test of the rendered window.
- Chart hover readouts are not reachable from the keyboard.

[Unreleased]: https://github.com/harlanljones/tremor/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/harlanljones/tremor/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/harlanljones/tremor/releases/tag/v0.1.0

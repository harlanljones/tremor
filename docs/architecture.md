# Architecture

Tremor is one Rust crate with a library and a binary. The library holds everything that
can be tested without a window. The binary opens the window.

## Overview

```
USGS feeds ──fetch──▶ data ──Vec<Quake>──▶ agg ──Snapshot──▶ ui ──▶ viz ──▶ GPUI
                        │                                     ▲
                        └──── ~/.cache/tremor ────────────────┘ (first paint)
```

Data moves in one direction. The feed bodies become a list of events, the list becomes a
snapshot of everything the screen shows, and the view draws the snapshot. No view code
does arithmetic on events, and no aggregation code knows about pixels.

## Modules

| Path | Role | Depends on GPUI |
| --- | --- | --- |
| `src/data/model.rs` | `Quake`, the GeoJSON parser, `merge` | No |
| `src/data/feed.rs` | Blocking HTTP fetch of one feed | No |
| `src/data/cache.rs` | Read and write feed bodies on disk | No |
| `src/agg.rs` | Periods, filters, KPIs, series, attention rules, labels | No |
| `src/viz/raster.rs` | Pure rasterisers and geometry on the device-pixel grid | No |
| `src/viz/land.rs` | Lookup in the bundled land mask | No |
| `src/viz/paint.rs` | GPUI canvas elements that draw the charts | Yes |
| `src/theme.rs` | Colour tokens, type sizes, fonts | Yes |
| `src/ui.rs` | The `Dashboard` entity: state, polling, key handling, views | Yes |
| `src/main.rs` | Application start and the `--dump` mode | Yes |
| `src/bin/gen_landmask.rs` | One-off generator for `assets/land_720x360.bits` | No |

The GPUI-free modules are the ones the tests cover.

## Data

### Feeds

Tremor reads three USGS summary feeds: `all_hour`, `all_day` and `all_month`. They need no
key. `fetch` is a blocking `ureq` call with a 10 second connect timeout, a 60 second read
timeout and a 32 MB body limit. It runs on GPUI's background executor, so there is no async
runtime in the crate.

### Model

`parse_feed` turns a GeoJSON body into `Quake` values. A feature that is malformed, or is
missing an id, a time or coordinates, is skipped, not treated as an error, because the feed sometimes
carries incomplete records. Magnitude, place, felt reports and the PAGER alert are
optional and stay `Option` all the way to the screen.

`merge(base, overlay)` joins two lists. Two records are the same event when they share an
id, or when one lists the other's id in its `ids` list: USGS changes an event's preferred
id when another network's solution takes over, and about one event in ten in the 30-day
feed carries more than one id. Of the records for one event the most recently updated is
kept, and on a tie the overlay wins.

### Polling

`Dashboard::start_polling` runs one loop:

1. Load the cached bodies, if any, and paint them.
2. Fetch `all_hour`, `all_day` and `all_month`.
3. Every 60 seconds fetch `all_hour`. Every 20th tick also fetch `all_month`.
4. If the 30-day fetch fails, try it again on the next tick.
5. If more than 50 minutes passed since the last good fetch (a suspended laptop, say),
   fetch `all_month` too, because the hourly feed alone would leave a hole.

A body is written to the cache only after it parses. The write goes to a temporary file
that is then renamed, so a crash cannot leave half a file.

A second task repaints every 2 seconds so that ages and the feed meter keep time between
polls.

### Feed state

The status pill is computed from three facts: the time of the last good fetch, the time of
the cache, and whether a fetch is in flight.

| State | Meaning |
| --- | --- |
| `LIVE` | A fetch succeeded in the last 3 minutes |
| `LIVE · RETRYING` | Live, but the last hourly poll failed |
| `LIVE · 30D FEED FAILED` | Live, but the 30-day feed is missing or old |
| `STALE` | The last good fetch is older than 3 minutes |
| `OFFLINE · CACHED` | No fetch has succeeded; the screen shows the cache |
| `CONNECTING` | First fetch in flight |
| `FIXTURE` | Data came from `TREMOR_FIXTURE`; polling is off |

## Aggregation

`agg::snapshot(quakes, now_ms, &Filters) -> Snapshot` is the only entry point. It is a pure
function, and it runs again after every fetch and every filter change.

- **Windows are half-open.** An event at exactly the window start belongs to the earlier
  window: `(start, end]`.
- **Statistics count earthquakes only.** The feed also lists quarry blasts, explosions and
  other types. They appear in the table and are reported as "other types"; they are not in
  any count.
- **Buckets are anchored to now**, not to the clock hour: 24 one-hour buckets, 56
  three-hour buckets, or 30 one-day buckets.
- **The previous period is optional.** A comparison exists only when the loaded data
  reaches back to the start of the previous window. The 30-day period never has one.
- **Holes are tracked.** `coverage_start` records where the unbroken run of loaded data
  begins. Old cached events behind a hole stay in the table, but they do not count as a
  loaded previous period or as baseline history.

### Attention rules

An event needs attention when any of these is true:

- Its PAGER alert is present and is not `green`.
- Its USGS significance is 600 or more.
- It has 100 or more felt reports.

A network is listed as above baseline when, with at least 20 days of data, its count for
the last 24 hours is more than twice its prior daily mean, more than the mean plus three
times the square root of the mean, and the mean is at least 5.

### The gauge

`percentile_rank` gives the percentage of earlier days with fewer M4.5+ events than the
last 24 hours. It returns nothing with fewer than 20 earlier days.

## Drawing

GPUI draws in logical pixels and the displays this was built on run at fractional scales
(1.25 and 1.875). A dither pattern that is not aligned to device pixels turns to grey
blur, so every texture is laid out in device pixels.

- **Sprites.** The dithered area fill and the dot map are rasterised on the CPU into an
  opaque BGRA image of exactly the element's device-pixel size. `SpriteSlot` caches the
  image by data key and size, and drops the old texture when the key changes.
- **Quads.** Meters, bars, hover marks and the map marker are painted directly as quads
  whose size and pitch are whole device pixels.
- **Paths.** The gauge is drawn with `PathBuilder` arcs and ticks.
- **Overlays.** The selection marker and hover marks are painted on top of the cached
  sprite, so moving the pointer or the selection never rasterises again.

`viz/raster.rs` owns the geometry that both sides need: the map projection (`map_cell`,
`cell_center`), the pointer-to-bucket mapping (`series_index`, `bar_index`) and the bar
unit (`bar_unit`). The painter and the hit test call the same functions, so they cannot
disagree.

## View state

`Dashboard` is one GPUI entity. It holds the event list, the current `Snapshot`, the
filters, the selection, the open menu and the hover state. Views are plain methods that
return elements; none of them keeps state of its own, apart from the search field's
`InputState`.

Key bindings are registered in `bind_keys` under the `Dashboard` key context. The
navigation keys carry `!Input` so that they type text while the search field has focus.

## Tests

`tests/core.rs` covers the parser, merging, period edges, deltas, the percentile, each
attention rule, the cache round trip and the text helpers. `tests/raster.rs` runs the
rasterisers and the geometry at scales 1.0, 1.25, 1.875 and 2.0.

There is no automated test of the rendered window. The screenshots in this folder were
taken by hand.

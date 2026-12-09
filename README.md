# Tremor

A native earthquake dashboard for Linux, written in Rust with GPUI. It reads the
public USGS earthquake feeds and shows the last 24 hours, 7 days or 30 days.

![Tremor in the dark theme](docs/dark-live.png)

## What it shows

- **KPI row:** events that need attention, the largest magnitude, the M4.5+ count and the
  number of located events, each compared with the previous equal period.
- **Map:** a dot-matrix world map of events. The selected event gets an orange marker.
- **Charts:** a dithered event-rate chart and stacked-square bars of M4.5+ events per day.
- **Table:** every event in the period, with search on place and a row menu.
- **Needs attention:** events with a PAGER alert, USGS significance of 600 or more, or 100 or
  more felt reports, plus networks running above their 30-day baseline.

The gauge is the rank of the last 24 hours of M4.5+ events against earlier days in the feed.
It is not a forecast. The app never reads the feed's tsunami flag.

## Run

You need a recent Rust toolchain (edition 2024) and a Wayland or X11 desktop with Vulkan.

```bash
cargo run --release
```

The first build takes a few minutes. Feed bodies are cached in `~/.cache/tremor`, so the
app still opens with the last data when the network is down.

## Keyboard

| Key | Action |
| --- | --- |
| `/` | Focus the search field |
| `1` `2` `3` | 24 hours, 7 days, 30 days |
| `r` | Refresh |
| `t` | Switch between dark and light |
| `↑` `↓` or `k` `j` | Move the table selection |
| `Enter` | Open the selected event on the USGS site |
| `m` | Open the row menu for the selected event |
| `Esc` | Close the menu, then clear the selection, then clear the search |

## Environment variables

| Variable | Effect |
| --- | --- |
| `TREMOR_THEME=light` | Start in the light theme |
| `TREMOR_FIXTURE=path` | Load one GeoJSON file and do not poll |
| `TREMOR_FEED_BASE=url` | Read the feeds from another base URL |

## Tests

```bash
cargo test
```

The tests cover the feed parser, the period and baseline arithmetic, the attention rules
and the rasterisers at display scales 1.0, 1.25, 1.875 and 2.0.

## Data and assets

- Earthquake data: [USGS Earthquake Hazards Program](https://earthquake.usgs.gov/earthquakes/feed/v1.0/geojson.php), public domain.
- Land mask: generated from Natural Earth `ne_110m_land`, public domain.
- Fonts: Geist and Geist Mono, under the SIL Open Font License (`assets/fonts/OFL.txt`).

## Licence

MIT. See [LICENSE](LICENSE).

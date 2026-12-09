# Design

This document records what the screen is for, the rules it follows, and the choices that
were made where the data pushed back.

## Purpose

The screen answers one question: **does any recent earthquake need a closer look right
now?** Most of the time the answer is no, so the quiet state is designed as carefully as
the busy one.

It replaces reading the USGS "latest earthquakes" list and map by hand.

## Reading order

1. **Needs attention**, the first KPI card. A count, in the accent colour when it is not zero.
2. **Largest**, with place and age, then the M4.5+ count and the located-event count.
3. **The map**, for where.
4. **The charts**, for whether the rate is unusual.
5. **The table and the attention panel**, for which events.

## Visual rules

- **Surfaces** are near-neutral. Cards have a hairline border, a soft shadow and a 1 px
  inner highlight on the top edge.
- **One accent.** Orange marks only what the reader should look at: an attention count, an
  M6+ dot, the selected event, the latest bar, keyboard focus. Green and amber appear only
  in status pills.
- **Type.** Geist for prose, Geist Mono for labels and numbers. Labels are small, upper
  case and letter-spaced. Numbers use tabular figures so columns do not shift.
- **Texture is drawn, not imported.** Dither fills, dot grids, square meters and the
  hatched corner are all generated in code. There are no image assets apart from the land
  mask, which is data.
- **Radii** are 6, 8 and 12 px for chips, controls and cards.
- **Light and dark** come from the same token set in `src/theme.rs`.

## Components

| Component | Form | Why this form |
| --- | --- | --- |
| KPI card | Label, value, change, note | The change always names its comparison period |
| Seismicity map | Dot matrix on a land mask | Location matters; exact coastlines do not |
| Event rate | Line over a dithered fill | Shows shape over time without a heavy solid area |
| M4.5+ per day | Stacked squares | Small counts read better as countable units |
| Magnitude meter | Eight squares in each table row | Lets the eye scan a column for large events |
| Gauge | Semicircle of ticks | A single rank against earlier days |
| Feed meter | Forty squares | Seconds since the last poll, at a glance |

## Honesty rules

These are the constraints that shaped the labels.

- **The gauge is a rank, not a forecast.** It says so on its face, with the sample size.
- **Changes are neutral in colour.** More earthquakes is not "good" or "bad", so a delta
  is never green or red.
- **Small counts show absolute change.** "+2" is truthful where "+200%" would mislead.
- **No comparison without data.** When the earlier period is not loaded, the card says
  "prior period not loaded". The 30-day view says there is no prior period in the feed.
- **"Above baseline", never "anomaly".** The network rule is a simple rate test and is
  worded as one.
- **The tsunami flag is never read.** In the feed it marks that an event page links to
  tsunami information, not that a tsunami happened.
- **Global claims use M4.5+.** The catalogue is dense in the United States and thin
  elsewhere for small events, so only M4.5+ is treated as roughly complete worldwide, and
  the screen says which counts are which.
- **A bar unit is always true.** The bar chart states how many events one square stands
  for, and that number comes from the same function that draws the squares.
- **Other event types are visible.** Quarry blasts and explosions stay in the table and
  the header says how many there are, so the row count and the event count reconcile.

## States

| State | What the reader sees |
| --- | --- |
| Loading | Skeleton blocks in the shape of the final layout |
| Quiet | "All quiet" in the attention panel; the count card shows 0 in the normal text colour |
| Empty filter | A message in the table that names the filter to clear |
| Stale | An amber pill with the age of the last good fetch |
| Offline with cache | The cached data, with an amber pill giving the cache age |
| Error without cache | A panel with the error and a "Try again" button |

## Interaction

- Every sidebar item is a real filter with a live count.
- Selecting a table row marks the event on the map and shows a one-line readout.
- Hovering a chart replaces its header text with the value under the pointer.
- Everything reachable with the pointer is reachable with the keyboard, apart from chart
  hover. The key list is in the README.
- Focus is shown as a 1 px accent outline that does not move the layout.

## Known limits

- Below 1360 px wide the table hides the age, network and significance columns. Below
  1180 px, which only a tiling window manager can force, it also hides depth and status so
  the place column stays.
- The map covers latitudes 78° north to 58° south. An event outside that range is listed
  and can be selected, and its readout says "off map".
- The arrow and return glyphs in the shortcut hint are not in Geist Mono and come from a
  system fallback font.

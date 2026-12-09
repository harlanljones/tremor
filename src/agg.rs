//! Pure aggregation over the event list. No UI types here.

use crate::data::model::Quake;
use std::collections::HashMap;

pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    Day,
    Week,
    Month,
}

impl Period {
    pub fn ms(self) -> i64 {
        match self {
            Period::Day => DAY_MS,
            Period::Week => 7 * DAY_MS,
            Period::Month => 30 * DAY_MS,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Period::Day => "24H",
            Period::Week => "7D",
            Period::Month => "30D",
        }
    }
    /// (bucket length, bucket count) for the event-rate chart.
    pub fn buckets(self) -> (i64, usize) {
        match self {
            Period::Day => (HOUR_MS, 24),
            Period::Week => (3 * HOUR_MS, 56),
            Period::Month => (DAY_MS, 30),
        }
    }
    /// The feed holds 30 days, so a 30-day period has nothing to compare against.
    pub fn has_previous(self) -> bool {
        self != Period::Month
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filters {
    pub period: Period,
    pub min_mag: Option<f32>,
    pub net: Option<String>,
    pub search: String,
}

impl Default for Filters {
    fn default() -> Self {
        Self { period: Period::Day, min_mag: None, net: None, search: String::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Largest {
    pub mag: f32,
    pub place: String,
    pub time_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kpis {
    pub largest: Option<Largest>,
    pub largest_prev: Option<f32>,
    /// False when the loaded data does not reach back over the whole previous period, so
    /// there is nothing honest to compare against (all `*_prev` are then None).
    pub prev_loaded: bool,
    pub m45: usize,
    pub m45_prev: Option<usize>,
    pub located: usize,
    pub located_prev: Option<usize>,
    pub significant: usize,
    pub significant_prev: Option<usize>,
    /// Events in the previous period that would have raised an attention item.
    pub notable_prev: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    Significant,
    Pager,
    Felt,
    AboveBaseline,
}

impl Reason {
    pub fn chip(&self) -> &'static str {
        match self {
            Reason::Significant => "SIG >= 600",
            Reason::Pager => "PAGER",
            Reason::Felt => "FELT >= 100",
            Reason::AboveBaseline => "ABOVE BASELINE",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attention {
    pub reason: Reason,
    pub title: String,
    pub detail: String,
    pub quake_id: Option<String>,
    pub time_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapPoint {
    pub lon: f32,
    pub lat: f32,
    pub mag: f32,
    /// 0.0 = just happened, 1.0 = at the far edge of the period.
    pub age: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub now_ms: i64,
    pub kpis: Kpis,
    /// Events per bucket, oldest first.
    pub series: Vec<u32>,
    /// M4.5+ events per day over 30 days, oldest first.
    pub m45_daily: Vec<u32>,
    /// Percentile (0-100) of the last 24 h M4.5+ count among the prior daily windows.
    pub percentile: Option<u8>,
    pub percentile_n: usize,
    pub attention: Vec<Attention>,
    /// Last event that would have raised an attention item, for the quiet state.
    pub last_notable: Option<Largest>,
    /// Networks by count in the period, largest first. Counted under the magnitude and
    /// search filters, so each number is what a click on that network shows.
    pub nets: Vec<(String, usize)>,
    /// Sum over all networks of `nets`: the count behind "All networks".
    pub net_total: usize,
    /// Counts in the period at floors: all, 2.5, 4.5, 6.0, under the network and search filters.
    pub mag_counts: [usize; 4],
    /// The loaded data does not reach back to the start of the period.
    pub partial: bool,
    /// Indices into the event list for the table, newest first.
    pub rows: Vec<usize>,
    /// Table rows that are not earthquakes (explosions, quarry blasts...). The KPIs leave these out.
    pub other_types: usize,
    pub map: Vec<MapPoint>,
}

pub const MAG_FLOORS: [Option<f32>; 4] = [None, Some(2.5), Some(4.5), Some(6.0)];

fn at_least(q: &Quake, floor: Option<f32>) -> bool {
    match floor {
        None => true,
        Some(f) => q.mag.is_some_and(|m| m >= f),
    }
}

fn in_window(q: &Quake, start: i64, end: i64) -> bool {
    q.time_ms > start && q.time_ms <= end
}

fn place_of(q: &Quake) -> String {
    q.place.clone().unwrap_or_else(|| "Unknown location".into())
}

/// Percent of `prior` values strictly below `current`, 0-100.
pub fn percentile_rank(current: u32, prior: &[u32]) -> Option<u8> {
    if prior.len() < 20 {
        return None;
    }
    let below = prior.iter().filter(|&&v| v < current).count();
    Some(((below * 100) as f64 / prior.len() as f64).round() as u8)
}

fn is_notable(q: &Quake) -> bool {
    q.sig >= 600 || q.felt.is_some_and(|f| f >= 100) || q.alert.as_deref().is_some_and(|a| a != "green")
}

pub fn snapshot(quakes: &[Quake], now_ms: i64, f: &Filters) -> Snapshot {
    snapshot_covered(quakes, now_ms, f, None)
}

/// Where the unbroken run of loaded data that ends at `now_ms` starts, after a good fetch.
///
/// `current` is the start so far (`None` = as far back as the events go). `last_good` is when
/// the data was last complete up to its own "now". `window_ms` is how far back the fetched
/// feed reaches. A fetch that reaches back to `last_good` joins the two runs; one that does
/// not leaves a hole, so the run now starts at the edge of the fetched feed.
pub fn coverage_start(current: Option<i64>, last_good: Option<i64>, now_ms: i64, window_ms: i64) -> Option<i64> {
    let edge = now_ms - window_ms;
    match last_good {
        Some(t) if t >= edge => current,
        _ => Some(current.map_or(edge, |c| c.max(edge))),
    }
}

/// `snapshot`, told where the unbroken run of loaded data starts. Events older than
/// `covered_from` may sit behind a hole, so they do not count as a loaded prior period
/// or as baseline history.
pub fn snapshot_covered(quakes: &[Quake], now_ms: i64, f: &Filters, covered_from: Option<i64>) -> Snapshot {
    let span = f.period.ms();
    let (cur_start, prev_start) = (now_ms - span, now_ms - 2 * span);
    let eq: Vec<&Quake> = quakes.iter().filter(|q| q.is_earthquake()).collect();
    let cur: Vec<&Quake> = eq.iter().copied().filter(|q| in_window(q, cur_start, now_ms)).collect();
    // How far back the loaded data reaches. A feed is never cut exactly at a window edge,
    // so allow a small slack before calling a window "not loaded".
    let oldest = eq.iter().map(|q| q.time_ms).min().unwrap_or(now_ms).max(covered_from.unwrap_or(i64::MIN));
    let slack = span / 24;
    let prev_loaded = f.period.has_previous() && oldest <= prev_start + slack;
    let partial = oldest > cur_start + slack;
    let prev: Option<Vec<&Quake>> = prev_loaded.then(|| eq.iter().copied().filter(|q| in_window(q, prev_start, cur_start)).collect());

    fn max_mag<'a>(v: &[&'a Quake]) -> Option<(f32, &'a Quake)> {
        v.iter().filter_map(|q| q.mag.map(|m| (m, *q))).max_by(|a, b| a.0.total_cmp(&b.0))
    }
    let count = |v: &[&Quake], p: &dyn Fn(&Quake) -> bool| v.iter().filter(|q| p(q)).count();
    let m45 = |q: &Quake| at_least(q, Some(4.5));
    let sig = |q: &Quake| q.sig >= 600;

    // Case-insensitive substring match on the place name.
    let needle = f.search.trim().to_lowercase();
    let text_ok = |q: &Quake| needle.is_empty() || q.place.as_ref().is_some_and(|p| p.to_lowercase().contains(&needle));
    let net_ok = |q: &Quake| f.net.as_ref().is_none_or(|n| &q.net == n);
    let passes = |q: &Quake| at_least(q, f.min_mag) && net_ok(q) && text_ok(q);
    // "Located events" is the view count: it follows every filter, like the map and the table.
    let located = |q: &Quake| passes(q);

    let kpis = Kpis {
        largest: max_mag(&cur).map(|(m, q)| Largest { mag: m, place: place_of(q), time_ms: q.time_ms }),
        largest_prev: prev.as_ref().and_then(|p| max_mag(p)).map(|(m, _)| m),
        prev_loaded,
        m45: count(&cur, &m45),
        m45_prev: prev.as_ref().map(|p| count(p, &m45)),
        located: count(&cur, &located),
        located_prev: prev.as_ref().map(|p| count(p, &located)),
        significant: count(&cur, &sig),
        significant_prev: prev.as_ref().map(|p| count(p, &sig)),
        notable_prev: prev.as_ref().map(|p| count(p, &is_notable)),
    };

    let (bucket_ms, n) = f.period.buckets();
    let mut series = vec![0u32; n];
    for q in cur.iter().filter(|q| passes(q)) {
        let idx = ((q.time_ms - cur_start - 1) / bucket_ms) as usize;
        if let Some(slot) = series.get_mut(idx) {
            *slot += 1;
        }
    }

    let month_start = now_ms - 30 * DAY_MS;
    let mut m45_daily = vec![0u32; 30];
    for q in eq.iter().filter(|q| m45(q) && in_window(q, month_start, now_ms)) {
        let idx = ((q.time_ms - month_start - 1) / DAY_MS) as usize;
        if let Some(slot) = m45_daily.get_mut(idx) {
            *slot += 1;
        }
    }
    // Only trust the baseline when the feed really reaches back about 30 days. `full_days`
    // counts the 24 h windows, back from now, that the data covers completely; the last
    // 24 h is one of them, so one fewer is usable as history.
    // Events dated after `now_ms` (a clock that is behind) must not wrap the day count.
    let covered_ms = (now_ms - oldest).max(0);
    let full_days = ((covered_ms + HOUR_MS) / DAY_MS) as usize;
    let prior = &m45_daily[..29];
    let usable = &prior[29 - full_days.saturating_sub(1).min(29)..];
    let percentile = percentile_rank(m45_daily[29], usable);
    let percentile_n = usable.len();

    let mut net_counts: HashMap<&str, usize> = HashMap::new();
    for q in cur.iter().filter(|q| at_least(q, f.min_mag) && text_ok(q)) {
        *net_counts.entry(q.net.as_str()).or_default() += 1;
    }
    let mut nets: Vec<(String, usize)> = net_counts.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    nets.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let net_total = nets.iter().map(|n| n.1).sum();

    let mut mag_counts = [0usize; 4];
    for (i, floor) in MAG_FLOORS.iter().enumerate() {
        mag_counts[i] = cur.iter().filter(|q| at_least(q, *floor) && net_ok(q) && text_ok(q)).count();
    }

    let mut attention = Vec::new();
    for q in &cur {
        let reason = if q.alert.as_deref().is_some_and(|a| a != "green") {
            Some(Reason::Pager)
        } else if q.sig >= 600 {
            Some(Reason::Significant)
        } else if q.felt.is_some_and(|n| n >= 100) {
            Some(Reason::Felt)
        } else {
            None
        };
        if let Some(reason) = reason {
            let mag = q.mag.map(|m| format!("M{m:.1}")).unwrap_or_else(|| "M?".into());
            let detail = match reason {
                Reason::Pager => format!("PAGER {}", q.alert.clone().unwrap_or_default().to_uppercase()),
                Reason::Felt => format!("{} felt reports", q.felt.unwrap_or(0)),
                _ => format!("significance {}", q.sig),
            };
            attention.push(Attention {
                reason,
                title: format!("{mag} {}", place_of(q)),
                detail,
                quake_id: Some(q.id.clone()),
                time_ms: q.time_ms,
            });
        }
    }
    // Networks running above their own daily mean over the days before the last 24 h.
    if full_days >= 20 {
        let prior_days = (covered_ms as f64 / DAY_MS as f64 - 1.0).clamp(1.0, 29.0);
        let mut month: HashMap<&str, usize> = HashMap::new();
        let mut day: HashMap<&str, usize> = HashMap::new();
        for q in eq.iter().filter(|q| in_window(q, month_start, now_ms)) {
            *month.entry(q.net.as_str()).or_default() += 1;
            if in_window(q, now_ms - DAY_MS, now_ms) {
                *day.entry(q.net.as_str()).or_default() += 1;
            }
        }
        let mut hits: Vec<(&str, usize, f64)> = Vec::new();
        for (net, total) in &month {
            let today = *day.get(net).unwrap_or(&0);
            let mean = (*total - today) as f64 / prior_days;
            if mean >= 5.0 && today as f64 > 2.0 * mean && today as f64 > mean + 3.0 * mean.sqrt() {
                hits.push((net, today, mean));
            }
        }
        hits.sort_by(|a, b| (b.1 as f64 / b.2).total_cmp(&(a.1 as f64 / a.2)));
        for (net, today, mean) in hits {
            attention.push(Attention {
                reason: Reason::AboveBaseline,
                title: format!("Network {} at {:.1}x its prior daily mean", net.to_uppercase(), today as f64 / mean),
                detail: format!("{today} events in 24 h vs {mean:.0} per day"),
                quake_id: None,
                time_ms: now_ms,
            });
        }
    }
    // Events first, newest first; the network statements (no event id) go after them.
    attention.sort_by(|a, b| a.quake_id.is_none().cmp(&b.quake_id.is_none()).then(b.time_ms.cmp(&a.time_ms)));

    let last_notable =
        eq.iter().filter(|q| is_notable(q)).find_map(|q| q.mag.map(|m| Largest { mag: m, place: place_of(q), time_ms: q.time_ms }));

    let rows: Vec<usize> =
        quakes.iter().enumerate().filter(|(_, q)| in_window(q, cur_start, now_ms) && passes(q)).map(|(i, _)| i).collect();
    let other_types = rows.iter().filter(|&&i| !quakes[i].is_earthquake()).count();

    let map: Vec<MapPoint> = cur
        .iter()
        .filter(|q| passes(q))
        .map(|q| MapPoint {
            lon: q.lon as f32,
            lat: q.lat as f32,
            mag: q.mag.unwrap_or(0.0),
            age: ((now_ms - q.time_ms) as f64 / span as f64).clamp(0.0, 1.0) as f32,
        })
        .collect();

    Snapshot {
        now_ms,
        kpis,
        series,
        m45_daily,
        percentile,
        percentile_n,
        attention,
        last_notable,
        nets,
        net_total,
        mag_counts,
        partial,
        rows,
        other_types,
        map,
    }
}

/// The sidebar's network list: the `limit` busiest networks, plus the active one when it
/// is not among them (with a count of 0 when it has no events), so a filter is never hidden.
pub fn net_items(nets: &[(String, usize)], active: Option<&str>, limit: usize) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = nets.iter().take(limit).cloned().collect();
    if let Some(a) = active
        && !out.iter().any(|(n, _)| n == a)
    {
        let count = nets.iter().find(|(n, _)| n == a).map(|n| n.1).unwrap_or(0);
        out.push((a.to_string(), count));
    }
    out
}

/// Is the event `id` one of the table rows?
pub fn in_rows(quakes: &[Quake], rows: &[usize], id: &str) -> bool {
    rows.iter().any(|&i| quakes.get(i).is_some_and(|q| q.id == id))
}

/// Text for the empty table. It names every active filter, so it never blames the wrong one.
pub fn empty_hint(f: &Filters) -> String {
    let searching = !f.search.trim().is_empty();
    let narrowed = f.min_mag.is_some() || f.net.is_some();
    match (scope_label(f), searching, narrowed) {
        (Some(scope), true, true) => {
            format!("Nothing matches {scope}. Press Esc to clear the search, or change the magnitude or network filter.")
        }
        (Some(scope), true, false) => format!("Nothing matches {scope}. Press Esc to clear the search."),
        (Some(scope), false, _) => format!("No events for {scope}. Clear the magnitude or network filter to see events."),
        (None, ..) => "No events in this period.".to_string(),
    }
}

/// The active view filters as one label, e.g. `M4.5+ · AK · "COBB"`, or None when no
/// filter is set. The period is not a filter.
pub fn scope_label(f: &Filters) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(m) = f.min_mag {
        parts.push(format!("M{m:.1}+"));
    }
    if let Some(n) = &f.net {
        parts.push(n.to_uppercase());
    }
    let needle = f.search.trim();
    if !needle.is_empty() {
        parts.push(format!("\"{}\"", needle.to_uppercase()));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// "+12%" style change, or an absolute change when the base is small.
pub fn count_delta(cur: usize, prev: Option<usize>) -> Option<String> {
    let prev = prev?;
    let diff = cur as i64 - prev as i64;
    if prev < 10 {
        return Some(format!("{diff:+}"));
    }
    Some(format!("{:+.1}%", diff as f64 * 100.0 / prev as f64))
}

/// "3m", "5h", "2d" age label.
pub fn age_label(now_ms: i64, then_ms: i64) -> String {
    let s = ((now_ms - then_ms).max(0)) / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// (month 1-12, day, hour, minute) in UTC from epoch milliseconds (civil-from-days, no
/// time crate needed).
pub fn utc_parts(ms: i64) -> (u32, u32, u32, u32) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let doe = (days + 719_468).rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (m as u32, d as u32, (rem / 3600) as u32, ((rem % 3600) / 60) as u32)
}

/// "12-08 23:41" UTC from epoch milliseconds.
pub fn utc_label(ms: i64) -> String {
    let (m, d, hh, mm) = utc_parts(ms);
    format!("{m:02}-{d:02} {hh:02}:{mm:02}")
}

const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

/// Start and end of bucket `ix` of `n` buckets of `bucket_ms` that end at `now_ms`.
pub fn bucket_span(now_ms: i64, bucket_ms: i64, n: usize, ix: usize) -> (i64, i64) {
    let start = now_ms - (n as i64 - ix as i64) * bucket_ms;
    (start, start + bucket_ms)
}

/// Hover readout for one chart bucket: "14:00 UTC · 12 EVENTS" for buckets shorter than a
/// day (with the date when the chart spans more than a day). Day buckets are rolling 24 h
/// windows that end at `now_ms`, not calendar days, so they name the moment they end:
/// "TO DEC 03 14:00 UTC · 9 EVENTS".
pub fn bucket_label(now_ms: i64, bucket_ms: i64, n: usize, ix: usize, count: u32) -> String {
    let (start, end) = bucket_span(now_ms, bucket_ms, n, ix);
    let events = if count == 1 { "1 EVENT".to_string() } else { format!("{count} EVENTS") };
    if bucket_ms >= DAY_MS {
        let (m, d, hh, mm) = utc_parts(end);
        return format!("TO {} {d:02} {hh:02}:{mm:02} UTC · {events}", MONTHS[(m as usize - 1) % 12]);
    }
    let (m, d, hh, mm) = utc_parts(start);
    if bucket_ms * n as i64 > DAY_MS {
        format!("{} {d:02} {hh:02}:{mm:02} UTC · {events}", MONTHS[(m as usize - 1) % 12])
    } else {
        format!("{hh:02}:{mm:02} UTC · {events}")
    }
}

/// Clipboard text for an event position: latitude first, four decimals.
pub fn coord_text(lat: f64, lon: f64) -> String {
    format!("{lat:.4}, {lon:.4}")
}

/// One-line readout for the selected event: "M4.4 · 73 KM SW OF ACAJUTLA · 37.4 KM DEEP".
/// Long place names are cut at `max_place` characters.
pub fn selection_readout(q: &Quake, max_place: usize) -> String {
    let mut parts = vec![q.mag.map(|m| format!("M{m:.1}")).unwrap_or_else(|| "M?".into())];
    let place = place_of(q).to_uppercase();
    parts.push(if place.chars().count() > max_place {
        format!("{}…", place.chars().take(max_place.saturating_sub(1)).collect::<String>().trim_end())
    } else {
        place
    });
    if let Some(d) = q.depth_km {
        parts.push(format!("{d:.1} KM DEEP"));
    }
    parts.join(" · ")
}

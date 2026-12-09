use tremor::agg::{self, DAY_MS, Filters, HOUR_MS, Period, Reason};
use tremor::data::model::{Quake, merge, parse_feed};
use tremor::data::{cache, feed::FeedKind};

fn day() -> Vec<Quake> {
    parse_feed(include_bytes!("fixtures/all_day.geojson")).unwrap().quakes
}

fn q(id: &str, t: i64, mag: f32) -> Quake {
    Quake {
        id: id.into(),
        ids: vec![id.into()],
        time_ms: t,
        updated_ms: t,
        mag: Some(mag),
        place: Some("Somewhere".into()),
        net: "us".into(),
        kind: "earthquake".into(),
        reviewed: true,
        sig: 0,
        felt: None,
        alert: None,
        mag_type: None,
        lon: 0.0,
        lat: 0.0,
        depth_km: Some(10.0),
        url: None,
    }
}

#[test]
fn parses_real_feed_sorted_newest_first() {
    let feed = parse_feed(include_bytes!("fixtures/all_day.geojson")).unwrap();
    assert_eq!(feed.quakes.len(), 263);
    assert!(feed.generated_ms > 0);
    assert!(feed.quakes.windows(2).all(|w| w[0].time_ms >= w[1].time_ms));
    assert_eq!(feed.quakes.iter().filter(|q| !q.is_earthquake()).count(), 2);
}

#[test]
fn tolerates_nulls_and_skips_broken_features() {
    let body = br#"{"features":[
      {"id":"a","properties":{"mag":null,"place":null,"time":1000,"type":"earthquake"},"geometry":{"coordinates":[1.0,2.0,null]}},
      {"id":"b","properties":{"mag":1.0,"time":null},"geometry":{"coordinates":[1.0,2.0,3.0]}},
      {"id":"c","properties":{"mag":1.0,"time":5},"geometry":null}]}"#;
    let feed = parse_feed(body).unwrap();
    assert_eq!(feed.quakes.len(), 1);
    assert_eq!(feed.quakes[0].mag, None);
    assert_eq!(feed.quakes[0].depth_km, None);
    assert!(parse_feed(b"<html>oops</html>").is_err());
}

#[test]
fn merge_overlay_wins_by_id() {
    let base = vec![q("a", 10, 1.0), q("b", 20, 2.0)];
    let overlay = vec![q("b", 20, 2.5), q("c", 30, 3.0)];
    let out = merge(&base, &overlay);
    assert_eq!(out.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["c", "b", "a"]);
    assert_eq!(out[1].mag, Some(2.5));
}

#[test]
fn kpis_and_previous_period() {
    let now = 100 * DAY_MS;
    // "old" shows that the data reaches back over the whole previous day.
    let mut v =
        vec![q("a", now - HOUR_MS, 5.2), q("b", now - 2 * HOUR_MS, 4.6), q("c", now - 30 * HOUR_MS, 6.1), q("old", now - 3 * DAY_MS, 1.0)];
    v[0].sig = 650;
    let mut boom = q("x", now - HOUR_MS, 9.0);
    boom.kind = "explosion".into();
    v.push(boom);
    let s = agg::snapshot(&v, now, &Filters::default());
    assert_eq!(s.kpis.largest.as_ref().unwrap().mag, 5.2, "non-earthquakes are excluded");
    assert_eq!(s.kpis.largest_prev, Some(6.1));
    assert_eq!((s.kpis.m45, s.kpis.m45_prev), (2, Some(1)));
    assert_eq!(s.kpis.significant, 1);
    assert_eq!(s.series.len(), 24);
    assert_eq!(s.series.iter().sum::<u32>(), 2);
    assert_eq!((s.series[22], s.series[21]), (1, 1), "events exactly 1 h and 2 h old close their buckets");
    assert_eq!(s.rows.len(), 3, "the table keeps non-earthquake rows");
    let month = agg::snapshot(&v, now, &Filters { period: Period::Month, ..Default::default() });
    assert_eq!(month.kpis.m45_prev, None);
}

#[test]
fn period_edges_are_half_open() {
    let now = 50 * DAY_MS;
    let v = vec![q("edge", now - DAY_MS, 5.0), q("now", now, 5.0), q("old", now - 3 * DAY_MS, 1.0)];
    let s = agg::snapshot(&v, now, &Filters::default());
    assert_eq!(s.kpis.m45, 1);
    assert_eq!(s.kpis.m45_prev, Some(1));
}

#[test]
fn attention_rules() {
    let now = 100 * DAY_MS;
    let mut a = q("sig", now - 1000, 6.5);
    a.sig = 700;
    let mut b = q("felt", now - 2000, 3.9);
    b.felt = Some(250);
    let mut c = q("pager", now - 3000, 7.1);
    c.alert = Some("yellow".into());
    let mut d = q("green", now - 4000, 5.0);
    d.alert = Some("green".into());
    let s = agg::snapshot(&[a, b, c, d], now, &Filters::default());
    let reasons: Vec<_> = s.attention.iter().map(|x| x.reason.clone()).collect();
    assert_eq!(reasons, [Reason::Significant, Reason::Felt, Reason::Pager]);
    assert!(s.last_notable.is_some());
}

#[test]
fn baseline_rule_needs_history_and_a_real_jump() {
    let now = 100 * DAY_MS;
    let mut v = Vec::new();
    for d in 1..30 {
        for i in 0..10 {
            v.push(q(&format!("h{d}-{i}"), now - d * DAY_MS - i * 1000 - 1, 1.0));
        }
    }
    for i in 0..40 {
        v.push(q(&format!("t{i}"), now - i * 1000 - 1, 1.0));
    }
    let s = agg::snapshot(&v, now, &Filters::default());
    assert!(s.attention.iter().any(|a| a.reason == Reason::AboveBaseline));
    let quiet = agg::snapshot(&v[..290], now, &Filters::default());
    assert!(!quiet.attention.iter().any(|a| a.reason == Reason::AboveBaseline));
}

#[test]
fn percentile_and_formatting() {
    assert_eq!(agg::percentile_rank(5, &[1; 10]), None, "too little history");
    let prior: Vec<u32> = (0..29).collect();
    assert_eq!(agg::percentile_rank(0, &prior), Some(0));
    assert_eq!(agg::percentile_rank(100, &prior), Some(100));
    assert_eq!(agg::count_delta(12, Some(10)).unwrap(), "+20.0%");
    assert_eq!(agg::count_delta(2, Some(5)).unwrap(), "-3");
    assert_eq!(agg::count_delta(2, None), None);
    assert_eq!(agg::age_label(10 * HOUR_MS, 7 * HOUR_MS), "3h");
    assert_eq!(agg::utc_label(1_796_800_536_870), "12-09 07:15");
}

#[test]
fn filters_apply_to_rows_and_map() {
    let v = day();
    let now = v[0].time_ms;
    let all = agg::snapshot(&v, now, &Filters::default());
    let big = agg::snapshot(&v, now, &Filters { min_mag: Some(2.5), ..Default::default() });
    assert!(big.rows.len() < all.rows.len());
    assert_eq!(all.mag_counts[1], big.kpis.located);
    let net = all.nets[0].0.clone();
    let one = agg::snapshot(&v, now, &Filters { net: Some(net.clone()), ..Default::default() });
    assert!(one.rows.iter().all(|&i| v[i].net == net));
    assert_eq!(one.rows.len(), one.map.len() + one.rows.iter().filter(|&&i| !v[i].is_earthquake()).count());
}

#[test]
fn cache_round_trip_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    assert!(cache::load(dir.path(), FeedKind::Hour).is_none());
    cache::store(dir.path(), FeedKind::Hour, b"{\"features\":[]}").unwrap();
    let (body, written) = cache::load(dir.path(), FeedKind::Hour).unwrap();
    assert_eq!(body, b"{\"features\":[]}");
    assert!(written > 0);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temp file left behind");
}

#[test]
fn search_matches_place_case_insensitively() {
    let now = 100 * DAY_MS;
    let mut v = vec![q("a", now - HOUR_MS, 3.0), q("b", now - 2 * HOUR_MS, 5.0), q("c", now - 3 * HOUR_MS, 2.0)];
    v[0].place = Some("12 km NW of The Geysers, CA".into());
    v[1].place = Some("Kermadec Islands region".into());
    v[2].place = None;
    let find = |s: &str| {
        let f = Filters { search: s.into(), ..Filters::default() };
        let snap = agg::snapshot(&v, now, &f);
        assert_eq!(snap.rows.len(), snap.map.len(), "rows and map use the same filter");
        snap.rows.iter().map(|&i| v[i].id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(find(""), ["a", "b", "c"]);
    assert_eq!(find("GEYSERS"), ["a"]);
    assert_eq!(find("  kermadec "), ["b"], "surrounding spaces are ignored");
    assert_eq!(find("islands reg"), ["b"], "substring, not whole word");
    assert!(find("atlantis").is_empty());
    // "Located events" is the view count and follows the search; M4.5+ describes the period.
    let f = Filters { search: "atlantis".into(), ..Filters::default() };
    let k = agg::snapshot(&v, now, &f).kpis;
    assert_eq!((k.located, k.m45), (0, 1));
}

#[test]
fn rows_count_other_event_types() {
    let now = 100 * DAY_MS;
    let mut v = vec![q("a", now - HOUR_MS, 2.0), q("b", now - 2 * HOUR_MS, 1.0)];
    v[1].kind = "quarry blast".into();
    let s = agg::snapshot(&v, now, &Filters::default());
    assert_eq!((s.rows.len(), s.other_types, s.kpis.located), (2, 1, 1));
}

#[test]
fn bucket_labels_name_the_bucket_under_the_pointer() {
    // 1970-12-03 14:00 UTC
    let now = (336 * 24 + 14) * HOUR_MS;
    assert_eq!(agg::utc_label(now), "12-03 14:00");
    let (len, n) = Period::Day.buckets();
    assert_eq!(agg::bucket_span(now, len, n, n - 1), (now - HOUR_MS, now));
    assert_eq!(agg::bucket_span(now, len, n, 0).0, now - DAY_MS);
    assert_eq!(agg::bucket_label(now, len, n, n - 1, 12), "13:00 UTC · 12 EVENTS");
    assert_eq!(agg::bucket_label(now, len, n, 0, 1), "14:00 UTC · 1 EVENT");
    let (len, n) = Period::Week.buckets();
    assert_eq!(agg::bucket_label(now, len, n, n - 1, 0), "DEC 03 11:00 UTC · 0 EVENTS");
    let (len, n) = Period::Month.buckets();
    // Day buckets are rolling 24 h windows, so they name the moment they end, not a date.
    assert_eq!(agg::bucket_label(now, len, n, n - 1, 9), "TO DEC 03 14:00 UTC · 9 EVENTS");
    assert_eq!(agg::bucket_label(now, len, n, n - 2, 9), "TO DEC 02 14:00 UTC · 9 EVENTS");
    // The label and the series agree on which bucket an event falls in.
    let s = agg::snapshot(&[q("a", now - 90 * 60_000, 3.0)], now, &Filters::default());
    let ix = s.series.iter().position(|&c| c == 1).unwrap();
    let (start, end) = agg::bucket_span(now, HOUR_MS, 24, ix);
    assert!(start < now - 90 * 60_000 && now - 90 * 60_000 <= end);
}

#[test]
fn selection_readout_and_coordinates() {
    let mut e = q("a", 0, 4.44);
    e.place = Some("73 km SW of Acajutla".into());
    e.depth_km = Some(37.42);
    assert_eq!(agg::selection_readout(&e, 48), "M4.4 · 73 KM SW OF ACAJUTLA · 37.4 KM DEEP");
    assert_eq!(agg::selection_readout(&e, 10), "M4.4 · 73 KM SW… · 37.4 KM DEEP");
    e.depth_km = None;
    e.mag = None;
    assert_eq!(agg::selection_readout(&e, 48), "M? · 73 KM SW OF ACAJUTLA");
    assert_eq!(agg::coord_text(13.5, -89.123456), "13.5000, -89.1235");
}

#[test]
fn no_delta_when_the_previous_period_is_not_loaded() {
    let now = 100 * DAY_MS;
    // A day feed only: nothing older than 24 h.
    let v = vec![q("a", now - HOUR_MS, 5.0), q("b", now - 23 * HOUR_MS, 5.0)];
    let s = agg::snapshot(&v, now, &Filters::default());
    assert!(!s.kpis.prev_loaded && !s.partial);
    assert_eq!((s.kpis.m45_prev, s.kpis.located_prev, s.kpis.notable_prev, s.kpis.largest_prev), (None, None, None, None));
    // The same data cannot fill a 7-day view.
    let week = agg::snapshot(&v, now, &Filters { period: Period::Week, ..Default::default() });
    assert!(week.partial && !week.kpis.prev_loaded);
    // With two days loaded the previous day is real, even when it is quiet.
    let mut v = v;
    v.push(q("old", now - 47 * HOUR_MS - HOUR_MS / 2, 1.0));
    let s = agg::snapshot(&v, now, &Filters::default());
    assert!(s.kpis.prev_loaded);
    assert_eq!((s.kpis.m45_prev, s.kpis.notable_prev), (Some(0), Some(0)));
}

#[test]
fn facet_counts_follow_the_other_filters() {
    let now = 100 * DAY_MS;
    let mut v =
        vec![q("a", now - HOUR_MS, 5.0), q("b", now - 2 * HOUR_MS, 3.0), q("c", now - 3 * HOUR_MS, 5.5), q("d", now - 4 * HOUR_MS, 1.0)];
    v[2].net = "ak".into();
    v[3].net = "ak".into();
    v[3].place = Some("Cobb, CA".into());
    let snap = |f: Filters| agg::snapshot(&v, now, &f);
    // Magnitude counts honour the network: each number is what a click on it shows.
    let ak = snap(Filters { net: Some("ak".into()), ..Default::default() });
    assert_eq!(ak.mag_counts, [2, 1, 1, 0]);
    assert_eq!(ak.net_total, 4, "\"All networks\" ignores the network filter");
    // Network counts honour the magnitude floor and the search.
    let big = snap(Filters { min_mag: Some(4.5), ..Default::default() });
    assert_eq!(big.nets, [("ak".to_string(), 1), ("us".to_string(), 1)]);
    let cobb = snap(Filters { search: "cobb".into(), ..Default::default() });
    assert_eq!((cobb.nets.clone(), cobb.net_total, cobb.mag_counts), (vec![("ak".to_string(), 1)], 1, [1, 0, 0, 0]));
    assert_eq!(cobb.kpis.located, cobb.rows.len());
}

#[test]
fn active_network_is_always_listed() {
    let nets: Vec<(String, usize)> =
        ["us", "ak", "ci", "nc", "hv", "tx", "pr"].iter().enumerate().map(|(i, n)| (n.to_string(), 70 - i)).collect();
    let names = |active: Option<&str>| agg::net_items(&nets, active, 6).into_iter().map(|n| n.0).collect::<Vec<_>>();
    assert_eq!(names(None), ["us", "ak", "ci", "nc", "hv", "tx"]);
    assert_eq!(names(Some("ak")).len(), 6, "no duplicate when it is already listed");
    assert_eq!(agg::net_items(&nets, Some("pr"), 6).last().unwrap(), &("pr".to_string(), 64));
    assert_eq!(agg::net_items(&nets[..1], Some("nc"), 6), [("us".to_string(), 70), ("nc".to_string(), 0)], "kept with a zero count");
}

#[test]
fn selection_must_be_a_table_row() {
    let now = 100 * DAY_MS;
    let mut v = vec![q("a", now - HOUR_MS, 3.0), q("b", now - 2 * HOUR_MS, 5.0)];
    v[0].place = Some("The Geysers, CA".into());
    let all = agg::snapshot(&v, now, &Filters::default());
    assert!(agg::in_rows(&v, &all.rows, "a"));
    let hidden = agg::snapshot(&v, now, &Filters { search: "venezuela".into(), ..Default::default() });
    assert!(!agg::in_rows(&v, &hidden.rows, "a"), "a filtered-out event is not selectable");
    assert!(!agg::in_rows(&v, &all.rows, "nope"));
}

#[test]
fn scope_and_empty_text_name_the_active_filters() {
    let f = |min_mag: Option<f32>, net: Option<&str>, search: &str| Filters {
        min_mag,
        net: net.map(String::from),
        search: search.into(),
        ..Default::default()
    };
    assert_eq!(agg::scope_label(&f(None, None, "")), None);
    assert_eq!(agg::scope_label(&f(None, None, "   ")), None, "spaces are not a search");
    assert_eq!(agg::scope_label(&f(Some(4.5), Some("ak"), " cobb ")).unwrap(), "M4.5+ · AK · \"COBB\"");
    assert_eq!(agg::empty_hint(&f(None, None, "  ")), "No events in this period.");
    assert_eq!(agg::empty_hint(&f(None, None, " cobb ")), "Nothing matches \"COBB\". Press Esc to clear the search.");
    assert!(agg::empty_hint(&f(Some(6.0), None, "  ")).starts_with("No events for M6.0+."), "a blank search is not blamed");
    assert!(agg::empty_hint(&f(Some(6.0), None, "x")).contains("or change the magnitude or network filter"));
}

#[test]
fn baseline_mean_uses_the_days_really_covered() {
    let now = 100 * DAY_MS;
    // About 20 days of history at 10 a day, then 20 events in the last 24 h. Divided by 29
    // the mean would be 7.2 and the day would pass the 2x rule; over the real days it is 10.5.
    let mut v = Vec::new();
    for d in 1..=21 {
        for i in 0..10 {
            v.push(q(&format!("h{d}-{i}"), now - d * DAY_MS - i * 1000 - 1, 1.0));
        }
    }
    for i in 0..20 {
        v.push(q(&format!("t{i}"), now - i * 1000 - 1, 1.0));
    }
    let s = agg::snapshot(&v, now, &Filters::default());
    assert!(!s.attention.iter().any(|a| a.reason == Reason::AboveBaseline));
    assert_eq!(s.percentile_n, 20, "only fully covered days count as history");
    // Events come before network statements, whatever their age.
    for i in 20..45 {
        v.push(q(&format!("t{i}"), now - i * 1000 - 1, 1.0));
    }
    v.last_mut().unwrap().sig = 700;
    let s = agg::snapshot(&v, now, &Filters::default());
    let reasons: Vec<_> = s.attention.iter().map(|a| a.reason.clone()).collect();
    assert_eq!(reasons, [Reason::Significant, Reason::AboveBaseline]);
}

#[test]
fn last_notable_skips_events_without_a_magnitude() {
    let now = 100 * DAY_MS;
    let mut a = q("new", now - 40 * DAY_MS, 5.0);
    a.sig = 700;
    a.mag = None;
    let mut b = q("older", now - 41 * DAY_MS, 6.5);
    b.sig = 700;
    let mut v = vec![a, b];
    v.sort_by_key(|q| std::cmp::Reverse(q.time_ms));
    let s = agg::snapshot(&v, now, &Filters::default());
    assert_eq!(s.last_notable.unwrap().mag, 6.5);
}

#[test]
fn one_malformed_feature_does_not_reject_the_feed() {
    let body = br#"{"features":[
        {"id":"bad1","properties":null,"geometry":{"coordinates":[1,2,3]}},
        {"id":"bad2","geometry":{"coordinates":[1,2,3]}},
        {"id":"bad3","properties":{"time":1.5},"geometry":{"coordinates":[1,2,3]}},
        {"id":"bad4","properties":{"time":10},"geometry":{}},
        {"id":"bad5","properties":{"time":10},"geometry":{"coordinates":null}},
        {"id":"ok","properties":{"time":20},"geometry":{"coordinates":[1,2,3]}}
    ]}"#;
    let feed = parse_feed(body).expect("the body is still a feed");
    assert_eq!(feed.quakes.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["ok"]);
}

#[test]
fn coverage_start_tracks_holes_between_fetches() {
    let now = 100 * DAY_MS;
    // Nothing loaded before: the run starts at the edge of the fetched feed.
    assert_eq!(agg::coverage_start(None, None, now, DAY_MS), Some(now - DAY_MS));
    // The last good data is inside the fetched window: the runs join.
    assert_eq!(agg::coverage_start(None, Some(now - 60_000), now, HOUR_MS), None);
    assert_eq!(agg::coverage_start(Some(now - DAY_MS), Some(now - 60_000), now, HOUR_MS), Some(now - DAY_MS));
    // Five hours without a poll, then the hourly feed alone: a hole.
    assert_eq!(agg::coverage_start(None, Some(now - 5 * HOUR_MS), now, HOUR_MS), Some(now - HOUR_MS));
    // A stale cache from ten days ago, then the day feed.
    assert_eq!(agg::coverage_start(None, Some(now - 10 * DAY_MS), now, DAY_MS), Some(now - DAY_MS));
}

#[test]
fn data_behind_a_hole_is_not_a_loaded_prior_period() {
    let now = 100 * DAY_MS;
    // A ten-day-old cache plus today's events: nothing between 10 days and 24 h ago.
    let v = vec![q("new", now - HOUR_MS, 5.0), q("old", now - 10 * DAY_MS, 5.0), q("older", now - 40 * DAY_MS, 5.0)];
    let trusted = agg::snapshot(&v, now, &Filters::default());
    assert!(trusted.kpis.prev_loaded, "without coverage information the oldest event decides");
    let holed = agg::snapshot_covered(&v, now, &Filters::default(), Some(now - DAY_MS));
    assert!(!holed.kpis.prev_loaded);
    assert_eq!(holed.kpis.m45_prev, None);
    assert_eq!(holed.percentile, None, "no baseline history behind a hole");
    let week = agg::snapshot_covered(&v, now, &Filters { period: Period::Week, ..Default::default() }, Some(now - DAY_MS));
    assert!(week.partial);
}

#[test]
fn events_dated_after_now_do_not_wrap_the_day_count() {
    let now = 100 * DAY_MS;
    let v = vec![q("future", now + 3 * DAY_MS, 5.0)];
    let s = agg::snapshot(&v, now, &Filters::default());
    assert_eq!(s.percentile, None);
    assert!(s.percentile_n <= 29);
}

#[test]
fn cache_store_leaves_no_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    cache::store(dir.path(), FeedKind::Hour, b"one").unwrap();
    cache::store(dir.path(), FeedKind::Hour, b"two").unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["all_hour.geojson"]);
    assert_eq!(cache::load(dir.path(), FeedKind::Hour).unwrap().0, b"two");
}

#[test]
fn parses_the_alternate_id_list() {
    let body = br#"{"features":[
        {"id":"us2","properties":{"time":20,"ids":",ci1,us2,"},"geometry":{"coordinates":[1,2,3]}},
        {"id":"nc3","properties":{"time":10},"geometry":{"coordinates":[1,2,3]}}
    ]}"#;
    let quakes = parse_feed(body).unwrap().quakes;
    assert_eq!(quakes[0].ids, ["ci1", "us2"]);
    assert_eq!(quakes[1].ids, ["nc3"], "an event always lists its own id");
}

#[test]
fn merge_joins_an_event_whose_preferred_id_changed() {
    // The 30-day body still has the event as "ci1". The hourly feed now calls it "us2".
    let month = vec![q("ci1", 100, 4.0), q("other", 50, 1.0)];
    let mut renamed = q("us2", 100, 4.3);
    renamed.ids = vec!["ci1".into(), "us2".into()];
    renamed.updated_ms = 200;
    let out = merge(&month, std::slice::from_ref(&renamed));
    assert_eq!(out.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["us2", "other"]);
    assert_eq!(out[0].mag, Some(4.3));
    // The other way round: the fresh 30-day body has the new id, the hourly copy is the old one.
    let out = merge(std::slice::from_ref(&renamed), &[q("ci1", 100, 4.0)]);
    assert_eq!(out.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["us2"], "the newer record wins, even from the base");
}

#[test]
fn merge_keeps_the_most_recently_updated_record() {
    let mut fresh = q("a", 100, 5.0);
    fresh.updated_ms = 300;
    let mut stale = q("a", 100, 4.0);
    stale.updated_ms = 200;
    assert_eq!(merge(std::slice::from_ref(&fresh), std::slice::from_ref(&stale))[0].mag, Some(5.0), "a stale overlay does not win");
    assert_eq!(merge(std::slice::from_ref(&stale), std::slice::from_ref(&fresh))[0].mag, Some(5.0));
    // Same update time: the overlay wins, as before.
    assert_eq!(merge(&[q("a", 100, 1.0)], &[q("a", 100, 2.0)])[0].mag, Some(2.0));
    // Distinct events are never joined.
    assert_eq!(merge(&[q("a", 1, 1.0)], &[q("b", 2, 1.0)]).len(), 2);
}

use gpui_kit::*;
use tremor::agg::{self, Filters};
use tremor::data::model::parse_feed;
use tremor::data::{cache, feed};
use tremor::{theme, ui::Dashboard};

/// `tremor --dump`: print the headline numbers without opening a window.
fn dump() -> anyhow::Result<()> {
    let body = match std::env::var("TREMOR_FIXTURE") {
        Ok(path) => std::fs::read(path)?,
        Err(_) => feed::fetch(feed::FeedKind::Day)?,
    };
    let quakes = parse_feed(&body)?.quakes;
    let now = if std::env::var("TREMOR_FIXTURE").is_ok() { quakes.first().map(|q| q.time_ms).unwrap_or(0) } else { cache::now_ms() };
    let s = agg::snapshot(&quakes, now, &Filters::default());
    println!("events {}  m4.5+ {}  significant {}", s.kpis.located, s.kpis.m45, s.kpis.significant);
    if let Some(l) = &s.kpis.largest {
        println!("largest M{:.1} {} ({} ago)", l.mag, l.place, agg::age_label(now, l.time_ms));
    }
    for a in &s.attention {
        println!("attention [{}] {} - {}", a.reason.chip(), a.title, a.detail);
    }
    Ok(())
}

fn main() {
    if std::env::args().any(|a| a == "--dump") {
        if let Err(e) = dump() {
            eprintln!("tremor: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        theme::load_fonts(cx);
        tremor::ui::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1440.0), px(920.0)), cx);
        let opts = WindowOptions {
            app_id: Some("tremor".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(1180.0), px(760.0))),
            titlebar: Some(TitlebarOptions { title: Some("Tremor".into()), ..Default::default() }),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |window, cx| cx.new(|cx| Dashboard::new(window, cx))).expect("failed to open window");
    });
}

//! The dashboard view: sidebar, top bar, KPI row, chart row, table and attention panel.
//!
//! The three questions this screen answers, in the order the eye should meet them:
//! 1. The decision: "does any recent earthquake need a closer look right now?"
//! 2. The first number: how many events need attention (USGS significance 600 or more, a
//!    PAGER alert above green, 100 or more felt reports, or a network far above its own
//!    daily mean). It is the first KPI card; the panel at the bottom right lists them.
//! 3. What it replaces: reading the USGS "latest earthquakes" list and map by hand.

use crate::agg::{self, Filters, MAG_FLOORS, Period, Snapshot};
use crate::data::feed::FeedKind;
use crate::data::model::{Quake, merge, parse_feed};
use crate::data::{cache, feed};
use crate::theme::*;
use crate::viz::paint::{self, Probe, Sprite};
use crate::viz::raster;
use crate::viz::raster::MapEvent;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRESH_MS: i64 = 3 * 60_000;
/// A gap between good polls longer than this cannot be filled by the hourly feed.
const HOLE_MS: i64 = 50 * 60_000;

gpui_kit::actions!(
    tremor,
    [PeriodDay, PeriodWeek, PeriodMonth, Refresh, ToggleTheme, FocusSearch, SelectPrev, SelectNext, OpenSelected, OpenMenu, Cancel]
);

const KEY_CTX: &str = "Dashboard";

/// Register the dashboard shortcuts. Call once, after `gpui_kit::init`.
pub fn bind_keys(cx: &mut App) {
    // "!Input" keeps these keys typing text while the search field has focus.
    let nav = Some("Dashboard && !Input");
    cx.bind_keys([
        KeyBinding::new("1", PeriodDay, nav),
        KeyBinding::new("2", PeriodWeek, nav),
        KeyBinding::new("3", PeriodMonth, nav),
        KeyBinding::new("r", Refresh, nav),
        KeyBinding::new("t", ToggleTheme, nav),
        KeyBinding::new("/", FocusSearch, nav),
        KeyBinding::new("up", SelectPrev, nav),
        KeyBinding::new("k", SelectPrev, nav),
        KeyBinding::new("down", SelectNext, nav),
        KeyBinding::new("j", SelectNext, nav),
        KeyBinding::new("enter", OpenSelected, nav),
        KeyBinding::new("m", OpenMenu, nav),
        // No "!Input": the search field lets Escape propagate, so this also runs from inside it.
        KeyBinding::new("escape", Cancel, Some(KEY_CTX)),
    ]);
}

pub struct Dashboard {
    t: Tokens,
    quakes: Arc<Vec<Quake>>,
    last_hour: Vec<Quake>,
    snap: Arc<Snapshot>,
    map_events: Arc<Vec<MapEvent>>,
    filters: Filters,
    generation: u64,
    last_ok_ms: Option<i64>,
    cache_ms: Option<i64>,
    last_error: Option<String>,
    /// The last Hour/Day poll failed; the last Month fetch failed.
    poll_failed: bool,
    month_failed: bool,
    /// A manual refresh is in flight.
    refreshing: bool,
    /// Start of the unbroken run of loaded data; `None` = as far back as the events go.
    covered_from: Option<i64>,
    loading: bool,
    fixture: bool,
    /// Set when the rendered controls may have changed; the next frame then checks that
    /// keyboard focus still points at something on screen.
    focus_check: bool,
    /// Narrow window: the table drops its least important columns.
    compact: bool,
    /// Below the minimum width (a tiling window manager can force this): keep the place column.
    narrow: bool,
    /// Height of the chart row; it shrinks with the window so the bottom band keeps room.
    chart_h: f32,
    selected: Option<String>,
    map_sprite: Sprite,
    area_sprite: Sprite,
    /// Open row menu: event id and the window point it hangs from.
    menu: Option<(String, Point<Pixels>)>,
    /// Menu item under the keyboard cursor, if the keyboard is driving the menu.
    menu_ix: Option<usize>,
    /// Bottom-right corner of the selected row's "···" button in the last painted frame.
    menu_anchor: std::rc::Rc<std::cell::Cell<Option<Point<Pixels>>>>,
    /// The menu that an outside press just closed, so a click on its own "···" does not reopen it.
    menu_closed: Option<(String, Instant)>,
    /// Hovered bucket of the event-rate chart and of the M4.5+ bars.
    hover_rate: Option<usize>,
    hover_bar: Option<usize>,
    rate_probe: Probe,
    bar_probe: Probe,
    search: Entity<InputState>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

type Fetched = Result<(FeedKind, Vec<Quake>), (FeedKind, String)>;

fn fetch_and_cache(kind: FeedKind, dir: PathBuf) -> Fetched {
    let body = feed::fetch(kind).map_err(|e| (kind, format!("{e:#}")))?;
    let parsed = parse_feed(&body).map_err(|e| (kind, format!("{e:#}")))?;
    if let Err(e) = cache::store(&dir, kind, &body) {
        log::warn!("cache write failed: {e:#}");
    }
    Ok((kind, parsed.quakes))
}

fn load_cache(dir: PathBuf) -> Option<(Vec<Quake>, i64)> {
    let mut bodies: Vec<(i64, Vec<Quake>)> = Vec::new();
    for kind in [FeedKind::Month, FeedKind::Day, FeedKind::Hour] {
        if let Some((body, written)) = cache::load(&dir, kind)
            && let Ok(parsed) = parse_feed(&body)
        {
            bodies.push((written, parsed.quakes));
        }
    }
    // Oldest file first, so the newest copy of an event wins whichever feed it came from.
    bodies.sort_by_key(|b| b.0);
    let as_of = bodies.last().map(|b| b.0)?;
    let all = bodies.iter().fold(Vec::new(), |all, (_, quakes)| merge(&all, quakes));
    (!all.is_empty()).then_some((all, as_of))
}

impl Dashboard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("SEARCH PLACE"));
        let sub = cx.subscribe_in(&search, window, |this: &mut Self, input, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                if this.filters.search != text {
                    this.set_filters(|f| f.search = text, cx);
                }
            }
            // Enter keeps the search and hands the keys back to the table.
            InputEvent::PressEnter { .. } => this.focus.focus(window, cx),
            _ => {}
        });
        // Root focus, so the shortcuts work before the first click.
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            t: Tokens::dark(),
            quakes: Arc::new(Vec::new()),
            last_hour: Vec::new(),
            snap: Arc::new(Snapshot::default()),
            map_events: Arc::new(Vec::new()),
            filters: Filters::default(),
            generation: 0,
            last_ok_ms: None,
            cache_ms: None,
            last_error: None,
            poll_failed: false,
            month_failed: false,
            refreshing: false,
            covered_from: None,
            loading: true,
            fixture: false,
            focus_check: false,
            compact: false,
            narrow: false,
            chart_h: 336.0,
            selected: None,
            map_sprite: Sprite::default(),
            area_sprite: Sprite::default(),
            menu: None,
            menu_ix: None,
            menu_anchor: Default::default(),
            menu_closed: None,
            hover_rate: None,
            hover_bar: None,
            rate_probe: Probe::default(),
            bar_probe: Probe::default(),
            search,
            focus,
            scroll: UniformListScrollHandle::new(),
            _subs: vec![sub],
        };
        if std::env::var("TREMOR_THEME").as_deref() == Ok("light") {
            this.t = Tokens::light();
        }
        this.sync_input_theme(cx);
        if let Ok(path) = std::env::var("TREMOR_FIXTURE") {
            this.fixture = true;
            this.loading = false;
            match std::fs::read(&path).map_err(anyhow::Error::from).and_then(|b| parse_feed(&b)) {
                Ok(parsed) => this.quakes = Arc::new(parsed.quakes),
                Err(e) => this.last_error = Some(format!("{path}: {e:#}")),
            }
            this.recompute();
        } else {
            this.start_polling(cx);
        }
        this
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        let dir = cache::default_dir();
        cx.spawn(async move |this, cx| {
            let cached = cx.background_spawn({
                let dir = dir.clone();
                async move { load_cache(dir) }
            });
            if let Some((quakes, as_of)) = cached.await {
                let _ = this.update(cx, |d, cx| {
                    d.quakes = Arc::new(quakes);
                    d.cache_ms = Some(as_of);
                    d.recompute();
                    cx.notify();
                });
            }
            let mut tick: u64 = 0;
            loop {
                // A failed 30-day fetch is tried again on the next tick, not 20 minutes later.
                // So is a wake from suspend: the hourly feed alone would leave a hole.
                let retry_month =
                    this.update(cx, |d, _| d.month_failed || d.last_ok_ms.is_some_and(|t| cache::now_ms() - t > HOLE_MS)).unwrap_or(false);
                let kinds: &[FeedKind] = match tick {
                    // Hour first, so the 30-day body is merged with the newest events.
                    0 => &[FeedKind::Hour, FeedKind::Day, FeedKind::Month],
                    t if t % 20 == 0 || retry_month => &[FeedKind::Hour, FeedKind::Month],
                    _ => &[FeedKind::Hour],
                };
                for &kind in kinds {
                    let dir = dir.clone();
                    let res = cx.background_spawn(async move { fetch_and_cache(kind, dir) }).await;
                    if this.update(cx, |d, cx| d.apply(res, cx)).is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(Duration::from_secs(60)).await;
                tick += 1;
            }
        })
        .detach();
        // The feed meter, the status text and the ages count time, so repaint between polls.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.fixture || self.refreshing {
            return;
        }
        self.refreshing = true;
        let dir = cache::default_dir();
        cx.spawn(async move |this, cx| {
            let res = cx.background_spawn(async move { fetch_and_cache(FeedKind::Month, dir) }).await;
            let _ = this.update(cx, |d, cx| d.apply(res, cx));
        })
        .detach();
    }

    fn apply(&mut self, res: Fetched, cx: &mut Context<Self>) {
        // The 30-day feed is the last fetch of the first tick and the only one of a refresh.
        // An earlier failure must not show "unavailable" while it is still on its way.
        if matches!(res, Err((FeedKind::Month, _))) {
            self.loading = false;
        }
        if matches!(res, Ok((FeedKind::Month, _)) | Err((FeedKind::Month, _))) {
            self.refreshing = false;
        }
        match res {
            Ok((kind, quakes)) => {
                self.quakes = Arc::new(match kind {
                    FeedKind::Month => merge(&quakes, &self.last_hour),
                    _ => merge(&self.quakes, &quakes),
                });
                if kind == FeedKind::Hour {
                    self.last_hour = quakes;
                }
                let now = cache::now_ms();
                self.covered_from = match kind {
                    FeedKind::Month => None,
                    FeedKind::Day => agg::coverage_start(self.covered_from, self.last_ok_ms.or(self.cache_ms), now, agg::DAY_MS),
                    FeedKind::Hour => agg::coverage_start(self.covered_from, self.last_ok_ms.or(self.cache_ms), now, agg::HOUR_MS),
                };
                self.loading = false;
                self.last_ok_ms = Some(now);
                self.last_error = None;
                match kind {
                    FeedKind::Month => self.month_failed = false,
                    _ => self.poll_failed = false,
                }
            }
            Err((kind, e)) => {
                log::warn!("feed error: {e}");
                self.last_error = Some(e);
                match kind {
                    FeedKind::Month => self.month_failed = true,
                    _ => self.poll_failed = true,
                }
            }
        }
        self.recompute();
        // A poll keeps the hover readouts (the buckets do not move) and keeps an open menu
        // for as long as its event is still in the table.
        if self.menu.as_ref().is_some_and(|(id, _)| !agg::in_rows(&self.quakes, &self.snap.rows, id)) {
            self.menu = None;
        }
        cx.notify();
    }

    /// "Now" for the age texts. Period windows follow `anchor_ms`, but "5m ago" must be
    /// true by the clock even when the data is stale or from the cache.
    fn clock_ms(&self) -> i64 {
        if self.fixture { self.snap.now_ms } else { cache::now_ms() }
    }

    fn is_live(&self) -> bool {
        self.last_ok_ms.is_some_and(|t| cache::now_ms() - t < FRESH_MS)
    }

    /// Periods are anchored to "now" while live, and to the data's own age otherwise.
    fn anchor_ms(&self) -> i64 {
        if self.fixture {
            return self.quakes.first().map(|q| q.time_ms).unwrap_or(0);
        }
        if self.is_live() {
            return cache::now_ms();
        }
        self.last_ok_ms.or(self.cache_ms).unwrap_or_else(cache::now_ms)
    }

    fn recompute(&mut self) {
        let snap = agg::snapshot_covered(&self.quakes, self.anchor_ms(), &self.filters, self.covered_from);
        self.map_events = Arc::new(snap.map.iter().map(|p| MapEvent { lon: p.lon, lat: p.lat, mag: p.mag, age: p.age }).collect());
        self.snap = Arc::new(snap);
        self.generation += 1;
        // A selection that left the table would still mark the map and fill the readout.
        if self.selected.as_ref().is_some_and(|id| !agg::in_rows(&self.quakes, &self.snap.rows, id)) {
            self.selected = None;
        }
        self.focus_check = true;
    }

    fn set_filters(&mut self, f: impl FnOnce(&mut Filters), cx: &mut Context<Self>) {
        f(&mut self.filters);
        self.recompute();
        // Rows and buckets moved under an open menu or a hover readout.
        self.menu = None;
        self.hover_rate = None;
        self.hover_bar = None;
        cx.notify();
    }

    /// A mouse click leaves focus on the clicked control. Hand it back to the root, so
    /// Enter opens the selected row and does not press the control again. A control
    /// reached with Tab keeps focus.
    fn release_focus(&self, ev: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !ev.is_keyboard() {
            self.focus.focus(window, cx);
        }
    }

    /// The search field takes its caret, placeholder and selection colours from the
    /// gpui-component theme, not from `Tokens`. Keep them in step.
    fn sync_input_theme(&self, cx: &mut Context<Self>) {
        let t = self.t;
        Theme::update(cx, |th| {
            th.caret = hex(t.accent);
            th.muted_foreground = hex(t.faint);
            th.foreground = hex(t.text);
            th.selection = hexa((t.accent << 8) | 0x40);
        });
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.t = if self.t.dark { Tokens::light() } else { Tokens::dark() };
        self.generation += 1;
        self.sync_input_theme(cx);
        cx.notify();
    }

    /// Move the table selection by `step` rows and keep it in view.
    fn select_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let rows = &self.snap.rows;
        if rows.is_empty() {
            return;
        }
        let current = self.selected.as_deref().and_then(|sel| rows.iter().position(|&qi| self.quakes.get(qi).is_some_and(|q| q.id == sel)));
        let ix = match current {
            Some(ix) => ix.saturating_add_signed(step).min(rows.len() - 1),
            None => 0,
        };
        self.selected = self.quakes.get(rows[ix]).map(|q| q.id.clone());
        // The menu hangs from a window point; the list is about to move under it.
        self.menu = None;
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn open_selected(&self, cx: &mut Context<Self>) {
        let url = self
            .selected
            .as_deref()
            .and_then(|sel| self.snap.rows.iter().filter_map(|&qi| self.quakes.get(qi)).find(|q| q.id == sel).and_then(|q| q.url.clone()));
        if let Some(url) = url {
            cx.open_url(&url);
        }
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // set_value emits no Change event, so update the filter here.
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        if !self.filters.search.is_empty() {
            self.set_filters(|f| f.search.clear(), cx);
        }
    }

    /// Escape: close an open row menu. In the search field, clear it and leave it. Else drop the selection, then the search.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        // In the search field: clear it. Elsewhere: drop the selection, or the search if there is none.
        if self.search.read(cx).focus_handle(cx).is_focused(window) || self.selected.take().is_none() {
            self.clear_search(window, cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn quake(&self, id: &str) -> Option<&Quake> {
        self.quakes.iter().find(|q| q.id == id)
    }

    fn selected_quake(&self) -> Option<&Quake> {
        self.selected.as_deref().and_then(|id| self.quake(id))
    }

    /// The "···" button of a row: open its menu, or close it when it is the one already open.
    fn toggle_menu(&mut self, id: String, at: Point<Pixels>, cx: &mut Context<Self>) {
        let just_closed = self.menu_closed.take().is_some_and(|(closed, when)| closed == id && when.elapsed() < Duration::from_millis(500));
        let open_here = self.menu.as_ref().is_some_and(|(open, _)| *open == id);
        self.menu = if just_closed || open_here { None } else { Some((id, at)) };
        self.menu_ix = None;
        cx.notify();
    }

    /// "m": open the menu of the selected row from the keyboard. If the row is scrolled out
    /// of view there is no button to hang the menu from, so bring it back and try again.
    fn open_menu_kbd(&mut self, tries: u8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else { return };
        let rows = &self.snap.rows;
        let Some(ix) = rows.iter().position(|&qi| self.quakes.get(qi).is_some_and(|q| q.id == id)) else { return };
        if let Some(at) = self.menu_anchor.get() {
            self.menu = Some((id, at));
            self.menu_ix = Some(0);
            if !self.menu_enabled(0) {
                self.menu_step(1, cx);
            }
        } else if tries > 0 {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.on_next_frame(window, move |d, window, cx| d.open_menu_kbd(tries - 1, window, cx));
        }
        cx.notify();
    }

    const MENU_ITEMS: usize = 3;

    fn menu_enabled(&self, ix: usize) -> bool {
        let has_url = self.menu.as_ref().and_then(|(id, _)| self.quake(id)).is_some_and(|q| q.url.is_some());
        ix != 0 || has_url
    }

    /// Move the keyboard cursor in the open menu, skipping disabled items and wrapping.
    fn menu_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let n = Self::MENU_ITEMS as isize;
        let mut ix = match self.menu_ix {
            Some(ix) => ix as isize,
            None if step > 0 => -1,
            None => n,
        };
        for _ in 0..n {
            ix = (ix + step).rem_euclid(n);
            if self.menu_enabled(ix as usize) {
                self.menu_ix = Some(ix as usize);
                break;
            }
        }
        cx.notify();
    }

    /// Run a menu item and close the menu.
    fn menu_activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((id, _)) = self.menu.clone() else { return };
        let Some(q) = self.quake(&id) else { return };
        match ix {
            0 => match &q.url {
                Some(url) => cx.open_url(url),
                None => return,
            },
            1 => cx.write_to_clipboard(ClipboardItem::new_string(agg::coord_text(q.lat, q.lon))),
            _ => self.selected = Some(id),
        }
        self.menu = None;
        self.menu_ix = None;
        cx.notify();
    }

    fn menu_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.t;
        let (id, pos) = self.menu.clone()?;
        let q = self.quake(&id)?;
        let has_url = q.url.is_some();
        let cursor = self.menu_ix;
        let item = |ix: usize, key: &'static str, text: &'static str, enabled: bool| {
            div()
                .id(key)
                .flex()
                .flex_none()
                .items_center()
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(R_CHIP))
                .child(label(text, if enabled { t.text } else { t.faint }))
                .when(cursor == Some(ix), |d| d.bg(hex(t.dot_empty)))
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(hex(t.dot_empty))))
                .on_click(cx.listener(move |d, _, _, cx| d.menu_activate(ix, cx)))
        };
        let menu = div()
            .id("row-menu")
            .occlude()
            .flex()
            .flex_col()
            .w(px(168.0))
            .p(px(4.0))
            .bg(hex(t.surface_hi))
            .rounded(px(R_CONTROL))
            .border_1()
            .border_color(hex(t.border_card))
            .shadow(vec![BoxShadow::new(px(0.0), px(6.0), hexa(t.shadow)).blur_radius(px(18.0))])
            .on_mouse_down_out(cx.listener(|d, _: &MouseDownEvent, _, cx| {
                if let Some((id, _)) = d.menu.take() {
                    d.menu_closed = Some((id, Instant::now()));
                    cx.notify();
                }
            }))
            .child(item(0, "menu-open", "Open USGS page", has_url))
            .child(item(1, "menu-copy", "Copy coordinates", true))
            .child(item(2, "menu-map", "Show on map", true));
        Some(deferred(anchored().position(pos).anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(1))
    }

    fn sprite_key(&self) -> u64 {
        self.generation * 2 + self.t.dark as u64
    }

    fn status(&self) -> (String, u32) {
        let t = self.t;
        if self.fixture {
            return ("FIXTURE".into(), t.muted);
        }
        if self.is_live() {
            return if self.month_failed {
                ("LIVE · 30D FEED FAILED".into(), t.warning)
            } else if self.poll_failed {
                ("LIVE · RETRYING".into(), t.warning)
            } else {
                ("LIVE".into(), t.positive)
            };
        }
        let now = cache::now_ms();
        match (self.last_ok_ms, self.cache_ms) {
            (Some(ok), _) => (format!("STALE {}", agg::age_label(now, ok).to_uppercase()), t.warning),
            (None, Some(c)) if !self.loading => (format!("OFFLINE · CACHED {}", agg::age_label(now, c).to_uppercase()), t.warning),
            (None, Some(c)) => (format!("CONNECTING · CACHED {}", agg::age_label(now, c).to_uppercase()), t.muted),
            (None, None) if self.loading => ("CONNECTING".into(), t.muted),
            _ => ("OFFLINE".into(), t.warning),
        }
    }
}

// ---------- small building blocks ----------

/// Uppercase mono label with letter spacing. GPUI text has no tracking, so each glyph
/// is its own flex item with a fixed gap.
fn label(text: impl AsRef<str>, color: u32) -> Div {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .gap(px(TRACKING))
        .font_family(MONO)
        .text_size(px(T_LABEL))
        .line_height(px(12.0))
        .text_color(hex(color))
        .children(
            text.as_ref()
                .to_uppercase()
                .chars()
                .map(|c| if c == ' ' { div().w(px(TRACKING_SPACE)) } else { div().child(SharedString::from(c.to_string())) }),
        )
}

fn mono(text: impl Into<SharedString>, color: u32) -> Div {
    div().font_family(MONO).font_features(tnum()).text_size(px(T_MONO)).line_height(px(16.0)).text_color(hex(color)).child(text.into())
}

fn card(t: Tokens) -> Div {
    div()
        .bg(hex(t.surface))
        .rounded(px(R_CARD))
        .border_1()
        .border_color(hex(t.border_card))
        .shadow(vec![
            BoxShadow::new(px(0.0), px(6.0), hexa(t.shadow)).blur_radius(px(18.0)),
            BoxShadow::new(px(0.0), px(1.0), hexa(t.highlight)).inset(),
        ])
        .overflow_hidden()
}

fn pill(text: &str, color: u32, t: Tokens) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .h(px(18.0))
        .px(px(8.0))
        .rounded(px(R_CHIP))
        .bg(hexa((color << 8) | t.pill_alpha))
        .child(div().size(px(5.0)).rounded(px(1.0)).bg(hex(color)))
        .child(label(text, color))
}

/// Plain tooltip in the app's own tokens: the full text of something that is cut short.
struct Tip {
    text: SharedString,
    t: Tokens,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        // The tooltip sits at the pointer; the margin keeps it clear of the cursor.
        div().pt(px(14.0)).pl(px(6.0)).child(
            div()
                .max_w(px(420.0))
                .px(px(8.0))
                .py(px(4.0))
                .bg(hex(t.surface_hi))
                .rounded(px(R_CHIP))
                .border_1()
                .border_color(hex(t.border_card))
                .child(mono(self.text.clone(), t.text)),
        )
    }
}

/// Show `text` in a tooltip when the pointer rests on `d`.
fn with_tip(d: Stateful<Div>, text: impl Into<SharedString>, t: Tokens) -> Stateful<Div> {
    let text: SharedString = text.into();
    d.tooltip(move |_, cx| cx.new(|_| Tip { text: text.clone(), t }).into())
}

/// Tab stop with a 1px accent ring on keyboard focus. The border is always there
/// (transparent), so the ring does not move the layout.
fn tab_stop(d: Stateful<Div>, t: Tokens) -> Stateful<Div> {
    d.tab_index(0).border_1().border_color(transparent_black()).focus_visible(|s| s.border_color(hex(t.accent)))
}

fn fmt_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Dashboard {
    // ---------- sidebar ----------

    fn nav_item(&self, id: impl Into<ElementId>, text: &str, count: usize, active: bool) -> Stateful<Div> {
        let t = self.t;
        tab_stop(div().id(id), t)
            .flex()
            .items_center()
            .justify_between()
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(R_CONTROL))
            .cursor_pointer()
            .when(active, |d| d.bg(hex(t.surface_hi)))
            .hover(|d| d.bg(hex(t.surface_hi)))
            .child(
                div()
                    .font_family(SANS)
                    .text_size(px(T_BODY))
                    .text_color(hex(if active { t.text } else { t.muted }))
                    .child(SharedString::from(text.to_string())),
            )
            .child(
                div()
                    .px(px(6.0))
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .rounded(px(R_CHIP))
                    .bg(hex(t.recessed))
                    .child(mono(fmt_count(count), t.muted).text_size(px(T_LABEL))),
            )
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let s = &self.snap;
        let names = ["All magnitudes", "M2.5 and above", "M4.5 and above", "M6 and above"];
        let mut mags = div().flex().flex_col().gap(px(2.0));
        for (i, floor) in MAG_FLOORS.iter().enumerate() {
            let floor = *floor;
            mags = mags.child(self.nav_item(("mag", i), names[i], s.mag_counts[i], self.filters.min_mag == floor).on_click(cx.listener(
                move |d, ev, window, cx| {
                    d.release_focus(ev, window, cx);
                    d.set_filters(|f| f.min_mag = floor, cx)
                },
            )));
        }
        let mut nets = div().flex().flex_col().gap(px(2.0)).child(
            self.nav_item("net-all", "All networks", s.net_total, self.filters.net.is_none()).on_click(cx.listener(|d, ev, window, cx| {
                d.release_focus(ev, window, cx);
                d.set_filters(|f| f.net = None, cx)
            })),
        );
        // Keyed by name, so keyboard focus stays on the same network when the list reorders.
        for (net, count) in agg::net_items(&s.nets, self.filters.net.as_deref(), 6) {
            let name = net.clone();
            let id = ElementId::Name(format!("net-{net}").into());
            nets = nets.child(self.nav_item(id, &net.to_uppercase(), count, self.filters.net.as_ref() == Some(&net)).on_click(
                cx.listener(move |d, ev, window, cx| {
                    d.release_focus(ev, window, cx);
                    let name = name.clone();
                    d.set_filters(|f| f.net = Some(name), cx)
                }),
            ));
        }
        let age_s = self.last_ok_ms.map(|ok| ((cache::now_ms() - ok) / 1000).clamp(0, 60) as usize);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(208.0))
            .h_full()
            .p(px(12.0))
            .gap(px(20.0))
            .border_r_1()
            .border_color(hex(t.divider))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(28.0))
                    .px(px(8.0))
                    .child(div().size(px(10.0)).rounded(px(2.0)).bg(hex(t.text)))
                    .child(
                        div()
                            .font_family(SANS)
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(T_LOGO))
                            .text_color(hex(t.text))
                            .child("Tremor"),
                    ),
            )
            .child(div().flex().flex_col().gap(px(8.0)).child(label("Magnitude", t.muted).px(px(8.0))).child(mags))
            .child(div().flex().flex_col().gap(px(8.0)).child(label("Network", t.muted).px(px(8.0))).child(nets))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .child(label("/ Search · 1 2 3 Period", t.faint))
                    .child(label("R Refresh · T Theme", t.faint))
                    .child(label("↑↓ Select · ↵ Open", t.faint))
                    .child(label("M Row menu", t.faint)),
            )
            // The feed state itself is the pill in the top bar. A fixture has no polls to count.
            .when(!self.fixture, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex(t.recessed))
                        .child(label("Feed · seconds since poll", t.muted))
                        .child(paint::meter(age_s.map(|a| 40 * a / 60).unwrap_or(0), 40, hex(t.dot), t)),
                )
            })
    }

    // ---------- top bar ----------

    fn search_field(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_none()
            .items_center()
            .w(px(220.0))
            .h(px(26.0))
            .rounded(px(R_CONTROL))
            .bg(hex(t.recessed))
            .border_1()
            .border_color(hex(if focused { t.accent } else { t.border_card }))
            .child(Input::new(&self.search).small().appearance(false).font_family(MONO).text_size(px(T_MONO)).text_color(hex(t.text)))
    }

    fn topbar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let mut seg = div().flex().p(px(2.0)).gap(px(2.0)).rounded(px(R_CONTROL)).bg(hex(t.recessed));
        for (i, p) in [Period::Day, Period::Week, Period::Month].into_iter().enumerate() {
            let active = self.filters.period == p;
            seg = seg.child(
                tab_stop(div().id(("period", i)), t)
                    .flex()
                    .items_center()
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded(px(R_CHIP))
                    .cursor_pointer()
                    .when(active, |d| d.bg(hex(t.surface_hi)))
                    .child(label(p.label(), if active { t.text } else { t.muted }))
                    .on_click(cx.listener(move |d, ev, window, cx| {
                        d.release_focus(ev, window, cx);
                        d.set_filters(|f| f.period = p, cx)
                    })),
            );
        }
        let (status, status_color) = self.status();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(48.0))
            .px(px(16.0))
            .border_b_1()
            .border_color(hex(t.divider))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .when(!self.narrow, |d| {
                        d.child(label("USGS", t.muted))
                            .child(label("/", t.faint))
                            .child(label("Earthquakes", t.muted))
                            .child(label("/", t.faint))
                    })
                    .child(label("Overview", t.text)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(self.search_field(window, cx))
                    .child(seg)
                    .child(pill(&status, status_color, t))
                    .child(
                        tab_stop(div().id("theme"), t)
                            .flex()
                            .items_center()
                            .h(px(26.0))
                            .px(px(8.0))
                            .rounded(px(R_CONTROL))
                            .cursor_pointer()
                            .hover(|d| d.bg(hex(t.surface_hi)))
                            .child(label(if t.dark { "Light" } else { "Dark" }, t.muted))
                            .on_click(cx.listener(|d, ev, window, cx| {
                                d.release_focus(ev, window, cx);
                                d.toggle_theme(cx)
                            })),
                    )
                    .child(
                        tab_stop(div().id("refresh"), t)
                            .flex()
                            .items_center()
                            .h(px(26.0))
                            .px(px(12.0))
                            .rounded(px(R_CONTROL))
                            .bg(hex(t.text))
                            .cursor_pointer()
                            .child(label("Refresh", t.bg))
                            .on_click(cx.listener(|d, ev, window, cx| {
                                d.release_focus(ev, window, cx);
                                d.refresh(cx)
                            })),
                    ),
            )
    }

    // ---------- KPI row ----------

    fn kpi(&self, name: &str, value: String, change: String, note: Option<String>, hot: bool, hatch: Option<f32>) -> Div {
        let t = self.t;
        card(t)
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .when_some(hatch, |d, sf| {
                d.child(div().absolute().top_0().right_0().size(px(36.0)).bg(pattern_slash(
                    hex(t.dot_empty),
                    (1.0 * sf).min(2.0),
                    (4.0 * sf).round(),
                )))
            })
            .child(label(name, t.muted))
            .child(
                div()
                    .font_family(SANS)
                    .font_weight(FontWeight::LIGHT)
                    .font_features(tnum())
                    .text_size(px(T_KPI))
                    .line_height(px(38.0))
                    .text_color(hex(if hot { t.accent_text } else { t.text }))
                    .child(SharedString::from(value)),
            )
            .child(label(change, t.muted))
            .when_some(note, |d, n| {
                let id = ElementId::Name(format!("kpi-note-{name}").into());
                d.child(with_tip(div().id(id).min_w(px(0.0)), n.clone(), t).child(mono(n, t.faint).truncate()))
            })
    }

    fn kpi_row(&self, window: &Window) -> Div {
        let s = &self.snap;
        let k = &s.kpis;
        let p = self.filters.period;
        let now = self.clock_ms();
        let vs = format!("vs prev {}", p.label());
        // Three different reasons for "no change to show"; say which one it is.
        let none = if !p.has_previous() {
            "No prior period in feed".to_string()
        } else if !k.prev_loaded {
            "Prior period not loaded".to_string()
        } else {
            format!("No events in prev {}", p.label())
        };
        let delta = |cur: usize, prev: Option<usize>| match agg::count_delta(cur, prev) {
            Some(d) => format!("{d} {vs}"),
            None => none.clone(),
        };
        let (largest, largest_change, largest_note) = match &k.largest {
            Some(l) => (
                format!("M {:.1}", l.mag),
                match k.largest_prev {
                    Some(prev) => format!("{:+.1} M {vs}", l.mag - prev),
                    None => none.clone(),
                },
                // Age first: it is the part that must survive when the place is cut short.
                Some(format!("{} ago · {}", agg::age_label(now, l.time_ms), l.place)),
            ),
            None => ("—".into(), none.clone(), Some("No located events in this period".into())),
        };
        // The delta compares events only; a network statement has no previous period.
        let events = s.attention.iter().filter(|a| a.quake_id.is_some()).count();
        let attention_note = match s.attention.first() {
            Some(a) if a.quake_id.is_some() => format!("{} ago · {}", agg::age_label(now, a.time_ms), a.title),
            Some(a) => format!("last 24h · {}", a.title),
            None => "Nothing above threshold".into(),
        };
        let located_note = match agg::scope_label(&self.filters) {
            Some(scope) => format!("{scope} · same filters as map"),
            None => "all magnitudes · all networks · US-dense".into(),
        };
        div()
            .flex()
            .flex_none()
            .gap(px(16.0))
            .child(self.kpi(
                "Needs attention",
                fmt_count(s.attention.len()),
                delta(events, k.notable_prev),
                Some(attention_note),
                !s.attention.is_empty(),
                None,
            ))
            .child(self.kpi("Largest", largest, largest_change, largest_note, false, Some(window.scale_factor())))
            .child(self.kpi("M4.5+", fmt_count(k.m45), delta(k.m45, k.m45_prev), Some("complete worldwide".into()), false, None))
            .child(self.kpi("Located events", fmt_count(k.located), delta(k.located, k.located_prev), Some(located_note), false, None))
    }

    // ---------- charts ----------

    /// `right` is the header's right-hand text and whether it is a live readout (brighter).
    fn chart_card(&self, title: String, right: Option<(String, bool)>) -> Div {
        let t = self.t;
        card(t).p(px(16.0)).flex().flex_col().gap(px(12.0)).child(
            div()
                .flex()
                .flex_none()
                .justify_between()
                .child(label(format!("[{title}]"), t.muted))
                .when_some(right, |d, (r, live)| d.child(label(r, if live { t.text } else { t.faint }))),
        )
    }

    fn chart_row(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let now = self.snap.now_ms;
        let (bucket_ms, n_buckets) = self.filters.period.buckets();
        let rate_right = match self.hover_rate.and_then(|i| self.snap.series.get(i).map(|c| (i, *c))) {
            Some((i, c)) => (agg::bucket_label(now, bucket_ms, n_buckets, i, c), true),
            None => (String::new(), false),
        };
        let bar_right = match self.hover_bar.and_then(|i| self.snap.m45_daily.get(i).map(|c| (i, *c))) {
            Some((i, c)) => (agg::bucket_label(now, agg::DAY_MS, self.snap.m45_daily.len(), i, c), true),
            None => ("last 24h in accent".to_string(), false),
        };
        let filtered = if agg::scope_label(&self.filters).is_some() { "filtered · " } else { "" };
        let sel = self.selected_quake();
        let on_map = |q: &Quake| (raster::MAP_LAT_BOTTOM..=raster::MAP_LAT_TOP).contains(&(q.lat as f32));
        let marker = sel.filter(|q| on_map(q)).map(|q| (q.lon as f32, q.lat as f32));
        let map_right = match sel {
            Some(q) => {
                let off = if on_map(q) { "" } else { " · off map" };
                (format!("{}{off}", agg::selection_readout(q, if self.compact { 24 } else { 44 })), true)
            }
            None => (
                format!(
                    "{filtered}{} {} · accent = M6+",
                    fmt_count(self.map_events.len()),
                    if self.map_events.len() == 1 { "event" } else { "events" }
                ),
                false,
            ),
        };
        let unit = raster::bar_unit(self.snap.m45_daily.iter().copied().max().unwrap_or(0));
        // Centred note over a chart that has nothing to draw.
        let empty = |text: &str| div().absolute().inset_0().flex().items_center().justify_center().child(label(text, t.muted));
        let (n_series, n_bars) = (self.snap.series.len(), self.snap.m45_daily.len());
        let (rate_probe, bar_probe) = (self.rate_probe.clone(), self.bar_probe.clone());
        let p = self.filters.period;
        let key = self.sprite_key();
        let peak = self.snap.series.iter().copied().max().unwrap_or(0);
        let bucket = match p {
            Period::Day => "per hour",
            Period::Week => "per 3 h",
            Period::Month => "per day",
        };
        let axis =
            |left: String, right: &str| div().flex().flex_none().justify_between().child(label(left, t.faint)).child(label(right, t.faint));
        div()
            .flex()
            .flex_none()
            .h(px(self.chart_h))
            .gap(px(16.0))
            .child(
                self.chart_card(
                    format!("Seismicity · {}{}", p.label(), if self.snap.partial { " · partial" } else { "" }),
                    Some(map_right),
                )
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.0))
                        .child(paint::dot_map(self.map_sprite.clone(), key, self.map_events.clone(), marker, t))
                        .when(self.map_events.is_empty(), |d| d.child(empty("No events in this view"))),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(360.0))
                    .gap(px(16.0))
                    .child(
                        self.chart_card(
                            "Event rate".into(),
                            Some(if rate_right.1 { rate_right } else { (format!("{filtered}peak {peak} {bucket}"), false) }),
                        )
                        .flex_1()
                        .min_h(px(0.0))
                        .child(
                            div()
                                .id("rate-chart")
                                .relative()
                                .flex_1()
                                .min_h(px(0.0))
                                .on_mouse_move(cx.listener(move |d, ev: &MouseMoveEvent, window, cx| {
                                    let (x, w) = paint::probe_x(&rate_probe, ev.position.x, window.scale_factor());
                                    let ix = raster::series_index(x, w, n_series);
                                    if d.hover_rate != ix {
                                        d.hover_rate = ix;
                                        cx.notify();
                                    }
                                }))
                                .on_hover(cx.listener(|d, hovered: &bool, _, cx| {
                                    if !*hovered && d.hover_rate.take().is_some() {
                                        cx.notify();
                                    }
                                }))
                                .child(paint::area_chart(
                                    self.area_sprite.clone(),
                                    key,
                                    self.snap.series.clone(),
                                    self.hover_rate,
                                    self.rate_probe.clone(),
                                    t,
                                ))
                                .when(peak == 0, |d| d.child(empty("No events in this view"))),
                        )
                        .child(axis(format!("-{}", p.label()), "Now")),
                    )
                    .child(
                        self.chart_card("M4.5+ / 24h".into(), Some(bar_right))
                            .flex_1()
                            .min_h(px(0.0))
                            .child(
                                div()
                                    .id("bar-chart")
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .on_mouse_move(cx.listener(move |d, ev: &MouseMoveEvent, window, cx| {
                                        let (x, w) = paint::probe_x(&bar_probe, ev.position.x, window.scale_factor());
                                        let ix = raster::bar_index(x, w, n_bars);
                                        if d.hover_bar != ix {
                                            d.hover_bar = ix;
                                            cx.notify();
                                        }
                                    }))
                                    .on_hover(cx.listener(|d, hovered: &bool, _, cx| {
                                        if !*hovered && d.hover_bar.take().is_some() {
                                            cx.notify();
                                        }
                                    }))
                                    .child(paint::stack_bars(self.snap.m45_daily.clone(), self.hover_bar, self.bar_probe.clone(), t)),
                            )
                            // The bars are rolling 24 h windows, not calendar days. The unit
                            // comes from the function the painter uses, so it is always true.
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .justify_between()
                                    .child(label("-30D", t.faint))
                                    .child(label(format!("1 square = {unit} {}", if unit == 1 { "event" } else { "events" }), t.faint))
                                    .child(label("Last 24h", t.faint)),
                            ),
                    ),
            )
    }

    // ---------- table ----------

    fn th(&self, text: &str, w: Option<f32>, right: bool) -> Div {
        let d = div().flex().when(right, |d| d.justify_end());
        let d = match w {
            Some(w) => d.flex_none().w(px(w)),
            None => d.flex_1().min_w(px(0.0)).overflow_hidden(),
        };
        d.child(label(text, self.t.faint))
    }

    fn row(&self, ix: usize, q: &Quake, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.t;
        let now = self.clock_ms();
        let selected = self.selected.as_deref() == Some(q.id.as_str());
        let mag = q.mag.unwrap_or(0.0);
        let hot = mag >= 6.0;
        let id = q.id.clone();
        let menu_id = q.id.clone();
        let menu_open = self.menu.as_ref().is_some_and(|(open, _)| *open == q.id);
        let place: SharedString = q.place.clone().unwrap_or_else(|| "—".into()).into();
        let cell = |w: f32| div().flex().flex_none().items_center().w(px(w));
        let compact = self.compact;
        let narrow = self.narrow;
        div()
            .id(("row", ix))
            .flex()
            .w_full()
            .items_center()
            .h(px(30.0))
            .px(px(16.0))
            .gap(px(12.0))
            .border_b_1()
            .border_color(hex(t.divider))
            .when(selected, |d| d.bg(hex(t.surface_hi)))
            .hover(|d| d.bg(hex(t.surface_hi)))
            .on_click(cx.listener(move |d, _, _, cx| {
                d.selected = Some(id.clone());
                cx.notify();
            }))
            .child(cell(88.0).child(mono(agg::utc_label(q.time_ms), t.muted)))
            .when(!compact, |d| d.child(cell(36.0).child(mono(agg::age_label(now, q.time_ms), t.faint))))
            .child(
                cell(84.0)
                    .gap(px(8.0))
                    .child(
                        mono(q.mag.map(|m| format!("{m:.1}")).unwrap_or_else(|| "—".into()), if hot { t.accent_text } else { t.text })
                            .w(px(26.0))
                            .text_right(),
                    )
                    .child(paint::meter(mag.round().clamp(0.0, 8.0) as usize, 8, hex(if hot { t.accent } else { t.dot }), t)),
            )
            .child(
                with_tip(div().id(("place", ix)).flex_1().min_w(px(0.0)).overflow_hidden(), place.clone(), t)
                    .child(div().font_family(SANS).text_size(px(T_BODY)).text_color(hex(t.text)).truncate().child(place)),
            )
            .when(!narrow, |d| {
                d.child(cell(56.0).justify_end().child(mono(q.depth_km.map(|d| format!("{d:.1}")).unwrap_or_else(|| "—".into()), t.muted)))
            })
            .when(!compact, |d| d.child(cell(32.0).child(mono(q.net.to_uppercase(), t.muted))))
            .when(!narrow, |d| {
                d.child(cell(96.0).child(if q.reviewed { pill("Reviewed", t.positive, t) } else { pill("Automatic", t.muted, t) }))
            })
            .when(!compact, |d| {
                d.child(cell(36.0).justify_end().child(mono(q.sig.to_string(), if q.sig >= 600 { t.accent_text } else { t.muted })))
            })
            .child(
                div()
                    .id(("open", ix))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(24.0))
                    .h(px(20.0))
                    .rounded(px(R_CHIP))
                    .cursor_pointer()
                    .when(menu_open, |d| d.bg(hex(t.recessed)))
                    .hover(|d| d.bg(hex(t.recessed)))
                    .child(mono("···", t.muted))
                    .when(selected, |d| {
                        // Remember where this button is, so "m" can hang the menu from it.
                        let anchor = self.menu_anchor.clone();
                        d.child(
                            canvas(move |b: Bounds<Pixels>, _, _| anchor.set(Some(b.bottom_right())), |_, _, _, _| {})
                                .absolute()
                                .size_full(),
                        )
                    })
                    .on_click(cx.listener(move |d, ev: &ClickEvent, _, cx| {
                        // Do not also select the row.
                        cx.stop_propagation();
                        d.toggle_menu(menu_id.clone(), ev.position(), cx);
                    })),
            )
    }

    fn table(&self, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        let rows = self.snap.rows.len();
        let body: AnyElement = if rows == 0 {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(label("No events match", t.muted))
                .child(mono(agg::empty_hint(&self.filters), t.faint))
                .into_any_element()
        } else {
            uniform_list(
                "events",
                rows,
                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                    let quakes = this.quakes.clone();
                    let snap = this.snap.clone();
                    range.filter_map(|ix| snap.rows.get(ix).and_then(|&qi| quakes.get(qi)).map(|q| this.row(ix, q, cx))).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        card(t)
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            // The menu hangs from a window point, not from its row, so scrolling closes it.
            .on_scroll(cx.listener(|d, _: &ScrollEvent, _, cx| {
                if d.menu.take().is_some() {
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .p(px(16.0))
                    .child(label(
                        match agg::scope_label(&self.filters) {
                            Some(scope) if scope.chars().count() > 32 => {
                                format!("[Events · {}…]", scope.chars().take(31).collect::<String>())
                            }
                            Some(scope) => format!("[Events · {scope}]"),
                            None => "[Events]".to_string(),
                        },
                        t.muted,
                    ))
                    .child(label(
                        match self.snap.other_types {
                            0 => format!("{} rows", fmt_count(rows)),
                            1 => format!("{} rows · 1 other type", fmt_count(rows)),
                            n => format!("{} rows · {} other types", fmt_count(rows), fmt_count(n)),
                        },
                        t.faint,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(24.0))
                    .px(px(16.0))
                    .gap(px(12.0))
                    .bg(hex(t.recessed))
                    .child(self.th("Time UTC", Some(88.0), false))
                    .when(!self.compact, |d| d.child(self.th("Age", Some(36.0), false)))
                    // Right-aligned over the 26 px number, so header and values share an edge.
                    .child(div().flex().flex_none().w(px(84.0)).child(div().flex().justify_end().w(px(26.0)).child(label("Mag", t.faint))))
                    .child(self.th("Place", None, false))
                    .when(!self.narrow, |d| d.child(self.th("Depth km", Some(56.0), true)))
                    .when(!self.compact, |d| d.child(self.th("Net", Some(32.0), false)))
                    .when(!self.narrow, |d| d.child(self.th("Status", Some(96.0), false)))
                    .when(!self.compact, |d| d.child(self.th("Sig", Some(36.0), true)))
                    .child(div().flex_none().w(px(24.0))),
            )
            .child(body)
    }

    // ---------- attention ----------

    fn attention(&self) -> Div {
        let t = self.t;
        let s = &self.snap;
        let now = self.clock_ms();
        let gauge_value = match s.percentile {
            Some(p) => format!("P{p}"),
            None => "—".into(),
        };
        let mut list = div().flex().flex_col().flex_1().min_h(px(0.0)).overflow_hidden();
        if s.attention.is_empty() {
            let last = match &s.last_notable {
                Some(l) => format!("Last: M{:.1} {} · {} ago", l.mag, l.place, agg::age_label(now, l.time_ms)),
                None => "No notable event in the feed".into(),
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(R_CONTROL))
                    .bg(hex(t.recessed))
                    .child(pill("All quiet", t.positive, t))
                    .child(label("Nothing above threshold", t.muted))
                    .child(mono(last, t.faint)),
            );
        }
        for a in s.attention.iter().take(5) {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(hex(t.divider))
                    .child(div().flex().items_center().justify_between().child(pill(a.reason.chip(), t.accent_text, t)).child(label(
                        // A network statement is about the whole last 24 h; it has no age.
                        if a.quake_id.is_some() { format!("{} ago", agg::age_label(now, a.time_ms)) } else { "last 24h".into() },
                        t.faint,
                    )))
                    .child(
                        div()
                            .font_family(SANS)
                            .text_size(px(T_BODY))
                            .text_color(hex(t.text))
                            .truncate()
                            .child(SharedString::from(a.title.clone())),
                    )
                    .child(mono(a.detail.clone(), t.muted)),
            );
        }
        card(t)
            .flex_none()
            .w(px(360.0))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().flex().flex_none().justify_between().child(label("[Needs attention]", t.muted)).child(label(
                format!("{} {}", s.attention.len(), if s.attention.len() == 1 { "item" } else { "items" }),
                if s.attention.is_empty() { t.faint } else { t.accent_text },
            )))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(16.0))
                    .p(px(12.0))
                    .rounded(px(R_CONTROL))
                    .bg(hex(t.recessed))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(132.0))
                            .gap(px(4.0))
                            .child(
                                div().relative().h(px(70.0)).child(paint::gauge(s.percentile.map(|p| p as f32 / 100.0), t)).child(
                                    div().absolute().bottom_0().left_0().w_full().flex().justify_center().child(
                                        div()
                                            .font_family(SANS)
                                            .font_weight(FontWeight::LIGHT)
                                            .font_features(tnum())
                                            .text_size(px(T_GAUGE))
                                            .line_height(px(24.0))
                                            .text_color(hex(t.text))
                                            .child(SharedString::from(gauge_value)),
                                    ),
                                ),
                            )
                            // Scale ends, under the two ends of the arc.
                            .child(div().flex().justify_between().child(label("P0", t.faint)).child(label("P100", t.faint))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(label("M4.5+ in 24H", t.muted))
                            .child(label("Rank vs prior days", t.muted))
                            .child(label(format!("N={} · not a forecast", s.percentile_n), t.faint)),
                    ),
            )
            .child(list)
    }

    /// Loading placeholder with the same cards, in the same places, as the loaded layout.
    fn skeleton(&self) -> Div {
        let t = self.t;
        let block = |w: f32, h: f32| div().flex_none().w(px(w)).h(px(h)).rounded(px(R_CHIP)).bg(hex(t.surface_hi));
        let kpi = |value: f32, note: f32| {
            card(t)
                .flex_1()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(block(72.0, 12.0))
                .child(block(value, 38.0))
                .child(block(120.0, 12.0))
                .child(block(note, 16.0))
        };
        // A card with its header label and one body block that fills the rest.
        let panel = |title: f32| {
            card(t)
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(block(title, 12.0))
                .child(div().flex_1().min_h(px(0.0)).rounded(px(R_CHIP)).bg(hex(t.surface_hi)))
        };
        let rows = || {
            let mut list = div().flex().flex_col().flex_1().min_h(px(0.0)).gap(px(12.0)).overflow_hidden();
            for _ in 0..8 {
                list = list.child(div().flex_none().h(px(16.0)).rounded(px(R_CHIP)).bg(hex(t.surface_hi)));
            }
            list
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .p(px(16.0))
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(16.0))
                    .child(kpi(48.0, 180.0))
                    .child(kpi(96.0, 200.0))
                    .child(kpi(48.0, 120.0))
                    .child(kpi(72.0, 160.0)),
            )
            .child(
                div().flex().flex_none().h(px(self.chart_h)).gap(px(16.0)).child(panel(120.0).flex_1()).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(px(360.0))
                        .gap(px(16.0))
                        .child(panel(80.0).flex_1().min_h(px(0.0)))
                        .child(panel(96.0).flex_1().min_h(px(0.0))),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap(px(16.0))
                    .child(card(t).flex_1().p(px(16.0)).flex().flex_col().gap(px(12.0)).child(block(64.0, 12.0)).child(rows()))
                    .child(
                        card(t)
                            .flex_none()
                            .w(px(360.0))
                            .p(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(block(120.0, 12.0))
                            .child(block(328.0, 110.0))
                            .child(rows()),
                    ),
            )
    }

    fn error_panel(&self, err: &str, cx: &mut Context<Self>) -> Div {
        let t = self.t;
        div().flex().flex_1().items_center().justify_center().child(
            card(t)
                .w(px(440.0))
                .p(px(24.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(label("Feed unavailable", t.accent_text))
                .child(
                    div()
                        .font_family(SANS)
                        .text_size(px(T_TITLE))
                        .text_color(hex(t.text))
                        .child("No earthquake data yet. The USGS feed could not be reached and there is no saved copy."),
                )
                .child(mono(err.to_string(), t.muted))
                .child(
                    tab_stop(div().id("retry"), t)
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(96.0))
                        .h(px(28.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex(t.text))
                        .cursor_pointer()
                        .child(label("Try again", t.bg))
                        .on_click(cx.listener(|d, _, _, cx| {
                            // A fixture has nothing to fetch again.
                            d.loading = !d.fixture;
                            d.refresh(cx);
                            cx.notify();
                        })),
                ),
        )
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        let viewport = window.viewport_size();
        self.compact = f32::from(viewport.width) < 1360.0;
        self.narrow = f32::from(viewport.width) < 1180.0;
        // Set again by the selected row's button if it is painted this frame.
        self.menu_anchor.set(None);
        self.chart_h = (336.0 - (920.0 - f32::from(viewport.height)) * 0.5).clamp(256.0, 336.0);
        if std::mem::take(&mut self.focus_check) {
            // A filter, a period change or a poll can remove the focused control (a network
            // item, say). Focus would then point at nothing and every shortcut would stop,
            // so once the new frame is up, hand focus back to the root.
            cx.on_next_frame(window, |d, window, cx| {
                if !d.focus.contains_focused(window, cx) {
                    d.focus.focus(window, cx);
                    cx.notify();
                }
            });
        }
        let content: Div = if self.quakes.is_empty() {
            match (&self.last_error, self.loading) {
                (Some(err), false) => self.error_panel(&err.clone(), cx),
                (None, false) => div().flex().flex_1().items_center().justify_center().child(label("The feed holds no events", t.muted)),
                _ => self.skeleton(),
            }
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .p(px(16.0))
                .gap(px(16.0))
                .child(self.kpi_row(window))
                .child(self.chart_row(cx))
                .child(div().flex().flex_1().min_h(px(0.0)).gap(px(16.0)).child(self.table(cx)).child(self.attention()))
        };
        div()
            .id("dashboard")
            .key_context(KEY_CTX)
            .track_focus(&self.focus)
            .on_action(cx.listener(|d, _: &PeriodDay, _, cx| d.set_filters(|f| f.period = Period::Day, cx)))
            .on_action(cx.listener(|d, _: &PeriodWeek, _, cx| d.set_filters(|f| f.period = Period::Week, cx)))
            .on_action(cx.listener(|d, _: &PeriodMonth, _, cx| d.set_filters(|f| f.period = Period::Month, cx)))
            .on_action(cx.listener(|d, _: &Refresh, _, cx| d.refresh(cx)))
            .on_action(cx.listener(|d, _: &ToggleTheme, _, cx| d.toggle_theme(cx)))
            .on_action(cx.listener(|d, _: &FocusSearch, window, cx| d.search.update(cx, |s, cx| s.focus(window, cx))))
            .on_action(cx.listener(|d, _: &SelectPrev, _, cx| if d.menu.is_some() { d.menu_step(-1, cx) } else { d.select_step(-1, cx) }))
            .on_action(cx.listener(|d, _: &SelectNext, _, cx| if d.menu.is_some() { d.menu_step(1, cx) } else { d.select_step(1, cx) }))
            .on_action(cx.listener(|d, _: &OpenSelected, window, cx| {
                // Enter on a focused button must click that button, not open a row.
                if d.menu.is_some() {
                    // Never fall through to the selected row: the menu may belong to another one.
                    match d.menu_ix {
                        Some(ix) => d.menu_activate(ix, cx),
                        None => d.menu_step(1, cx),
                    }
                } else if d.focus.is_focused(window) {
                    d.open_selected(cx)
                } else {
                    cx.propagate()
                }
            }))
            .on_action(cx.listener(|d, _: &OpenMenu, window, cx| d.open_menu_kbd(2, window, cx)))
            .on_action(cx.listener(|d, _: &Cancel, window, cx| d.cancel(window, cx)))
            .flex()
            .size_full()
            .bg(hex(t.bg))
            .font_family(SANS)
            .text_color(hex(t.text))
            .child(self.sidebar(cx))
            .child(div().flex().flex_col().flex_1().min_w(px(0.0)).h_full().child(self.topbar(window, cx)).child(content))
            .children(self.menu_overlay(cx))
    }
}

//! GPUI canvas elements for the charts. Dither textures are painted as cached sprites;
//! squares, ticks and lines are painted directly, on the device-pixel grid.

use super::raster::{self, Image, MapEvent, MapStyle};
use crate::theme::{Tokens, bgra, hex};
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::f32::consts::PI;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub struct SpriteSlot {
    key: Option<(u64, u32, u32)>,
    image: Option<Arc<RenderImage>>,
}

pub type Sprite = Rc<RefCell<SpriteSlot>>;

fn to_render_image(img: Image) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(img.w, img.h, img.bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

fn dev(len: Pixels, sf: f32) -> u32 {
    (f32::from(len) * sf).round().max(0.0) as u32
}

/// Paint a cached sprite 1:1 into `bounds`, re-rasterising only when the key or the
/// device size changes. The old texture is dropped, because the atlas never evicts.
fn paint_sprite(
    slot: &Sprite,
    key: u64,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    make: impl FnOnce(u32, u32, f32) -> Image,
) -> Bounds<Pixels> {
    let b = window.pixel_snap_bounds(bounds);
    let sf = window.scale_factor();
    let (w, h) = (dev(b.size.width, sf), dev(b.size.height, sf));
    if w == 0 || h == 0 {
        return b;
    }
    let mut s = slot.borrow_mut();
    if s.key != Some((key, w, h)) {
        if let Some(old) = s.image.take() {
            let _ = window.drop_image(old);
        }
        s.image = to_render_image(make(w, h, sf));
        s.key = Some((key, w, h));
    }
    if let Some(img) = &s.image {
        let _ = window.paint_image(b, b, Corners::default(), img.clone(), 0, false);
    }
    b
}

fn square(window: &mut Window, origin: Point<Pixels>, x_dev: u32, y_dev: u32, size_dev: u32, sf: f32, c: Hsla) {
    let o = point(origin.x + px(x_dev as f32 / sf), origin.y + px(y_dev as f32 / sf));
    let s = px(size_dev as f32 / sf);
    window.paint_quad(fill(Bounds { origin: o, size: size(s, s) }, c));
}

/// Filled rectangle in device pixels relative to `origin`. Coordinates may be negative.
#[allow(clippy::too_many_arguments)]
fn rect(window: &mut Window, origin: Point<Pixels>, x: i64, y: i64, w: u32, h: u32, sf: f32, c: Hsla) {
    let o = point(origin.x + px(x as f32 / sf), origin.y + px(y as f32 / sf));
    window.paint_quad(fill(Bounds { origin: o, size: size(px(w as f32 / sf), px(h as f32 / sf)) }, c));
}

/// Where a chart was last painted, in window coordinates and snapped to device pixels.
/// Mouse handlers read it to turn a pointer position into a bucket.
pub type Probe = Rc<Cell<Bounds<Pixels>>>;

/// Device column of a window x position inside a probed chart, and the chart width.
pub fn probe_x(probe: &Probe, x: Pixels, sf: f32) -> (f32, u32) {
    let b = probe.get();
    (f32::from(x - b.origin.x) * sf, dev(b.size.width, sf))
}

/// Dithered area chart: sprite fill plus a 1.2 px line on top. `hover` marks one bucket
/// with quads, so moving the pointer never re-rasterises the sprite.
pub fn area_chart(slot: Sprite, key: u64, series: Vec<u32>, hover: Option<usize>, probe: Probe, t: Tokens) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let b = paint_sprite(&slot, key, bounds, window, |w, h, sf| {
                let (dot, pitch) = raster::dot_grid(1.4, 3.0, sf);
                let line = raster::line_columns(&series, w, h);
                raster::dither_area(w, h, &line, dot, pitch, bgra(t.dot), bgra(t.surface))
            });
            probe.set(b);
            let sf = window.scale_factor();
            let (w, h) = (dev(b.size.width, sf), dev(b.size.height, sf));
            if w < 2 || h < 2 {
                return;
            }
            let line = raster::line_columns(&series, w, h);
            let hover = hover.filter(|i| *i < series.len());
            let one = raster::snap(1.0, sf);
            if let Some(i) = hover {
                let x = raster::series_x(i, w, series.len()).min(w - one.min(w)) as i64;
                rect(window, b.origin, x, 0, one, h, sf, hex(t.dot_dim));
            }
            let mut path = PathBuilder::stroke(px(1.2));
            for x in (0..w).step_by(2) {
                let p = point(b.origin.x + px(x as f32 / sf), b.origin.y + px(line[x as usize] / sf));
                if x == 0 { path.move_to(p) } else { path.line_to(p) }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, hex(t.text));
            }
            if let Some(i) = hover {
                let x = raster::series_x(i, w, series.len());
                let knob = raster::snap(5.0, sf);
                let y = line[x.min(w - 1) as usize].round() as i64;
                let half = (knob / 2) as i64;
                rect(window, b.origin, x as i64 - half, y - half, knob, knob, sf, hex(t.text));
            }
        },
    )
    .size_full()
}

/// Dot-matrix world map. `marker` is the selected event as (lon, lat); it is painted as
/// quads over the sprite, on the same device-pixel grid, so selecting never re-rasterises.
pub fn dot_map(slot: Sprite, key: u64, events: Arc<Vec<MapEvent>>, marker: Option<(f32, f32)>, t: Tokens) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let b = paint_sprite(&slot, key, bounds, window, |w, h, sf| {
                let (dot, pitch) = raster::map_grid(sf);
                let style = MapStyle {
                    dot,
                    pitch,
                    bg: bgra(t.surface),
                    land: bgra(t.land),
                    event: bgra(t.text),
                    event_old: bgra(t.dot),
                    accent: bgra(t.accent),
                    accent_mag: 6.0,
                };
                raster::dot_map(w, h, &events, &style)
            });
            let Some((lon, lat)) = marker else { return };
            let sf = window.scale_factor();
            let (w, h) = (dev(b.size.width, sf), dev(b.size.height, sf));
            let (dot, pitch) = raster::map_grid(sf);
            if w < pitch || h < pitch {
                return;
            }
            let Some((cx, cy)) = raster::map_cell(w, h, pitch, lon, lat) else { return };
            // Square ring around the cell, cross-hair ticks outside it, accent dot inside.
            let (x, y) = ((cx * pitch) as i64, (cy * pitch) as i64);
            let line = raster::snap(1.0, sf);
            let reach = (2 * pitch) as i64;
            let side = dot + 4 * pitch;
            let (l, top) = (x - reach, y - reach);
            let tick = 2 * pitch;
            let mid = (dot.saturating_sub(line) / 2) as i64;
            let (accent, bg) = (hex(t.accent), hex(t.surface));
            window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                rect(window, b.origin, l, top, side, side, sf, bg);
                rect(window, b.origin, l, top, side, line, sf, accent);
                rect(window, b.origin, l, top + (side - line) as i64, side, line, sf, accent);
                rect(window, b.origin, l, top, line, side, sf, accent);
                rect(window, b.origin, l + (side - line) as i64, top, line, side, sf, accent);
                rect(window, b.origin, l - tick as i64, y + mid, tick, line, sf, accent);
                rect(window, b.origin, l + side as i64, y + mid, tick, line, sf, accent);
                rect(window, b.origin, x + mid, top - tick as i64, line, tick, sf, accent);
                rect(window, b.origin, x + mid, top + side as i64, line, tick, sf, accent);
                let big = dot + pitch;
                let off = (pitch / 2) as i64;
                rect(window, b.origin, x - off, y - off, big, big, sf, accent);
            });
        },
    )
    .size_full()
}

/// One row of squares: `filled` of `total` in `on`, the rest in the empty-track colour.
pub fn meter(filled: usize, total: usize, on: Hsla, t: Tokens) -> impl IntoElement {
    let empty = hex(t.dot_empty);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let b = window.pixel_snap_bounds(bounds);
            let sf = window.scale_factor();
            let (dot, pitch) = raster::dot_grid(2.5, 4.0, sf);
            window.paint_layer(b, |window| {
                for i in 0..total {
                    square(window, b.origin, i as u32 * pitch, 0, dot, sf, if i < filled { on } else { empty });
                }
            });
        },
    )
    .w(px(total as f32 * 4.0))
    .h(px(3.0))
}

/// Square-stack bars, one column per value. One full square is `raster::bar_unit(max)`
/// events; a remainder is drawn as a shorter square on top, so the height is exact.
/// The last column uses the accent. `hover` draws one column in the text colour.
pub fn stack_bars(values: Vec<u32>, hover: Option<usize>, probe: Probe, t: Tokens) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let b = window.pixel_snap_bounds(bounds);
            probe.set(b);
            let sf = window.scale_factor();
            let (w, h) = (dev(b.size.width, sf), dev(b.size.height, sf));
            let col = raster::bar_col(w, values.len());
            if col == 0 || h < 4 {
                return;
            }
            let max = values.iter().copied().max().unwrap_or(0);
            let gap = raster::snap(1.0, sf);
            let unit = raster::bar_unit(max);
            let rows = raster::BAR_ROWS;
            let dot = (h / rows).saturating_sub(gap).min(col.saturating_sub(gap)).min(raster::snap(6.0, sf)).max(1);
            let pitch = dot + gap;
            let inset = (col.saturating_sub(dot) / 2) as i64;
            window.paint_layer(b, |window| {
                for (i, v) in values.iter().enumerate() {
                    let x = (i as u32 * col) as i64 + inset;
                    let hovered = hover == Some(i);
                    let on = if hovered {
                        hex(t.text)
                    } else if i + 1 == values.len() {
                        hex(t.accent)
                    } else {
                        hex(t.dot)
                    };
                    // Bottom edge of row `r`, counted up from the baseline.
                    let bottom = |r: u32| h as i64 - (r * pitch) as i64;
                    if *v == 0 {
                        let c = if hovered { hex(t.dot) } else { hex(t.dot_empty) };
                        rect(window, b.origin, x, bottom(0) - dot as i64, dot, dot, sf, c);
                        continue;
                    }
                    let full = (v / unit).min(rows);
                    for r in 0..full {
                        rect(window, b.origin, x, bottom(r) - dot as i64, dot, dot, sf, on);
                    }
                    let rem = v % unit;
                    if rem != 0 && full < rows {
                        let part = (dot * rem / unit).max(1);
                        rect(window, b.origin, x, bottom(full) - part as i64, dot, part, sf, on);
                    }
                }
            });
        },
    )
    .size_full()
}

/// Semicircle gauge: an arc that fades in toward the value, tick marks for the empty section and a
/// dotted inner ring. `fraction` None draws the all-ticks empty state.
pub fn gauge(fraction: Option<f32>, t: Tokens) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let b = window.pixel_snap_bounds(bounds);
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let r = (w / 2.0).min(h) - 4.0;
            if r < 16.0 {
                return;
            }
            let (cx, cy) = (f32::from(b.origin.x) + w / 2.0, f32::from(b.origin.y) + h - 2.0);
            let at = |radius: f32, frac: f32| {
                let a = PI - frac * PI;
                point(px(cx + radius * a.cos()), px(cy - radius * a.sin()))
            };
            let p = fraction.unwrap_or(0.0).clamp(0.0, 1.0);
            const TICKS: usize = 48;
            for i in 0..=TICKS {
                let f = i as f32 / TICKS as f32;
                if fraction.is_some() && f <= p {
                    continue;
                }
                let mut tick = PathBuilder::stroke(px(1.0));
                tick.move_to(at(r, f));
                tick.line_to(at(r - 7.0, f));
                if let Ok(path) = tick.build() {
                    window.paint_path(path, hex(t.dot_dim));
                }
            }
            if fraction.is_some() && p > 0.005 {
                // The arc fades in from the zero end: short segments that step from the
                // tick colour to the text colour. Each one overlaps the next a little, so
                // no seam shows.
                let rr = r - 3.5;
                let (from, to) = (Rgba::from(hex(t.dot_dim)), Rgba::from(hex(t.text)));
                let segs = ((p * 24.0).ceil() as usize).max(1);
                for s in 0..segs {
                    let (a, z) = (p * s as f32 / segs as f32, p * (s + 1) as f32 / segs as f32);
                    let k = ((s + 1) as f32 / segs as f32).powf(0.6);
                    let c =
                        Rgba { r: from.r + (to.r - from.r) * k, g: from.g + (to.g - from.g) * k, b: from.b + (to.b - from.b) * k, a: 1.0 };
                    let mut arc = PathBuilder::stroke(px(7.0));
                    arc.move_to(at(rr, (a - 0.004).max(0.0)));
                    arc.arc_to(point(px(rr), px(rr)), px(0.0), false, true, at(rr, z));
                    if let Ok(path) = arc.build() {
                        window.paint_path(path, c);
                    }
                }
            }
            let sf = window.scale_factor();
            let dot = raster::snap(1.4, sf);
            for i in 0..=28 {
                let c = at(r - 14.0, i as f32 / 28.0);
                let s = px(dot as f32 / sf);
                let o = window.pixel_snap_bounds(Bounds { origin: c, size: size(s, s) });
                window.paint_quad(fill(o, hex(t.dot_dim)));
            }
        },
    )
    .size_full()
}

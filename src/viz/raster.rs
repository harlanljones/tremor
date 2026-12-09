//! Pure CPU rasterisers for the dithered textures. Everything here works in device
//! pixels and returns an opaque BGRA buffer, so the result is painted 1:1 and stays crisp
//! at fractional display scales.

use super::land;

pub type Bgra = [u8; 4];

pub const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// A logical length in whole device pixels, never less than one.
pub fn snap(logical: f32, scale: f32) -> u32 {
    ((logical * scale).round() as u32).max(1)
}

/// Dot size and grid pitch in device pixels; the pitch always leaves a gap.
pub fn dot_grid(dot_logical: f32, pitch_logical: f32, scale: f32) -> (u32, u32) {
    let dot = snap(dot_logical, scale);
    (dot, snap(pitch_logical, scale).max(dot + 1))
}

pub struct Image {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

impl Image {
    pub fn new(w: u32, h: u32, bg: Bgra) -> Self {
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            bgra.extend_from_slice(&bg);
        }
        Self { w, h, bgra }
    }
    pub fn px(&self, x: u32, y: u32) -> Bgra {
        let i = ((y * self.w + x) * 4) as usize;
        [self.bgra[i], self.bgra[i + 1], self.bgra[i + 2], self.bgra[i + 3]]
    }
    fn square(&mut self, x: i64, y: i64, size: u32, c: Bgra) {
        for yy in y.max(0)..(y + size as i64).min(self.h as i64) {
            for xx in x.max(0)..(x + size as i64).min(self.w as i64) {
                let i = ((yy as u32 * self.w + xx as u32) * 4) as usize;
                self.bgra[i..i + 4].copy_from_slice(&c);
            }
        }
    }
}

/// Is the dither cell on, for a density in 0..=1? Exactly `round(d*16)` of every 16 cells are.
pub fn bayer_on(cx: u32, cy: u32, density: f32) -> bool {
    let level = (density.clamp(0.0, 1.0) * 16.0).round() as u8;
    BAYER4[(cy % 4) as usize][(cx % 4) as usize] < level
}

/// Dithered fill under a line. `line_y[x]` is the line height for each device column,
/// measured from the top. Density is full at the line and fades to nothing at the bottom.
pub fn dither_area(w: u32, h: u32, line_y: &[f32], dot: u32, pitch: u32, fg: Bgra, bg: Bgra) -> Image {
    let mut img = Image::new(w, h, bg);
    if w == 0 || h == 0 || line_y.len() < w as usize {
        return img;
    }
    for cy in 0..h.div_ceil(pitch) {
        let y = cy * pitch;
        for cx in 0..w.div_ceil(pitch) {
            let x = cx * pitch;
            let top = line_y[x as usize].max(0.0);
            if (y as f32) < top + 1.0 {
                continue;
            }
            let depth = (y as f32 - top) / (h as f32 - top).max(1.0);
            let density = (1.0 - depth).powf(1.6);
            if bayer_on(cx, cy, density) {
                img.square(x as i64, y as i64, dot, fg);
            }
        }
    }
    img
}

pub struct MapEvent {
    pub lon: f32,
    pub lat: f32,
    pub mag: f32,
    pub age: f32,
}

pub struct MapStyle {
    pub dot: u32,
    pub pitch: u32,
    pub bg: Bgra,
    pub land: Bgra,
    pub event: Bgra,
    pub event_old: Bgra,
    pub accent: Bgra,
    /// Magnitude at or above which an event is drawn large and in the accent colour.
    pub accent_mag: f32,
}

pub const MAP_LAT_TOP: f32 = 78.0;
pub const MAP_LAT_BOTTOM: f32 = -58.0;

/// Device-pixel cell for a coordinate, or None when it is off the map.
pub fn map_cell(w: u32, h: u32, pitch: u32, lon: f32, lat: f32) -> Option<(u32, u32)> {
    if !(MAP_LAT_BOTTOM..=MAP_LAT_TOP).contains(&lat) {
        return None;
    }
    let cols = (w / pitch).max(1);
    let rows = (h / pitch).max(1);
    let fx = ((lon + 180.0).rem_euclid(360.0)) / 360.0;
    let fy = (MAP_LAT_TOP - lat) / (MAP_LAT_TOP - MAP_LAT_BOTTOM);
    Some((((fx * cols as f32) as u32).min(cols - 1), ((fy * rows as f32) as u32).min(rows - 1)))
}

/// Coordinate at the centre of a map cell: the inverse of `map_cell`.
pub fn cell_center(w: u32, h: u32, pitch: u32, cx: u32, cy: u32) -> (f32, f32) {
    let cols = (w / pitch).max(1);
    let rows = (h / pitch).max(1);
    let lon = -180.0 + (cx as f32 + 0.5) / cols as f32 * 360.0;
    let lat = MAP_LAT_TOP - (cy as f32 + 0.5) / rows as f32 * (MAP_LAT_TOP - MAP_LAT_BOTTOM);
    (lon, lat)
}

/// Dot and pitch of the map grid in device pixels. The sprite and the selection marker share it.
pub fn map_grid(scale: f32) -> (u32, u32) {
    dot_grid(1.6, 3.4, scale)
}

/// Dot-matrix world map: one dim dot per land cell, brighter dots where events fall.
pub fn dot_map(w: u32, h: u32, events: &[MapEvent], s: &MapStyle) -> Image {
    let mut img = Image::new(w, h, s.bg);
    if w < s.pitch || h < s.pitch {
        return img;
    }
    let cols = w / s.pitch;
    let rows = h / s.pitch;
    for cy in 0..rows {
        for cx in 0..cols {
            let (lon, lat) = cell_center(w, h, s.pitch, cx, cy);
            if land::is_land(lon, lat) {
                img.square((cx * s.pitch) as i64, (cy * s.pitch) as i64, s.dot, s.land);
            }
        }
    }
    // Strongest event per cell wins; draw the big ones last so they stay on top.
    let mut cells: std::collections::HashMap<(u32, u32), (f32, f32)> = std::collections::HashMap::new();
    for e in events {
        if let Some(cell) = map_cell(w, h, s.pitch, e.lon, e.lat) {
            let slot = cells.entry(cell).or_insert((e.mag, e.age));
            if e.mag > slot.0 {
                *slot = (e.mag, e.age);
            }
        }
    }
    let mut ordered: Vec<_> = cells.into_iter().collect();
    ordered.sort_by(|a, b| a.1.0.total_cmp(&b.1.0).then(a.0.cmp(&b.0)));
    for ((cx, cy), (mag, age)) in ordered {
        let (x, y) = ((cx * s.pitch) as i64, (cy * s.pitch) as i64);
        if mag >= s.accent_mag {
            let size = s.dot + s.pitch;
            let off = (s.pitch / 2) as i64;
            img.square(x - off, y - off, size, s.accent);
        } else {
            img.square(x, y, s.dot, if age > 0.5 { s.event_old } else { s.event });
        }
    }
    img
}

/// Line height per device column for a series drawn across `w` columns in a box `h` tall.
/// Points sit at bucket centres and are joined by straight segments.
pub fn line_columns(series: &[u32], w: u32, h: u32) -> Vec<f32> {
    let max = series.iter().copied().max().unwrap_or(0).max(1) as f32;
    let top_pad = h as f32 * 0.12;
    let y_of = |v: u32| top_pad + (h as f32 - top_pad - 1.0) * (1.0 - v as f32 / max);
    let n = series.len();
    (0..w)
        .map(|x| {
            if n == 0 {
                return h as f32;
            }
            if n == 1 {
                return y_of(series[0]);
            }
            let t = x as f32 / (w.max(2) - 1) as f32 * (n - 1) as f32;
            let i = (t.floor() as usize).min(n - 2);
            let f = t - i as f32;
            y_of(series[i]) * (1.0 - f) + y_of(series[i + 1]) * f
        })
        .collect()
}

/// Device column of point `i` in a series of `n` drawn across `w` columns (see `line_columns`).
pub fn series_x(i: usize, w: u32, n: usize) -> u32 {
    if n < 2 || w < 2 {
        return 0;
    }
    (i.min(n - 1) as f32 * (w - 1) as f32 / (n - 1) as f32).round() as u32
}

/// The series point nearest to device column `x`, or None outside the chart.
pub fn series_index(x: f32, w: u32, n: usize) -> Option<usize> {
    if n == 0 || w == 0 || !(0.0..w as f32).contains(&x) {
        return None;
    }
    if n == 1 || w < 2 {
        return Some(0);
    }
    Some(((x / (w - 1) as f32 * (n - 1) as f32).round() as usize).min(n - 1))
}

/// Column width in device pixels for `n` bars across `w` columns; 0 when they do not fit.
pub fn bar_col(w: u32, n: usize) -> u32 {
    let n = n as u32;
    if n == 0 || w < n * 2 { 0 } else { w / n }
}

/// The bar under device column `x`, or None outside the bars (the right-hand remainder included).
pub fn bar_index(x: f32, w: u32, n: usize) -> Option<usize> {
    let col = bar_col(w, n);
    if col == 0 || x < 0.0 {
        return None;
    }
    let i = (x / col as f32) as usize;
    (i < n).then_some(i)
}

/// Most squares in one column of the square-stack bars.
pub const BAR_ROWS: u32 = 10;

/// Events per square for bars whose tallest column is `max`: the smallest of 1, 2, 5, 10,
/// 20, 50... that fits `max` into `BAR_ROWS` squares. It does not depend on the pixel
/// size, so the chart's label can state it.
pub fn bar_unit(max: u32) -> u32 {
    let need = max.div_ceil(BAR_ROWS).max(1);
    let mut decade = 1u32;
    loop {
        for step in [1, 2, 5] {
            let unit = decade.saturating_mul(step);
            if unit >= need {
                return unit;
            }
        }
        decade = decade.saturating_mul(10);
    }
}

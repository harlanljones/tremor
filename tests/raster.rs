use tremor::viz::land::is_land;
use tremor::viz::raster::*;

const FG: Bgra = [200, 200, 200, 255];
const BG: Bgra = [20, 20, 20, 255];
const SCALES: [f32; 4] = [1.0, 1.25, 1.875, 2.0];

#[test]
fn grid_is_whole_device_pixels_with_a_gap() {
    assert_eq!(dot_grid(1.4, 3.0, 1.25), (2, 4));
    assert_eq!(dot_grid(1.4, 3.0, 1.875), (3, 6));
    assert_eq!(dot_grid(2.5, 4.0, 1.25), (3, 5));
    assert_eq!(dot_grid(2.5, 4.0, 1.875), (5, 8));
    for s in SCALES {
        let (dot, pitch) = dot_grid(1.4, 3.0, s);
        assert!(dot >= 1 && pitch > dot);
    }
}

#[test]
fn bayer_density_is_exact() {
    for k in 0..=16u32 {
        let on = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|&(x, y)| bayer_on(x, y, k as f32 / 16.0)).count();
        assert_eq!(on as u32, k);
    }
}

#[test]
fn area_fill_stays_under_the_line_and_thins_downward() {
    for s in SCALES {
        let (w, h) = ((300.0 * s) as u32, (120.0 * s) as u32);
        let (dot, pitch) = dot_grid(1.4, 3.0, s);
        let line: Vec<f32> = (0..w).map(|x| h as f32 * (0.3 + 0.2 * ((x as f32) / 40.0).sin())).collect();
        let img = dither_area(w, h, &line, dot, pitch, FG, BG);
        assert_eq!(img.bgra.len(), (w * h * 4) as usize);
        let mut colours = std::collections::HashSet::new();
        for y in 0..h {
            for x in 0..w {
                let p = img.px(x, y);
                colours.insert(p);
                if p == FG {
                    assert!(y as f32 >= line[(x / pitch * pitch) as usize], "dot above the line at scale {s}");
                }
            }
        }
        assert_eq!(colours.len(), 2, "only two colours, so nothing is blurred");
        let flat = dither_area(w, h, &vec![0.0; w as usize], dot, pitch, FG, BG);
        let row_dots = |y: u32| (0..w).filter(|&x| flat.px(x, y) == FG).count();
        let band = |a: u32, b: u32| (a..b).map(row_dots).sum::<usize>();
        let q = h / 4;
        assert!(band(0, q) > band(q, 2 * q) && band(q, 2 * q) > band(2 * q, 3 * q) && band(2 * q, 3 * q) > band(3 * q, h));
        assert_eq!(dither_area(w, h, &line, dot, pitch, FG, BG).bgra, img.bgra, "deterministic");
    }
}

#[test]
fn land_mask_spot_checks() {
    assert!(is_land(10.0, 22.0), "Sahara");
    assert!(is_land(-100.0, 40.0), "Kansas");
    assert!(is_land(134.0, -25.0), "Australia");
    assert!(!is_land(-150.0, 0.0), "mid-Pacific");
    assert!(!is_land(-30.0, 30.0), "mid-Atlantic");
}

#[test]
fn map_marks_events_and_keeps_big_ones_on_top() {
    let style = MapStyle {
        dot: 2,
        pitch: 4,
        bg: BG,
        land: [50, 50, 50, 255],
        event: FG,
        event_old: [120, 120, 120, 255],
        accent: [0, 120, 255, 255],
        accent_mag: 6.0,
    };
    let events = [
        MapEvent { lon: -150.0, lat: 0.0, mag: 3.0, age: 0.1 },
        MapEvent { lon: -150.0, lat: 0.0, mag: 6.5, age: 0.9 },
        MapEvent { lon: -30.0, lat: 30.0, mag: 2.0, age: 0.9 },
        MapEvent { lon: 0.0, lat: -89.0, mag: 9.0, age: 0.0 },
    ];
    let img = dot_map(800, 300, &events, &style);
    let (cx, cy) = map_cell(800, 300, 4, -150.0, 0.0).unwrap();
    assert_eq!(img.px(cx * 4, cy * 4), style.accent);
    let (ox, oy) = map_cell(800, 300, 4, -30.0, 30.0).unwrap();
    assert_eq!(img.px(ox * 4, oy * 4), style.event_old);
    assert!(map_cell(800, 300, 4, 0.0, -89.0).is_none(), "off-map latitudes are dropped");
    let empty = dot_map(800, 300, &[], &style);
    let land = (0..300).flat_map(|y| (0..800).map(move |x| (x, y))).filter(|&(x, y)| empty.px(x, y) == style.land).count();
    assert!(land > 5_000, "continents are drawn");
}

#[test]
fn map_projection_round_trips_through_cell_centres() {
    for s in SCALES {
        let (_, pitch) = map_grid(s);
        let (w, h) = ((824.0 * s) as u32, (260.0 * s) as u32);
        let (cols, rows) = (w / pitch, h / pitch);
        for cy in (0..rows).step_by(7).chain([rows - 1]) {
            for cx in (0..cols).step_by(11).chain([cols - 1]) {
                let (lon, lat) = cell_center(w, h, pitch, cx, cy);
                assert!((-180.0..180.0).contains(&lon) && (MAP_LAT_BOTTOM..=MAP_LAT_TOP).contains(&lat));
                assert_eq!(map_cell(w, h, pitch, lon, lat), Some((cx, cy)), "scale {s}");
            }
        }
    }
    assert_eq!(map_cell(800, 300, 4, 0.0, 80.0), None);
    assert_eq!(map_cell(800, 300, 4, 0.0, -60.0), None);
}

#[test]
fn pointer_column_maps_to_the_right_bucket() {
    for (w, n) in [(410u32, 24usize), (615, 56), (328, 30), (300, 1)] {
        // Every point's own column maps back to that point, and the mapping never goes backwards.
        for i in 0..n {
            assert_eq!(series_index(series_x(i, w, n) as f32, w, n), Some(i));
        }
        let all: Vec<usize> = (0..w).map(|x| series_index(x as f32, w, n).unwrap()).collect();
        assert!(all.windows(2).all(|p| p[0] <= p[1]));
        assert_eq!((all[0], all[w as usize - 1]), (0, n - 1));
        assert_eq!(series_index(-1.0, w, n), None);
        assert_eq!(series_index(w as f32, w, n), None);
    }
    assert_eq!(series_index(5.0, 100, 0), None);

    let (w, n) = (410u32, 30usize);
    let col = bar_col(w, n);
    assert_eq!(col, 13);
    assert_eq!(bar_index(0.0, w, n), Some(0));
    assert_eq!(bar_index(12.9, w, n), Some(0));
    assert_eq!(bar_index(13.0, w, n), Some(1));
    assert_eq!(bar_index((col * 30) as f32 - 0.5, w, n), Some(29));
    assert_eq!(bar_index((col * 30) as f32, w, n), None, "remainder right of the last bar");
    assert_eq!(bar_index(-0.5, w, n), None);
    assert_eq!(bar_index(3.0, 40, 30), None, "bars do not fit");
}

#[test]
fn bar_unit_is_a_round_number_that_fits_ten_rows() {
    let units: Vec<u32> = [0, 1, 10, 11, 26, 101].iter().map(|&max| bar_unit(max)).collect();
    assert_eq!(units, [1, 1, 1, 2, 5, 20]);
    for max in 0u32..2000 {
        assert!(max.div_ceil(bar_unit(max)) <= BAR_ROWS);
    }
}

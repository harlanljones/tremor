//! One-off generator: Natural Earth land polygons (GeoJSON) to a 720x360 one-bit
//! equirectangular land mask. Usage: gen_landmask <ne_110m_land.geojson> <out.bits>
use std::{env, fs};

const W: usize = 720;
const H: usize = 360;

fn main() {
    let args: Vec<String> = env::args().collect();
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&args[1]).unwrap()).unwrap();
    let mut bits = vec![0u8; W * H / 8];
    for feature in json["features"].as_array().unwrap() {
        let rings: Vec<Vec<(f64, f64)>> = feature["geometry"]["coordinates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|ring| {
                ring.as_array()
                    .unwrap()
                    .iter()
                    .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                    .collect()
            })
            .collect();
        for row in 0..H {
            let lat = 90.0 - (row as f64 + 0.5) * 180.0 / H as f64;
            let mut xs: Vec<f64> = Vec::new();
            for ring in &rings {
                for seg in ring.windows(2) {
                    let ((x0, y0), (x1, y1)) = (seg[0], seg[1]);
                    if (y0 <= lat) != (y1 <= lat) {
                        xs.push(x0 + (lat - y0) / (y1 - y0) * (x1 - x0));
                    }
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks_exact(2) {
                for col in 0..W {
                    let lon = -180.0 + (col as f64 + 0.5) * 360.0 / W as f64;
                    if lon >= pair[0] && lon < pair[1] {
                        let i = row * W + col;
                        bits[i / 8] |= 1 << (i % 8);
                    }
                }
            }
        }
    }
    let land = bits.iter().map(|b| b.count_ones()).sum::<u32>();
    fs::write(&args[2], &bits).unwrap();
    println!("wrote {} bytes, {:.1}% land", bits.len(), land as f64 * 100.0 / (W * H) as f64);
}

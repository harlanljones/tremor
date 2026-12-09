//! USGS GeoJSON feed types.

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq)]
pub struct Quake {
    pub id: String,
    pub time_ms: i64,
    pub updated_ms: i64,
    pub mag: Option<f32>,
    pub place: Option<String>,
    pub net: String,
    pub kind: String,
    pub reviewed: bool,
    pub sig: i64,
    pub felt: Option<i64>,
    pub alert: Option<String>,
    pub mag_type: Option<String>,
    pub lon: f64,
    pub lat: f64,
    pub depth_km: Option<f64>,
    pub url: Option<String>,
}

impl Quake {
    pub fn is_earthquake(&self) -> bool {
        self.kind == "earthquake"
    }
}

#[derive(Clone, Debug, Default)]
pub struct Feed {
    pub generated_ms: i64,
    pub quakes: Vec<Quake>,
}

#[derive(Deserialize)]
struct RawFeed {
    metadata: Option<RawMeta>,
    /// Kept raw so that one malformed feature is skipped, not fatal to the whole body.
    features: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawMeta {
    generated: Option<i64>,
}

#[derive(Deserialize)]
struct RawFeature {
    id: Option<String>,
    properties: RawProps,
    geometry: Option<RawGeom>,
}

#[derive(Deserialize)]
struct RawProps {
    mag: Option<f32>,
    place: Option<String>,
    time: Option<i64>,
    updated: Option<i64>,
    url: Option<String>,
    felt: Option<i64>,
    alert: Option<String>,
    status: Option<String>,
    sig: Option<i64>,
    net: Option<String>,
    #[serde(rename = "magType")]
    mag_type: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct RawGeom {
    #[serde(default)]
    coordinates: Vec<Option<f64>>,
}

/// Parse a feed body. Features that are malformed, or have no id, time or coordinates, are skipped.
/// The result is sorted newest first.
pub fn parse_feed(bytes: &[u8]) -> Result<Feed> {
    let raw: RawFeed = serde_json::from_slice(bytes).context("feed is not valid GeoJSON")?;
    let mut quakes = Vec::with_capacity(raw.features.len());
    for f in raw.features {
        let Ok(f) = serde_json::from_value::<RawFeature>(f) else {
            continue;
        };
        let (Some(id), Some(time_ms), Some(geom)) = (f.id, f.properties.time, f.geometry) else {
            continue;
        };
        let (Some(Some(lon)), Some(Some(lat))) = (geom.coordinates.first().copied(), geom.coordinates.get(1).copied()) else {
            continue;
        };
        let p = f.properties;
        quakes.push(Quake {
            id,
            time_ms,
            updated_ms: p.updated.unwrap_or(time_ms),
            mag: p.mag.filter(|m| m.is_finite()),
            place: p.place.filter(|s| !s.is_empty()),
            net: p.net.unwrap_or_default(),
            kind: p.kind.unwrap_or_else(|| "earthquake".into()),
            reviewed: p.status.as_deref() == Some("reviewed"),
            sig: p.sig.unwrap_or(0),
            felt: p.felt,
            alert: p.alert,
            mag_type: p.mag_type,
            lon,
            lat,
            depth_km: geom.coordinates.get(2).copied().flatten(),
            url: p.url,
        });
    }
    quakes.sort_by_key(|q| std::cmp::Reverse(q.time_ms));
    Ok(Feed { generated_ms: raw.metadata.and_then(|m| m.generated).unwrap_or(0), quakes })
}

/// Merge `overlay` into `base` by id (overlay wins), newest first.
pub fn merge(base: &[Quake], overlay: &[Quake]) -> Vec<Quake> {
    use std::collections::HashSet;
    let seen: HashSet<&str> = overlay.iter().map(|q| q.id.as_str()).collect();
    let mut out: Vec<Quake> = overlay.to_vec();
    out.extend(base.iter().filter(|q| !seen.contains(q.id.as_str())).cloned());
    out.sort_by_key(|q| std::cmp::Reverse(q.time_ms));
    out
}

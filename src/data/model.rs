//! USGS GeoJSON feed types.

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq)]
pub struct Quake {
    pub id: String,
    /// Every id USGS knows this event by, from the feed's `ids` list. It includes `id`.
    /// The preferred id can change when another network's solution takes over.
    pub ids: Vec<String>,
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
    ids: Option<String>,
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
        // The feed writes the list as ",ci123,us456,".
        let mut ids: Vec<String> = p.ids.as_deref().unwrap_or("").split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
        if !ids.contains(&id) {
            ids.push(id.clone());
        }
        quakes.push(Quake {
            id,
            ids,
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

/// Merge `overlay` into `base`, newest first.
///
/// Two records are the same event when they share an id, or when one lists the other's id
/// among its alternate ids (USGS changed the preferred id between the two fetches). Of the
/// records for one event the most recently updated is kept; on a tie the overlay wins.
pub fn merge(base: &[Quake], overlay: &[Quake]) -> Vec<Quake> {
    use std::collections::HashSet;
    // Best first: latest update, then overlay before base. The sort is stable, so within
    // one list the feed's own order breaks any remaining tie.
    let mut ranked: Vec<(&Quake, bool)> = overlay.iter().map(|q| (q, true)).chain(base.iter().map(|q| (q, false))).collect();
    ranked.sort_by_key(|&(q, from_overlay)| (std::cmp::Reverse(q.updated_ms), !from_overlay));
    let mut claimed: HashSet<&str> = HashSet::new();
    let mut out: Vec<Quake> = Vec::with_capacity(ranked.len());
    for (q, _) in ranked {
        if claimed.contains(q.id.as_str()) || q.ids.iter().any(|i| claimed.contains(i.as_str())) {
            continue;
        }
        claimed.insert(q.id.as_str());
        claimed.extend(q.ids.iter().map(String::as_str));
        out.push(q.clone());
    }
    out.sort_by_key(|q| std::cmp::Reverse(q.time_ms));
    out
}

//! Blocking HTTP access to the USGS summary feeds. Call from a background thread.

use anyhow::{Context, Result, bail};
use std::io::Read;
use std::time::Duration;

const DEFAULT_BASE: &str = "https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary";
const MAX_BODY: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedKind {
    Hour,
    Day,
    Month,
}

impl FeedKind {
    pub fn file(self) -> &'static str {
        match self {
            FeedKind::Hour => "all_hour.geojson",
            FeedKind::Day => "all_day.geojson",
            FeedKind::Month => "all_month.geojson",
        }
    }
}

pub fn base_url() -> String {
    std::env::var("TREMOR_FEED_BASE").unwrap_or_else(|_| DEFAULT_BASE.to_string())
}

pub fn fetch(kind: FeedKind) -> Result<Vec<u8>> {
    let url = format!("{}/{}", base_url().trim_end_matches('/'), kind.file());
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .user_agent("tremor/0.1")
        .build();
    let resp = agent.get(&url).call().with_context(|| format!("GET {url}"))?;
    if resp.status() != 200 {
        bail!("GET {url}: HTTP {}", resp.status());
    }
    let mut body = Vec::new();
    resp.into_reader().take(MAX_BODY).read_to_end(&mut body).context("reading feed body")?;
    Ok(body)
}

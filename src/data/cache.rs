//! On-disk cache of the last good feed bodies, so the app opens with real data offline.

use super::feed::FeedKind;
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn default_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("tremor")
}

fn path(dir: &Path, kind: FeedKind) -> PathBuf {
    dir.join(kind.file())
}

/// Write atomically: temp file in the same directory, then rename.
pub fn store(dir: &Path, kind: FeedKind, body: &[u8]) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let dest = path(dir, kind);
    // A unique name: a manual refresh can overlap the polling loop's fetch of the same feed.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{}.{}.{seq}.tmp", kind.file(), std::process::id()));
    fs::write(&tmp, body).with_context(|| format!("writing {}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("renaming to {}", dest.display()));
    }
    Ok(())
}

/// Returns the cached body and when it was written (epoch ms).
pub fn load(dir: &Path, kind: FeedKind) -> Option<(Vec<u8>, i64)> {
    let p = path(dir, kind);
    let body = fs::read(&p).ok()?;
    let written = fs::metadata(&p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some((body, written))
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

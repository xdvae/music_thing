//! Charts for Home: Spotify's public top-50 playlists, each song matched to
//! YouTube Music once. Kept on disk for 12 hours, so Home fills instantly.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::track::Track;

/// (playlist id, title, subtitle)
pub const LISTS: &[(&str, &str, &str)] = &[
    ("37i9dQZEVXbMDoHDwVN2tF", "Top 50 · Global", "the most played songs in the world"),
    ("37i9dQZEVXbLiRSasKsNU9", "Viral 50 · Global", "blowing up right now"),
    ("37i9dQZEVXbLZ52XmnySJg", "Top 50 · India", "what India is playing"),
    ("37i9dQZEVXbNG2KDcFcKOF", "Top Songs · Global", "this week's biggest songs"),
];

/// How many songs of each chart to match.
const PER_CHART: usize = 25;
const KEEP: Duration = Duration::from_secs(12 * 3600);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chart {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub tracks: Vec<Track>,
    /// Seconds since 1970 when this was fetched.
    pub at: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn path() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("", "", "tunebox").map(|d| d.data_dir().join("charts.json"))
}

/// Charts saved last time (even old ones — better than an empty Home).
pub fn cached() -> Vec<Chart> {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Vec<Chart>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|c| !c.tracks.is_empty())
        .collect()
}

pub fn save(charts: &[Chart]) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec(charts) {
            let _ = std::fs::write(p, b);
        }
    }
}

pub fn is_fresh(c: &Chart) -> bool {
    now().saturating_sub(c.at) < KEEP.as_secs()
}

/// Fetch one chart and match its songs (a few at a time). Blocks.
pub fn fetch(id: &str, title: &str, subtitle: &str) -> Result<Chart, String> {
    let (_, wanted) = crate::spotify::from_link(&format!("https://open.spotify.com/playlist/{id}"))?;
    let wanted: Arc<Vec<_>> = Arc::new(wanted.into_iter().take(PER_CHART).collect());
    let found: Arc<std::sync::Mutex<Vec<Option<Track>>>> = Arc::new(std::sync::Mutex::new(vec![None; wanted.len()]));
    let next = Arc::new(AtomicUsize::new(0));
    let workers: Vec<_> = (0..3)
        .map(|_| {
            let (wanted, found, next) = (wanted.clone(), found.clone(), next.clone());
            std::thread::spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(w) = wanted.get(i) else { return };
                    if let Ok(Some(t)) = crate::spotify::find_on_youtube(w) {
                        found.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(t);
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    let mut seen = std::collections::HashSet::new();
    let tracks: Vec<Track> = std::mem::take(&mut *found.lock().unwrap_or_else(|e| e.into_inner()))
        .into_iter()
        .flatten()
        .filter(|t| seen.insert(t.id.clone()))
        .collect();
    if tracks.is_empty() {
        return Err("no songs matched".into());
    }
    Ok(Chart { id: id.into(), title: title.into(), subtitle: subtitle.into(), tracks, at: now() })
}

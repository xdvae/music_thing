//! What the app remembers between runs: recently played, liked songs,
//! volume. Saved as a small JSON file — no audio is ever stored here.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::track::Track;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub history: Vec<Track>,
    pub liked: Vec<Track>,
    pub volume: f32,
}

impl Default for Library {
    fn default() -> Self {
        Self { history: vec![], liked: vec![], volume: 0.75 }
    }
}

fn path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "tunebox").map(|d| d.data_dir().join("library.json"))
}

impl Library {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    pub fn played(&mut self, t: &Track) {
        self.history.retain(|h| h.id != t.id);
        self.history.insert(0, t.clone());
        self.history.truncate(60);
    }

    pub fn is_liked(&self, id: &str) -> bool {
        self.liked.iter().any(|t| t.id == id)
    }

    pub fn toggle_like(&mut self, t: &Track) -> bool {
        if self.is_liked(&t.id) {
            self.liked.retain(|l| l.id != t.id);
            false
        } else {
            self.liked.insert(0, t.clone());
            true
        }
    }
}

/// Earlier versions kept every played song in a cache folder. Songs are only
/// streamed now, so clear that folder out once.
pub fn remove_old_audio_cache() {
    if let Some(d) = directories::ProjectDirs::from("", "", "tunebox") {
        let old = d.cache_dir().join("audio");
        if old.is_dir() {
            let _ = std::fs::remove_dir_all(old);
        }
    }
}

//! What the app remembers between runs: recently played, liked songs,
//! volume. Saved as a small JSON file — no audio is ever stored here.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::track::Track;

/// A song you saved with the download button.
#[derive(Clone, Serialize, Deserialize)]
pub struct Download {
    pub track: Track,
    pub path: PathBuf,
}

/// What was playing when the app closed.
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub queue: Vec<Track>,
    pub pos: usize,
    /// Seconds into the song.
    pub position: f32,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub session: Option<Session>,
    pub history: Vec<Track>,
    pub liked: Vec<Track>,
    pub downloads: Vec<Download>,
    pub volume: f32,
    pub shuffle: bool,
}

impl Default for Library {
    fn default() -> Self {
        Self { shuffle: false, session: None, history: vec![], liked: vec![], downloads: vec![], volume: 0.75 }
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

    pub fn add_download(&mut self, track: &Track, path: PathBuf) {
        self.downloads.retain(|d| d.track.id != track.id);
        self.downloads.insert(0, Download { track: track.clone(), path });
    }

    /// Local file for a song, if it was downloaded and the file still exists.
    pub fn local_file(&self, id: &str) -> Option<PathBuf> {
        self.downloads.iter().find(|d| d.track.id == id).map(|d| d.path.clone()).filter(|p| p.is_file())
    }

    /// Forget downloads whose files were deleted, and pick up audio files that
    /// were put into the download folder some other way.
    pub fn refresh_downloads(&mut self, dir: &std::path::Path) -> bool {
        let before = self.downloads.len();
        self.downloads.retain(|d| d.path.is_file());
        let mut changed = before != self.downloads.len();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
                if !matches!(ext.as_str(), "m4a" | "mp3" | "flac" | "ogg" | "wav") {
                    continue;
                }
                if self.downloads.iter().any(|d| d.path == p) {
                    continue;
                }
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
                let (artist, title) = match stem.split_once(" - ") {
                    Some((a, t)) => (a.to_string(), t.to_string()),
                    None => (String::new(), stem.clone()),
                };
                let track = Track {
                    id: format!("file:{}", crate::art::hash(&p.display().to_string())),
                    title,
                    artist,
                    album: None,
                    duration_secs: None,
                    thumbnail: None,
                    album_id: None,
                };
                self.downloads.push(Download { track, path: p });
                changed = true;
            }
        }
        changed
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

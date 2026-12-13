//! User settings, saved to settings.json next to the library.
//!
//! Every field has a default, so adding a new setting later never breaks an
//! existing settings file: old files just pick up the default.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Quality {
    /// ~130 kbit/s AAC.
    High,
    /// ~50 kbit/s AAC where YouTube still offers it (faster on slow connections).
    DataSaver,
}

impl Quality {
    pub fn format(self) -> &'static str {
        match self {
            Quality::High => "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]",
            Quality::DataSaver => "worstaudio[ext=m4a]/worstaudio[acodec^=mp4a]/bestaudio[ext=m4a]",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum SearchSource {
    YouTubeMusic,
    YouTube,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // playback
    pub seek_step: u32,
    pub volume_step: u32,
    pub quality: Quality,
    pub preload: bool,
    pub autoplay_radio: bool,
    // look
    pub accent: usize,
    pub charset: usize,
    pub ui_scale: f32,
    pub visualizer: bool,
    pub start_fullscreen: bool,
    /// "← home" on the Now Playing screen: top-left corner (true) or player side.
    pub np_back_left: bool,
    // search
    pub search_source: SearchSource,
    pub suggestions: bool,
    // downloads
    pub download_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            seek_step: 10,
            volume_step: 5,
            quality: Quality::High,
            preload: true,
            autoplay_radio: true,
            accent: 0,
            charset: 0,
            ui_scale: 1.0,
            visualizer: true,
            start_fullscreen: false,
            np_back_left: true,
            search_source: SearchSource::YouTubeMusic,
            suggestions: true,
            download_dir: default_download_dir().display().to_string(),
        }
    }
}

pub fn default_download_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(|d| d.to_path_buf()).or_else(|| Some(u.home_dir().join("Downloads"))))
        .unwrap_or_else(std::env::temp_dir)
        .join("tunebox")
}

fn path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "tunebox").map(|d| d.data_dir().join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Settings = path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.ui_scale = s.ui_scale.clamp(0.75, 1.5);
        if s.download_dir.trim().is_empty() {
            s.download_dir = default_download_dir().display().to_string();
        }
        s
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

    pub fn download_dir(&self) -> PathBuf {
        PathBuf::from(self.download_dir.trim())
    }
}

/// Open a folder in Explorer / the file manager.
pub fn open_folder(p: &std::path::Path) {
    let _ = std::fs::create_dir_all(p);
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

/// Show a file selected in Explorer (or just open its folder elsewhere).
pub fn reveal(p: &std::path::Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
    }
    #[cfg(not(windows))]
    if let Some(dir) = p.parent() {
        open_folder(dir);
    }
}

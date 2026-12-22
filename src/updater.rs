//! New versions: asks GitHub for the latest tunebox release. On Android the
//! new APK is downloaded and handed to Android's installer; on desktop the
//! download page opens.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use serde_json::Value;

const API: &str = "https://api.github.com/repos/xdvae/music_thing/releases/latest";
pub const APK_NAME: &str = "tunebox-android-arm64.apk";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub apk_url: Option<String>,
    pub apk_size: u64,
}

#[derive(Default)]
pub struct State {
    pub checking: bool,
    pub checked: bool,
    pub available: Option<Release>,
    /// Download progress 0..1 while downloading.
    pub progress: Option<f32>,
    pub error: Option<String>,
    /// Downloaded and handed to the installer.
    pub installing: bool,
}

pub type Shared = Arc<Mutex<State>>;

pub fn lock(s: &Shared) -> std::sync::MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Is version `a` newer than `b`? ("1.10.0" > "1.9.2")
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> { s.trim_start_matches('v').split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(a), parse(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

fn fetch() -> Result<Release, String> {
    let mut r = crate::net::agent()
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "tunebox-updater")
        .call()
        .map_err(|e| e.to_string())?;
    let v: Value = r.body_mut().read_json().map_err(|e| e.to_string())?;
    let version = v.get("tag_name").and_then(Value::as_str).ok_or("no version")?.trim_start_matches('v').to_string();
    let asset = v.get("assets").and_then(Value::as_array).and_then(|a| a.iter().find(|x| x.get("name").and_then(Value::as_str) == Some(APK_NAME)));
    Ok(Release {
        version,
        notes: v.get("body").and_then(Value::as_str).unwrap_or("").to_string(),
        page: v.get("html_url").and_then(Value::as_str).unwrap_or("https://github.com/xdvae/music_thing/releases/latest").to_string(),
        apk_url: asset.and_then(|a| a.get("browser_download_url")).and_then(Value::as_str).map(str::to_string),
        apk_size: asset.and_then(|a| a.get("size")).and_then(Value::as_u64).unwrap_or(0),
    })
}

/// Look for a newer version in the background.
pub fn check(state: &Shared, ctx: eframe::egui::Context) {
    {
        let mut s = lock(state);
        if s.checking {
            return;
        }
        s.checking = true;
        s.error = None;
    }
    let state = state.clone();
    std::thread::spawn(move || {
        let result = fetch();
        let mut s = lock(&state);
        s.checking = false;
        s.checked = true;
        match result {
            Ok(r) if newer(&r.version, env!("CARGO_PKG_VERSION")) => s.available = Some(r),
            Ok(_) => s.available = None,
            Err(e) => s.error = Some(e),
        }
        ctx.request_repaint();
    });
}

/// Where downloads of updates go (the app's cache folder).
fn cache_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Download the new APK and open Android's installer. (Desktop: open the
/// release page.)
pub fn install(state: &Shared, ctx: eframe::egui::Context) {
    let Some(rel) = lock(state).available.clone() else { return };
    if !cfg!(target_os = "android") {
        crate::settings::open_url(&rel.page);
        return;
    }
    let Some(url) = rel.apk_url.clone() else {
        crate::settings::open_url(&rel.page);
        return;
    };
    {
        let mut s = lock(state);
        if s.progress.is_some() {
            return;
        }
        s.progress = Some(0.0);
        s.error = None;
    }
    let state = state.clone();
    std::thread::spawn(move || {
        let dir = cache_dir();
        let path = dir.join("update.apk");
        let result = (|| -> Result<(), String> {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let mut resp = crate::net::media_agent().get(&url).header("User-Agent", "tunebox-updater").call().map_err(|e| e.to_string())?;
            let total = resp.body().content_length().unwrap_or(rel.apk_size).max(1);
            let mut reader = resp.body_mut().with_config().limit(200 * 1024 * 1024).reader();
            let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut got = 0u64;
            loop {
                let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                got += n as u64;
                lock(&state).progress = Some((got as f32 / total as f32).min(1.0));
                ctx.request_repaint();
            }
            if got < 1024 * 1024 {
                return Err("the download was too small".into());
            }
            Ok(())
        })();
        let mut s = lock(&state);
        s.progress = None;
        match result {
            Ok(()) => {
                s.installing = true;
                #[cfg(target_os = "android")]
                crate::platform::install_apk("update.apk");
            }
            Err(e) => s.error = Some(format!("update download failed: {e}")),
        }
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_compare() {
        assert!(newer("1.4.0", "1.3.0"));
        assert!(newer("v1.10.0", "1.9.9"));
        assert!(!newer("1.3.0", "1.3.0"));
        assert!(!newer("1.2.9", "1.3.0"));
        assert!(newer("2.0", "1.99.99"));
    }
}

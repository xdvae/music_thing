//! Everything that shells out to yt-dlp.
//!
//! yt-dlp does the hard part of YouTube: deciphering stream signatures,
//! PO tokens, the JS challenge, picking formats. We just ask it for an
//! audio file and read the path it prints.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::track::Track;

#[cfg(windows)]
const EXE: &str = "yt-dlp.exe";
#[cfg(not(windows))]
const EXE: &str = "yt-dlp";

/// Find yt-dlp: next to our own executable first (so you can ship them
/// together), then on PATH.
pub fn binary() -> Option<PathBuf> {
    if let Ok(me) = std::env::current_exe() {
        if let Some(dir) = me.parent() {
            let local = dir.join(EXE);
            if local.is_file() {
                return Some(local);
            }
        }
    }
    let ok = command_for(Path::new(EXE))
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok.then(|| PathBuf::from(EXE))
}

pub fn ffmpeg_available() -> bool {
    command_for(Path::new("ffmpeg"))
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// A Command that won't flash a console window on Windows.
fn command_for(bin: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Base yt-dlp invocation with the flags we always want.
fn base(bin: &Path) -> Command {
    let mut cmd = command_for(bin);
    cmd.args([
        "--no-warnings",
        "--no-playlist",
        "--no-progress",
        // yt-dlp needs a JS runtime for YouTube. deno is on by default;
        // also allow node / bun / quickjs if that's what the user has.
        "--js-runtimes",
        "node",
        "--js-runtimes",
        "bun",
        "--js-runtimes",
        "quickjs",
        // Lets yt-dlp fetch its JS challenge solver if it wasn't bundled.
        "--remote-components",
        "ejs:github",
    ]);
    // If deno is shipped next to the app (portable Windows bundle), use it.
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        let deno = dir.join(if cfg!(windows) { "deno.exe" } else { "deno" });
        if deno.is_file() {
            cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
        }
    }
    cmd.stdin(Stdio::null());
    cmd
}

fn run(mut cmd: Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("couldn't run yt-dlp: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .rev()
            .find(|l| l.contains("ERROR"))
            .or_else(|| err.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("yt-dlp failed")
            .trim()
            .to_string();
        return Err(line);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Fallback search: plain YouTube search through yt-dlp.
pub fn search(bin: &Path, query: &str, limit: usize) -> Result<Vec<Track>, String> {
    let mut cmd = base(bin);
    cmd.args(["--flat-playlist", "-J", "--"])
        .arg(format!("ytsearch{limit}:{query}"));
    let json = run(cmd)?;
    let v: Value = serde_json::from_str(&json).map_err(|e| format!("bad yt-dlp output: {e}"))?;
    Ok(parse_flat_search(&v))
}

fn parse_flat_search(v: &Value) -> Vec<Track> {
    let Some(entries) = v.get("entries").and_then(Value::as_array) else {
        return vec![];
    };
    entries
        .iter()
        .filter_map(|e| {
            let id = e.get("id")?.as_str()?.to_string();
            // Skip channels / playlists that sometimes show up.
            if id.len() != 11 {
                return None;
            }
            let title = e.get("title").and_then(Value::as_str).unwrap_or("?").to_string();
            let artist = ["channel", "uploader", "artist"]
                .iter()
                .find_map(|k| e.get(*k).and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let duration_secs = e.get("duration").and_then(Value::as_f64).map(|d| d as u64);
            Some(Track { id, title, artist, album: None, duration_secs })
        })
        .collect()
}

/// If we already downloaded this track, return the file.
pub fn cached(cache_dir: &Path, id: &str) -> Option<PathBuf> {
    ["m4a", "mp3"]
        .iter()
        .map(|ext| cache_dir.join(format!("{id}.{ext}")))
        .find(|p| p.is_file())
}

/// Download a track's audio into `cache_dir` and return the file path.
///
/// We ask for AAC in an .m4a container because rodio can decode that
/// without ffmpeg. If that format isn't offered and ffmpeg is installed,
/// we let yt-dlp convert whatever it gets to mp3.
pub fn download(bin: &Path, cache_dir: &Path, track: &Track) -> Result<PathBuf, String> {
    if let Some(p) = cached(cache_dir, &track.id) {
        return Ok(p);
    }
    std::fs::create_dir_all(cache_dir).map_err(|e| format!("cache dir: {e}"))?;
    let template = cache_dir.join("%(id)s.%(ext)s");

    let attempt = |extra: &[&str]| -> Result<PathBuf, String> {
        let mut cmd = base(bin);
        cmd.args(extra)
            .arg("-o")
            .arg(&template)
            .args(["--print", "after_move:filepath", "--no-simulate", "--"])
            .arg(track.watch_url());
        let out = run(cmd)?;
        let path = out
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(PathBuf::from)
            .ok_or("yt-dlp didn't say where it saved the file")?;
        if path.is_file() {
            Ok(path)
        } else {
            cached(cache_dir, &track.id).ok_or_else(|| "downloaded file not found".to_string())
        }
    };

    match attempt(&["-f", "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]"]) {
        Ok(p) => Ok(p),
        Err(first) if ffmpeg_available() => {
            attempt(&["-f", "bestaudio/best", "-x", "--audio-format", "mp3"])
                .map_err(|second| format!("{first} / {second}"))
        }
        Err(first) => Err(format!("{first} (installing ffmpeg may help)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_search() {
        let v: Value = serde_json::from_str(
            r#"{"entries":[
                {"id":"dQw4w9WgXcQ","title":"Never Gonna Give You Up","channel":"Rick Astley","duration":213.0},
                {"id":"UCuAXFkgsw1L7xaCfnd5JJOw","title":"a channel"}
            ]}"#,
        )
        .unwrap();
        let t = parse_flat_search(&v);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].artist, "Rick Astley");
        assert_eq!(t[0].duration_secs, Some(213));
    }
}

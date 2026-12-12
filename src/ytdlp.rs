//! Everything that shells out to yt-dlp.
//!
//! yt-dlp does the hard part of YouTube: deciphering stream signatures,
//! PO tokens, the JS challenge, picking formats.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::track::Track;

#[cfg(windows)]
const EXE: &str = "yt-dlp.exe";
#[cfg(not(windows))]
const EXE: &str = "yt-dlp";

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Find yt-dlp: next to our own executable first (so you can ship them
/// together), then on PATH.
pub fn binary() -> Option<PathBuf> {
    if let Some(local) = exe_dir().map(|d| d.join(EXE)).filter(|p| p.is_file()) {
        return Some(local);
    }
    let ok = plain_command(Path::new(EXE))
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok.then(|| PathBuf::from(EXE))
}

pub fn ffmpeg_available() -> bool {
    plain_command(Path::new("ffmpeg"))
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// A Command that won't flash a console window on Windows.
pub fn plain_command(bin: &Path) -> Command {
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

/// yt-dlp invocation with the flags we always want.
pub fn base_command(bin: &Path) -> Command {
    let mut cmd = plain_command(bin);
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
    if let Some(deno) = exe_dir()
        .map(|d| d.join(if cfg!(windows) { "deno.exe" } else { "deno" }))
        .filter(|p| p.is_file())
    {
        cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
    }
    cmd.stdin(Stdio::null());
    cmd
}

/// The most useful line of yt-dlp's error output.
pub fn last_error_line(err: &str) -> String {
    err.lines()
        .rev()
        .find(|l| l.contains("ERROR"))
        .or_else(|| err.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("yt-dlp failed")
        .trim()
        .trim_start_matches("ERROR: ")
        .to_string()
}

fn run(mut cmd: Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("couldn't run yt-dlp: {e}"))?;
    if !out.status.success() {
        return Err(last_error_line(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Fallback search: plain YouTube search through yt-dlp.
pub fn search(bin: &Path, query: &str, limit: usize) -> Result<Vec<Track>, String> {
    let mut cmd = base_command(bin);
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
            let thumbnail = e
                .get("thumbnails")
                .and_then(Value::as_array)
                .and_then(|a| a.last())
                .and_then(|t| t.get("url"))
                .and_then(Value::as_str)
                .map(str::to_string);
            Some(Track { id, title, artist, album: None, duration_secs, thumbnail, album_id: None })
        })
        .collect()
}

/// Album songs through yt-dlp (fallback when the YT Music page can't be read).
pub fn album(bin: &Path, browse_id: &str) -> Result<(crate::track::Album, Vec<Track>), String> {
    let mut cmd = base_command(bin);
    cmd.args(["--flat-playlist", "-J", "--"])
        .arg(format!("https://music.youtube.com/browse/{browse_id}"));
    let json = run(cmd)?;
    let v: Value = serde_json::from_str(&json).map_err(|e| format!("bad yt-dlp output: {e}"))?;
    let title = v.get("title").and_then(Value::as_str).unwrap_or("").trim_start_matches("Album - ").to_string();
    let artist = ["channel", "uploader", "artist"]
        .iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let mut tracks = parse_flat_search(&v);
    for t in &mut tracks {
        if t.artist.is_empty() || t.artist == "NA" {
            t.artist = artist.clone();
        }
        t.album = Some(title.clone());
        t.album_id = Some(browse_id.to_string());
    }
    if tracks.is_empty() {
        return Err("no songs found".into());
    }
    let album = crate::track::Album {
        browse_id: browse_id.to_string(),
        title,
        artist,
        kind: "Album".into(),
        year: String::new(),
        thumbnail: None,
    };
    Ok((album, tracks))
}

/// Pull an 11-character video id out of a YouTube / YT Music link.
pub fn video_id_from_link(s: &str) -> Option<String> {
    let s = s.trim();
    if !(s.contains("youtube.com") || s.contains("youtu.be")) {
        return None;
    }
    let after = if let Some(i) = s.find("v=") {
        &s[i + 2..]
    } else if let Some(i) = s.find("youtu.be/") {
        &s[i + 9..]
    } else if let Some(i) = s.find("/shorts/") {
        &s[i + 8..]
    } else {
        return None;
    };
    let id: String = after
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (id.len() == 11).then_some(id)
}

/// Look up one video's title / artist / length (for pasted links).
pub fn lookup(bin: &Path, id: &str) -> Result<Track, String> {
    let mut cmd = base_command(bin);
    cmd.args(["--skip-download", "--print", "%(title)s\t%(artist,uploader)s\t%(duration)s\t%(album)s", "--"])
        .arg(format!("https://www.youtube.com/watch?v={id}"));
    let out = run(cmd)?;
    let line = out.lines().find(|l| !l.trim().is_empty()).ok_or("no info")?;
    let f: Vec<&str> = line.split('\t').collect();
    let clean = |s: Option<&&str>| {
        s.map(|v| v.trim())
            .filter(|v| !v.is_empty() && *v != "NA")
            .map(str::to_string)
    };
    Ok(Track {
        id: id.to_string(),
        title: clean(f.first()).unwrap_or_else(|| id.to_string()),
        artist: clean(f.get(1)).unwrap_or_default(),
        album: clean(f.get(3)),
        duration_secs: clean(f.get(2)).and_then(|d| d.parse::<f64>().ok()).map(|d| d as u64),
        thumbnail: None,
        album_id: None,
    })
}

/// "Artist - Title" made safe as a file name on Windows and Linux.
pub fn file_stem(track: &Track) -> String {
    let raw = if track.artist.is_empty() {
        track.title.clone()
    } else {
        format!("{} - {}", track.artist, track.title)
    };
    let s: String = raw
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c })
        .collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s: String = s.chars().take(120).collect();
    let s = s.trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() { track.id.clone() } else { s }
}

/// Download a song into `dir` (the user pressed "download").
pub fn download(bin: &Path, dir: &Path, track: &Track) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("folder: {e}"))?;
    let template = dir.join(format!("{}.%(ext)s", file_stem(track).replace('%', "%%")));

    let attempt = |extra: &[&str]| -> Result<PathBuf, String> {
        let mut cmd = base_command(bin);
        cmd.args(extra)
            .arg("-o")
            .arg(&template)
            .args(["--print", "after_move:filepath", "--no-simulate", "--"])
            .arg(track.watch_url());
        let out = run(cmd)?;
        out.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "yt-dlp didn't say where it saved the file".to_string())
    };

    match attempt(&["-f", "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]"]) {
        Ok(p) => Ok(p),
        Err(first) if ffmpeg_available() => {
            attempt(&["-f", "bestaudio/best", "-x", "--audio-format", "mp3"])
                .map_err(|second| format!("{first} / {second}"))
        }
        Err(first) => Err(first),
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

    #[test]
    fn ids_from_links() {
        assert_eq!(
            video_id_from_link("https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=x").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(video_id_from_link("https://youtu.be/dQw4w9WgXcQ?t=3").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(video_id_from_link("never gonna"), None);
    }

    #[test]
    fn safe_file_names() {
        let t = Track {
            id: "x".into(),
            title: "What? / Why: \"Now\"".into(),
            artist: "AC/DC".into(),
            album: None,
            duration_secs: None,
            thumbnail: None,
            album_id: None,
        };
        assert_eq!(file_stem(&t), "AC DC - What Why Now");
    }
}

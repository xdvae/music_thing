//! A small log of playback problems: why a song couldn't get a stream link,
//! or why a download stopped. Kept in memory (shown in Settings → playback
//! log) and in `playback.log` in the data folder, so problems on a phone can
//! be seen without any developer tools.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::Mutex;

static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

pub fn log(msg: &str) {
    let line = format!("{}  {msg}", chrono::Local::now().format("%H:%M:%S"));
    {
        let mut l = LINES.lock().unwrap_or_else(|e| e.into_inner());
        l.push_back(line.clone());
        while l.len() > 40 {
            l.pop_front();
        }
    }
    if let Some(d) = directories::ProjectDirs::from("", "", "tunebox") {
        let p = d.data_dir().join("playback.log");
        // keep the file small: start over past 200 KB
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 200_000) {
            let _ = std::fs::remove_file(&p);
        }
        let _ = std::fs::create_dir_all(d.data_dir());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{} {line}", chrono::Local::now().format("%Y-%m-%d"));
        }
    }
}

/// The most recent lines, newest last.
pub fn recent() -> Vec<String> {
    LINES.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
}

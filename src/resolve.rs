//! Finds the direct audio link of a song *before* you press play.
//!
//! Most of the wait before a song starts is yt-dlp starting up and working out
//! YouTube's stream link (page fetch, JS challenge). That part is done here in
//! the background for songs you're likely to play next: the top search
//! results, whatever you hover, and the next song in the queue. When you
//! press play, the link is ready and the audio is fetched directly over HTTP,
//! so playback starts in well under a second.
//!
//! Links stay valid for a few hours; they're kept in memory only.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ytdlp;

#[derive(Clone, Debug)]
pub struct Resolved {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub size: Option<u64>,
    /// Unix time the link stops working.
    pub expires: u64,
    /// YouTube's loudness measure, for "even out songs".
    pub loudness_db: Option<f64>,
    /// Which YouTube app the link was asked for as (or "yt-dlp").
    pub client: String,
}

impl Resolved {
    fn fresh(&self) -> bool {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        self.expires > now + 120
    }
}

struct Inner {
    ready: HashMap<String, Resolved>,
    queue: VecDeque<String>,
    busy: HashSet<String>,
    failed: HashSet<String>,
}

pub struct Resolver {
    inner: Mutex<Inner>,
    wake: Condvar,
    format: Mutex<String>,
}

const BATCH: usize = 3;

impl Resolver {
    pub fn new(bin: Option<PathBuf>, format: String) -> Arc<Self> {
        let r = Arc::new(Self {
            inner: Mutex::new(Inner { ready: HashMap::new(), queue: VecDeque::new(), busy: HashSet::new(), failed: HashSet::new() }),
            wake: Condvar::new(),
            format: Mutex::new(format),
        });
        // A few workers: the fast lookup takes a few hundred ms, so these
        // keep up with hovering and scrolling. (yt-dlp, when there is one,
        // is only for links the fast lookup can't get.)
        for _ in 0..3 {
            let r2 = r.clone();
            let bin = bin.clone();
            std::thread::spawn(move || r2.worker(bin));
        }
        r
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A ready, unexpired link for this song.
    pub fn get(&self, id: &str) -> Option<Resolved> {
        self.lock().ready.get(id).filter(|r| r.fresh()).cloned()
    }

    /// Ask for links. `urgent` ones jump the queue.
    pub fn want(&self, ids: &[String], urgent: bool) {
        let mut g = self.lock();
        let mut added = false;
        for id in ids.iter().rev() {
            if g.ready.get(id).is_some_and(|r| r.fresh()) || g.busy.contains(id) || g.failed.contains(id) {
                continue;
            }
            if let Some(i) = g.queue.iter().position(|q| q == id) {
                if !urgent {
                    continue;
                }
                g.queue.remove(i);
            }
            if urgent {
                g.queue.push_front(id.clone());
            } else {
                g.queue.push_back(id.clone());
            }
            added = true;
        }
        // Don't let a long backlog build up from scrolling around.
        g.queue.truncate(24);
        drop(g);
        if added {
            self.wake.notify_all();
        }
    }

    /// Drop everything (e.g. the audio quality setting changed).
    pub fn reset(&self, format: String) {
        *self.format.lock().unwrap_or_else(|e| e.into_inner()) = format;
        let mut g = self.lock();
        g.ready.clear();
        g.queue.clear();
        g.failed.clear();
    }

    pub fn forget(&self, id: &str) {
        self.lock().ready.remove(id);
    }

    fn worker(self: Arc<Self>, bin: Option<PathBuf>) {
        loop {
            let batch: Vec<String> = {
                let mut g = self.lock();
                while g.queue.is_empty() {
                    g = self.wake.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                let n = g.queue.len().min(BATCH);
                let b: Vec<String> = g.queue.drain(..n).collect();
                for id in &b {
                    g.busy.insert(id.clone());
                }
                b
            };
            let format = self.format.lock().unwrap_or_else(|e| e.into_inner()).clone();
            // Fast path first (one HTTP request per song, like Mochy);
            // whatever fails goes through yt-dlp.
            let data_saver = format.starts_with("worst");
            let mut slow = Vec::new();
            for id in &batch {
                match crate::innertube::resolve(id, data_saver) {
                    Ok(r) => {
                        self.lock().ready.insert(id.clone(), r);
                    }
                    Err(_) => slow.push(id.clone()),
                }
            }
            if let (false, Some(bin)) = (slow.is_empty(), &bin) {
                self.run_batch(bin, &slow, &format);
            }
            let mut g = self.lock();
            for id in &batch {
                g.busy.remove(id);
                if !g.ready.contains_key(id) {
                    g.failed.insert(id.clone());
                }
            }
        }
    }

    /// One yt-dlp process for several songs; lines come back as each finishes.
    fn run_batch(&self, bin: &std::path::Path, ids: &[String], format: &str) {
        let mut cmd = ytdlp::base_command(bin);
        cmd.args([
            "-i",
            "-f",
            format,
            "--print",
            "%(id)s\t%(url)s\t%(filesize,filesize_approx)s\t%(http_headers)j",
            "--",
        ]);
        for id in ids {
            cmd.arg(format!("https://www.youtube.com/watch?v={id}"));
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else { return };
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((id, r)) = parse_line(&line) {
                    self.lock().ready.insert(id, r);
                }
            }
        }
        let _ = child.wait();
    }
}

fn parse_line(line: &str) -> Option<(String, Resolved)> {
    let mut f = line.splitn(4, '\t');
    let id = f.next()?.trim().to_string();
    let url = f.next()?.trim().to_string();
    if id.len() != 11 || !url.starts_with("http") {
        return None;
    }
    let size = f.next().and_then(|s| s.trim().parse::<f64>().ok()).map(|v| v as u64);
    let headers = f
        .next()
        .and_then(|h| serde_json::from_str::<HashMap<String, String>>(h.trim()).ok())
        .map(|m| m.into_iter().collect())
        .unwrap_or_default();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let expires = url
        .split(['?', '&'])
        .find_map(|kv| kv.strip_prefix("expire="))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(now + Duration::from_secs(3 * 3600).as_secs());
    Some((id, Resolved { url, headers, size, expires, loudness_db: None, client: "yt-dlp".into() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_print_line() {
        let l = "dQw4w9WgXcQ\thttps://rr1.googlevideo.com/videoplayback?expire=4102444800&itag=140\t3433123\t{\"User-Agent\": \"UA\"}";
        let (id, r) = parse_line(l).unwrap();
        assert_eq!(id, "dQw4w9WgXcQ");
        assert_eq!(r.size, Some(3433123));
        assert_eq!(r.expires, 4102444800);
        assert_eq!(r.headers, vec![("User-Agent".to_string(), "UA".to_string())]);
        assert!(r.fresh());
        assert!(parse_line("NA\tNA\tNA\tNA").is_none());
    }
}

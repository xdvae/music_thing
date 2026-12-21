//! Bring your Spotify songs over.
//!
//! Three ways in, none of which need tunebox to pretend to be Spotify:
//!
//! 1. **A playlist or album link** — read from Spotify's public embed page
//!    (the first ~100 songs). Liked songs aren't public, but in Spotify you
//!    can select them all (Ctrl+A) and drag them into a playlist.
//! 2. **A file** — Spotify's own "Download your data" export
//!    (`YourLibrary.json`, `Playlist1.json`), an Exportify CSV, or a plain
//!    text list of "Artist - Title" lines.
//! 3. **Sign in with your own Spotify app** — OAuth with PKCE using a client
//!    id the user creates (free) at developer.spotify.com, which reads every
//!    liked song. (Some apps borrow Spotify's own client id for this; that's
//!    against Spotify's terms, so tunebox doesn't.)
//!
//! Each song is then looked up on YouTube Music and the best match (title,
//! artist and length) is added to Liked songs.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::track::Track;

/// A song as Spotify knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: Option<u64>,
}

/// One import, shared between the worker threads and the UI.
#[derive(Default)]
pub struct Job {
    pub stop: AtomicBool,
    pub done_count: AtomicUsize,
    pub found_count: AtomicUsize,
    /// Lookups that failed because YouTube Music couldn't be reached.
    pub error_count: AtomicUsize,
    pub state: Mutex<JobState>,
}

#[derive(Default)]
pub struct JobState {
    /// What we're importing ("Liked songs", the playlist name…).
    pub name: String,
    pub phase: Phase,
    pub total: usize,
    /// Matches, in the source's order.
    pub results: Vec<Option<Track>>,
    pub missed: Vec<Wanted>,
    /// Set once the UI has put the results in Liked songs.
    pub applied: bool,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub enum Phase {
    #[default]
    Reading,
    /// Waiting for the user to approve in the browser.
    SigningIn,
    Matching,
    Done,
    Failed(String),
}

impl Job {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, JobState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn fail(&self, e: impl Into<String>) {
        self.lock().phase = Phase::Failed(e.into());
    }
}

pub const REDIRECT_PORT: u16 = 5588;
pub const REDIRECT_URI: &str = "http://127.0.0.1:5588/callback";

/// Where the songs come from.
pub enum Source {
    Link(String),
    File(std::path::PathBuf),
    /// A file's contents, already read (the phone's file picker hands these over).
    Text { name: String, text: String },
    Account { client_id: String },
}

/// Start an import in the background. `repaint` is called whenever there's
/// progress to show.
pub fn start(source: Source, repaint: impl Fn() + Send + Sync + 'static) -> Arc<Job> {
    let job = Arc::new(Job::default());
    let j = job.clone();
    let repaint = Arc::new(repaint);
    std::thread::spawn(move || {
        let r = repaint.clone();
        let got = match source {
            Source::Link(url) => from_link(&url),
            Source::File(p) => std::fs::read(&p)
                .map_err(|e| format!("couldn't open the file: {e}"))
                .and_then(|b| from_file(&String::from_utf8_lossy(&b), &p.display().to_string())),
            Source::Text { name, text } => from_file(&text, &name),
            Source::Account { client_id } => {
                j.lock().phase = Phase::SigningIn;
                r();
                from_account(client_id.trim(), &j)
            }
        };
        match got {
            Ok((name, songs)) if !songs.is_empty() => {
                {
                    let mut s = j.lock();
                    s.name = name;
                    s.total = songs.len();
                    s.results = vec![None; songs.len()];
                    s.phase = Phase::Matching;
                }
                r();
                match_all(&j, songs, r.clone());
            }
            Ok(_) => j.fail("didn't find any songs there"),
            Err(e) => j.fail(e),
        }
        repaint();
    });
    job
}

// ---------- matching ----------

fn match_all(job: &Arc<Job>, songs: Vec<Wanted>, repaint: Arc<impl Fn() + Send + Sync + 'static>) {
    let songs = Arc::new(songs);
    let next = Arc::new(AtomicUsize::new(0));
    let workers: Vec<_> = (0..3)
        .map(|_| {
            let (job, songs, next, repaint) = (job.clone(), songs.clone(), next.clone(), repaint.clone());
            std::thread::spawn(move || {
                loop {
                    if job.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(w) = songs.get(i) else { return };
                    let hit = match find_on_youtube(w) {
                        Ok(h) => h,
                        Err(()) => {
                            job.error_count.fetch_add(1, Ordering::Relaxed);
                            None
                        }
                    };
                    {
                        let mut s = job.lock();
                        match &hit {
                            Some(t) => {
                                s.results[i] = Some(t.clone());
                                job.found_count.fetch_add(1, Ordering::Relaxed);
                            }
                            None => s.missed.push(w.clone()),
                        }
                    }
                    job.done_count.fetch_add(1, Ordering::Relaxed);
                    repaint();
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    let errors = job.error_count.load(Ordering::Relaxed);
    let mut st = job.lock();
    st.phase = if errors > 0 && errors == st.total && !job.stop.load(Ordering::Relaxed) {
        Phase::Failed("couldn't reach YouTube Music — check your internet connection and try again".into())
    } else {
        Phase::Done
    };
}

pub(crate) fn find_on_youtube(w: &Wanted) -> Result<Option<Track>, ()> {
    let first_artist = w.artist.split([',', '&']).next().unwrap_or("").trim();
    let q = format!("{} {}", w.title, first_artist);
    let mut results = Vec::new();
    for attempt in 0..2 {
        match crate::ytmusic::search(&q) {
            Ok(r) => {
                results = r;
                break;
            }
            Err(_) if attempt == 0 => std::thread::sleep(Duration::from_millis(800)),
            Err(_) => return Err(()),
        }
    }
    Ok(best_match(w, &results))
}

/// Lowercase words, without punctuation or "feat." noise.
fn words(s: &str) -> Vec<String> {
    let cut = s.to_lowercase();
    // drop "(feat. …)", "- remastered 2011" and the like
    let cut = cut.split(" - ").next().unwrap_or(&cut).to_string();
    cut.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !matches!(*w, "feat" | "ft" | "the" | "a" | "remastered" | "remaster" | "version"))
        .map(str::to_string)
        .collect()
}

fn overlap(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let hits = a.iter().filter(|w| b.contains(w)).count();
    hits as f32 / a.len().max(1) as f32
}

/// Pick the YouTube Music result that best matches the Spotify song.
pub fn best_match(w: &Wanted, results: &[Track]) -> Option<Track> {
    let tw = words(&w.title);
    let aw = words(&w.artist);
    let mut best: Option<(f32, &Track)> = None;
    for (rank, t) in results.iter().take(8).enumerate() {
        let title = overlap(&tw, &words(&t.title));
        let artist = overlap(&aw, &words(&t.artist)).max(overlap(&aw, &words(&t.title)) * 0.7);
        let mut score = title * 2.0 + artist * 1.5 - rank as f32 * 0.08;
        if let (Some(a), Some(b)) = (w.duration_secs, t.duration_secs) {
            let diff = a.abs_diff(b);
            score += if diff <= 3 { 0.6 } else if diff <= 10 { 0.3 } else if diff > 40 { -0.8 } else { 0.0 };
        }
        if title < 0.34 {
            continue; // not the same song
        }
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, t));
        }
    }
    best.filter(|(s, _)| *s >= 1.2).map(|(_, t)| t.clone())
}

// ---------- 1. a link ----------

/// Turn any Spotify playlist/album link (or `spotify:playlist:…` uri) into
/// ("playlist" | "album", id).
pub fn parse_link(s: &str) -> Option<(&'static str, String)> {
    let s = s.trim();
    for kind in ["playlist", "album", "track"] {
        let id = if let Some(rest) = s.strip_prefix(&format!("spotify:{kind}:")) {
            rest
        } else if let Some(i) = s.find(&format!("/{kind}/")) {
            &s[i + kind.len() + 2..]
        } else {
            continue;
        };
        let id: String = id.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if id.len() >= 10 {
            let k = match kind {
                "playlist" => "playlist",
                "album" => "album",
                _ => "track",
            };
            return Some((k, id));
        }
    }
    None
}

pub(crate) fn from_link(url: &str) -> Result<(String, Vec<Wanted>), String> {
    let (kind, id) = parse_link(url).ok_or("that doesn't look like a Spotify playlist or album link")?;
    let page = format!("https://open.spotify.com/embed/{kind}/{id}");
    let mut resp = crate::net::agent()
        .get(&page)
        .header("Accept-Language", "en")
        .call()
        .map_err(|e| format!("couldn't reach Spotify: {e}"))?;
    let html = resp.body_mut().with_config().limit(8 * 1024 * 1024).read_to_string().map_err(|e| e.to_string())?;
    parse_embed(&html).ok_or_else(|| "couldn't read that page — is the playlist public?".to_string())
}

/// Read the song list out of an embed page's `__NEXT_DATA__` JSON.
pub fn parse_embed(html: &str) -> Option<(String, Vec<Wanted>)> {
    let start = html.find("id=\"__NEXT_DATA__\"")?;
    let json_start = html[start..].find('>')? + start + 1;
    let json_end = html[json_start..].find("</script>")? + json_start;
    let v: Value = serde_json::from_str(&html[json_start..json_end]).ok()?;
    let entity = find_key(&v, "entity")?;
    let name = entity.get("name").or(entity.get("title")).and_then(Value::as_str).unwrap_or("Spotify playlist").to_string();
    let list = entity.get("trackList").and_then(Value::as_array)?;
    let album = if entity.get("type").and_then(Value::as_str) == Some("album") { name.clone() } else { String::new() };
    let songs = list
        .iter()
        .filter_map(|t| {
            let title = t.get("title")?.as_str()?.to_string();
            let artist = t.get("subtitle").and_then(Value::as_str).unwrap_or("").replace('\u{a0}', " ");
            let duration_secs = t.get("duration").and_then(Value::as_u64).map(|ms| ms / 1000);
            Some(Wanted { title, artist, album: album.clone(), duration_secs })
        })
        .collect();
    Some((name, songs))
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

// ---------- 2. a file ----------

/// Read songs from a Spotify data export (JSON), an Exportify CSV, or plain
/// "Artist - Title" lines.
pub fn from_file(text: &str, path: &str) -> Result<(String, Vec<Wanted>), String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with(['{', '[']) {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("couldn't read the JSON: {e}"))?;
        // YourLibrary.json: { "tracks": [ { artist, album, track, uri } ] }
        if let Some(list) = v.get("tracks").and_then(Value::as_array) {
            let songs = list
                .iter()
                .filter_map(|t| {
                    Some(Wanted {
                        title: t.get("track")?.as_str()?.to_string(),
                        artist: t.get("artist").and_then(Value::as_str).unwrap_or("").to_string(),
                        album: t.get("album").and_then(Value::as_str).unwrap_or("").to_string(),
                        duration_secs: None,
                    })
                })
                .collect();
            return Ok(("Liked songs".into(), songs));
        }
        // Playlist1.json: { "playlists": [ { name, items: [ { track: { trackName, artistName, albumName } } ] } ] }
        if let Some(pls) = v.get("playlists").and_then(Value::as_array) {
            let songs: Vec<Wanted> = pls
                .iter()
                .flat_map(|p| p.get("items").and_then(Value::as_array).cloned().unwrap_or_default())
                .filter_map(|it| {
                    let t = it.get("track")?;
                    Some(Wanted {
                        title: t.get("trackName")?.as_str()?.to_string(),
                        artist: t.get("artistName").and_then(Value::as_str).unwrap_or("").to_string(),
                        album: t.get("albumName").and_then(Value::as_str).unwrap_or("").to_string(),
                        duration_secs: None,
                    })
                })
                .collect();
            let name = if pls.len() == 1 { pls[0].get("name").and_then(Value::as_str).unwrap_or("Playlist").to_string() } else { format!("{} playlists", pls.len()) };
            return Ok((name, dedupe(songs)));
        }
        return Err("this JSON isn't a Spotify library or playlist export".into());
    }

    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next().unwrap_or("");
    let header = csv_row(first);
    let col = |names: &[&str]| header.iter().position(|h| names.iter().any(|n| h.eq_ignore_ascii_case(n)));
    let name = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Imported".into());
    if let Some(ti) = col(&["Track Name", "track", "title", "name"]) {
        let ai = col(&["Artist Name(s)", "Artist Name", "artist", "artists"]);
        let al = col(&["Album Name", "album"]);
        let du = col(&["Duration (ms)", "duration_ms"]);
        let songs = lines
            .map(csv_row)
            .filter_map(|r| {
                let title = r.get(ti)?.trim().to_string();
                (!title.is_empty()).then(|| Wanted {
                    title,
                    artist: ai.and_then(|i| r.get(i)).map(|s| s.replace(';', ", ")).unwrap_or_default(),
                    album: al.and_then(|i| r.get(i)).cloned().unwrap_or_default(),
                    duration_secs: du.and_then(|i| r.get(i)).and_then(|s| s.trim().parse::<u64>().ok()).map(|ms| ms / 1000),
                })
            })
            .collect();
        return Ok((name, songs));
    }
    // plain text: "Artist - Title" (or just a title) per line
    let songs = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| match l.split_once(" - ") {
            Some((a, t)) => Wanted { title: t.trim().into(), artist: a.trim().into(), album: String::new(), duration_secs: None },
            None => Wanted { title: l.into(), artist: String::new(), album: String::new(), duration_secs: None },
        })
        .collect();
    Ok((name, songs))
}

fn dedupe(v: Vec<Wanted>) -> Vec<Wanted> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|w| seen.insert((w.title.to_lowercase(), w.artist.to_lowercase()))).collect()
}

/// One CSV line → fields (handles "quoted, fields" and "" escapes).
fn csv_row(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

// ---------- 3. your own Spotify app ----------

fn b64url(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |a, (i, b)| a | (*b as u32) << (16 - 8 * i));
        let len = chunk.len() + 1;
        for i in 0..len {
            s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    s
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The PKCE pair: (verifier, challenge).
pub fn pkce() -> (String, String) {
    let verifier: String = (0..64)
        .map(|_| {
            let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
            t[fastrand::usize(..t.len())] as char
        })
        .collect();
    let hash = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    let challenge = b64url(hash.as_ref());
    (verifier, challenge)
}

fn from_account(client_id: &str, job: &Arc<Job>) -> Result<(String, Vec<Wanted>), String> {
    if client_id.len() < 16 || !client_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("paste the Client ID of your Spotify app first".into());
    }
    let listener = TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|e| format!("couldn't listen on port {REDIRECT_PORT}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (verifier, challenge) = pkce();
    let state = format!("{:016x}", fastrand::u64(..));
    let url = format!(
        "https://accounts.spotify.com/authorize?client_id={client_id}&response_type=code&redirect_uri={}&code_challenge_method=S256&code_challenge={challenge}&scope=user-library-read&state={state}",
        enc(REDIRECT_URI)
    );
    crate::settings::open_url(&url);

    // wait (up to 5 minutes) for the browser to come back with a code
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    let code = loop {
        if job.stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        if std::time::Instant::now() > deadline {
            return Err("sign-in timed out".into());
        }
        match listener.accept() {
            Ok((mut sock, _)) => {
                let _ = sock.set_nonblocking(false);
                let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                let mut first = String::new();
                let _ = BufReader::new(&sock).read_line(&mut first);
                let target = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
                let param = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(str::to_string);
                if !target.starts_with("/callback") {
                    let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    continue;
                }
                if param("state").as_deref() != Some(state.as_str()) {
                    // not our sign-in (an old tab?): ignore it and keep waiting
                    let _ = sock.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
                    continue;
                }
                let ok = param("code").is_some();
                let body = if ok {
                    "<html><body style='background:#0e0e10;color:#eee;font-family:monospace;padding:40px'>[ tunebox ] signed in — you can close this tab and go back to the app.</body></html>"
                } else {
                    "<html><body style='background:#0e0e10;color:#eee;font-family:monospace;padding:40px'>[ tunebox ] sign-in was cancelled.</body></html>"
                };
                let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
                if let Some(e) = param("error") {
                    return Err(format!("Spotify said: {e}"));
                }
                if ok {
                    break param("code").unwrap_or_default();
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(150)),
            Err(e) => return Err(e.to_string()),
        }
    };
    job.lock().phase = Phase::Reading;

    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={client_id}&code_verifier={verifier}",
        enc(&code),
        enc(REDIRECT_URI)
    );
    let mut resp = crate::net::agent()
        .post("https://accounts.spotify.com/api/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(form.as_bytes())
        .map_err(|e| format!("Spotify sign-in failed: {e}"))?;
    let tok: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    let token = tok.get("access_token").and_then(Value::as_str).ok_or("Spotify didn't give a token")?.to_string();

    let mut songs = Vec::new();
    let mut next = Some("https://api.spotify.com/v1/me/tracks?limit=50".to_string());
    while let Some(url) = next.take() {
        if job.stop.load(Ordering::Relaxed) {
            break;
        }
        let mut resp = crate::net::agent()
            .get(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .call()
            .map_err(|e| format!("couldn't read liked songs: {e}"))?;
        let page: Value = resp.body_mut().with_config().limit(16 * 1024 * 1024).read_json().map_err(|e| e.to_string())?;
        songs.extend(parse_saved_tracks(&page));
        job.lock().total = page.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;
        next = page.get("next").and_then(Value::as_str).map(str::to_string);
    }
    Ok(("Liked songs".into(), songs))
}

/// One page of `/v1/me/tracks`.
pub fn parse_saved_tracks(page: &Value) -> Vec<Wanted> {
    page.get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|it| {
                    let t = it.get("track")?;
                    let artists: Vec<&str> = t.get("artists")?.as_array()?.iter().filter_map(|a| a.get("name")?.as_str()).collect();
                    Some(Wanted {
                        title: t.get("name")?.as_str()?.to_string(),
                        artist: artists.join(", "),
                        album: t.pointer("/album/name").and_then(Value::as_str).unwrap_or("").to_string(),
                        duration_secs: t.get("duration_ms").and_then(Value::as_u64).map(|ms| ms / 1000),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str, title: &str, artist: &str, d: u64) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(), album: None, duration_secs: Some(d), thumbnail: None, album_id: None }
    }

    #[test]
    fn links() {
        assert_eq!(parse_link("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc"), Some(("playlist", "37i9dQZF1DXcBWIGoYBM5M".into())));
        assert_eq!(parse_link("https://open.spotify.com/intl-de/album/4aawyAB9vmqN3uQ7FjRGTy"), Some(("album", "4aawyAB9vmqN3uQ7FjRGTy".into())));
        assert_eq!(parse_link("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"), Some(("playlist", "37i9dQZF1DXcBWIGoYBM5M".into())));
        assert_eq!(parse_link("https://example.com"), None);
    }

    #[test]
    fn reads_exports() {
        let lib = r#"{"tracks":[{"artist":"Daft Punk","album":"Discovery","track":"One More Time","uri":"spotify:track:x"}],"albums":[]}"#;
        let (n, s) = from_file(lib, "YourLibrary.json").unwrap();
        assert_eq!(n, "Liked songs");
        assert_eq!(s[0].title, "One More Time");
        let csv = "\u{feff}\"Track URI\",\"Track Name\",\"Album Name\",\"Artist Name(s)\",\"Duration (ms)\"\n\"spotify:track:1\",\"Hello, World\",\"Al\",\"A;B\",\"215000\"\n";
        let (n, s) = from_file(csv, "/x/My Mix.csv").unwrap();
        assert_eq!(n, "My Mix");
        assert_eq!(s[0], Wanted { title: "Hello, World".into(), artist: "A, B".into(), album: "Al".into(), duration_secs: Some(215) });
        let (_, s) = from_file("Queen - Bohemian Rhapsody\nYellow\n", "list.txt").unwrap();
        assert_eq!(s[0].artist, "Queen");
        assert_eq!(s[1].title, "Yellow");
        let pl = r#"{"playlists":[{"name":"Gym","items":[{"track":{"trackName":"Lose Yourself","artistName":"Eminem","albumName":"8 Mile"}}]}]}"#;
        let (n, s) = from_file(pl, "Playlist1.json").unwrap();
        assert_eq!((n.as_str(), s[0].artist.as_str()), ("Gym", "Eminem"));
    }

    #[test]
    fn reads_embed_page() {
        let html = r#"<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"type":"playlist","name":"Chill","trackList":[{"uri":"spotify:track:1","title":"Sunflower","subtitle":"Post Malone,\u00a0Swae Lee","duration":158040}]}}}}}}</script></html>"#;
        let (n, s) = parse_embed(html).unwrap();
        assert_eq!(n, "Chill");
        assert_eq!(s[0].artist, "Post Malone, Swae Lee");
        assert_eq!(s[0].duration_secs, Some(158));
    }

    #[test]
    fn saved_tracks_page() {
        let v: Value = serde_json::from_str(r#"{"items":[{"track":{"name":"Blinding Lights","artists":[{"name":"The Weeknd"}],"album":{"name":"After Hours"},"duration_ms":200040}}],"total":1,"next":null}"#).unwrap();
        let s = parse_saved_tracks(&v);
        assert_eq!(s[0].artist, "The Weeknd");
        assert_eq!(s[0].duration_secs, Some(200));
    }

    #[test]
    fn matching_prefers_the_right_song() {
        let w = Wanted { title: "Blinding Lights".into(), artist: "The Weeknd".into(), album: String::new(), duration_secs: Some(200) };
        let r = vec![
            tr("a", "Blinding Lights (Cover)", "Some Kid", 190),
            tr("b", "Blinding Lights", "The Weeknd", 201),
            tr("c", "Save Your Tears", "The Weeknd", 215),
        ];
        assert_eq!(best_match(&w, &r).unwrap().id, "b");
        let none = vec![tr("x", "Totally Different", "Nobody", 100)];
        assert!(best_match(&w, &none).is_none());
    }

    #[test]
    fn pkce_challenge_is_base64url_sha256() {
        // RFC 7636 appendix B example
        let h = ring::digest::digest(&ring::digest::SHA256, b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(b64url(h.as_ref()), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (v, c) = pkce();
        assert_eq!(v.len(), 64);
        assert_eq!(c.len(), 43);
    }
}

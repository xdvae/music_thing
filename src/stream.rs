//! Stream a song straight into memory and play it while it arrives.
//!
//! yt-dlp writes the audio to its stdout (`-o -`), we collect the bytes in a
//! shared in-memory buffer, and the decoder reads from that buffer through
//! [`MemReader`], waiting for more bytes instead of hitting end-of-file.
//! Nothing is written to disk. When the song is over (or you skip), the buffer
//! is dropped.
//!
//! YouTube's .m4a audio keeps its header at the front, so playback can start
//! after the first ~150 KB. While it's still arriving the decoder is opened as
//! *non-seekable* (otherwise it would scan the whole file first); once all of it
//! is in memory, seeking re-opens it as a normal seekable source.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::resolve::Resolved;
use crate::track::Track;
use crate::ytdlp;

/// One song being streamed into memory.
pub struct Stream {
    pub track_id: String,
    data: Mutex<Vec<u8>>,
    grew: Condvar,
    done: AtomicBool,
    failed: AtomicBool,
    cancelled: AtomicBool,
    error: Mutex<Option<String>>,
    children: Mutex<Vec<Child>>,
    loudness: Mutex<Option<f64>>,
}

impl Stream {
    /// YouTube's loudness measure for this song, if known.
    pub fn loudness(&self) -> Option<f64> {
        *self.loudness.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Make room for a song of known size up front (one allocation, no regrowing).
    pub fn reserve(&self, total: usize) {
        let mut d = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let need = total.saturating_sub(d.len());
        d.reserve_exact(need.min(64 << 20));
    }

    pub fn len(&self) -> usize {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
    pub fn is_complete(&self) -> bool {
        self.done.load(Ordering::Acquire) && !self.failed.load(Ordering::Acquire)
    }
    pub fn is_finished(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// A copy of the whole song (only once it's complete), for "download".
    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.is_complete().then(|| self.data.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// Stop yt-dlp and wake up any reader so it ends.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        for mut c in self.children.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.grew.notify_all();
    }

    /// A reader starting at the beginning of the song.
    pub fn reader(self: &Arc<Self>) -> MemReader {
        MemReader { s: self.clone(), pos: 0 }
    }

    /// Wait until at least `min` bytes arrived (or the stream ended).
    /// `Ok(false)` = cancelled.
    pub fn wait_for(&self, min: usize, timeout: Duration) -> Result<bool, String> {
        let deadline = Instant::now() + timeout;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.cancelled.load(Ordering::Acquire) {
                return Ok(false);
            }
            if self.failed.load(Ordering::Acquire) && data.len() < min {
                return Err(self.error().unwrap_or_else(|| "yt-dlp failed".into()));
            }
            if data.len() >= min || (self.done.load(Ordering::Acquire) && !data.is_empty()) {
                return Ok(true);
            }
            if self.done.load(Ordering::Acquire) {
                return Err(self.error().unwrap_or_else(|| "no audio received".into()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("timed out waiting for audio".into());
            }
            data = self.grew.wait_timeout(data, deadline - now).unwrap().0;
        }
    }

    fn finish(&self, error: Option<String>) {
        if let Some(e) = error {
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            self.failed.store(true, Ordering::Release);
        }
        self.done.store(true, Ordering::Release);
        self.grew.notify_all();
    }
}

/// Reads the in-memory song, waiting for bytes that haven't arrived yet.
pub struct MemReader {
    s: Arc<Stream>,
    pos: u64,
}

impl MemReader {
    /// Total size, once everything arrived.
    pub fn total_len(&self) -> Option<u64> {
        self.s.is_complete().then(|| self.s.len() as u64)
    }
}

impl Read for MemReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut stall = Duration::ZERO;
        let mut data = self.s.data.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.s.cancelled.load(Ordering::Acquire) {
                return Ok(0);
            }
            let pos = self.pos as usize;
            if pos < data.len() {
                let n = buf.len().min(data.len() - pos);
                buf[..n].copy_from_slice(&data[pos..pos + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if self.s.done.load(Ordering::Acquire) {
                return Ok(0);
            }
            // Network stalled for a minute: end the song rather than hang.
            if stall > Duration::from_secs(60) {
                return Ok(0);
            }
            let step = Duration::from_millis(250);
            data = self.s.grew.wait_timeout(data, step).unwrap().0;
            stall += step;
        }
    }
}

impl Seek for MemReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let new = match pos {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => match self.total_len() {
                Some(len) => len as i64 + d,
                None => return Err(io::Error::new(io::ErrorKind::Unsupported, "still streaming")),
            },
        };
        if new < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.pos = new as u64;
        Ok(self.pos)
    }
}

/// Start streaming `track` into memory.
///
/// Asks yt-dlp for AAC/.m4a (rodio decodes that natively). If a video has no
/// such format and ffmpeg is installed, yt-dlp's best audio is piped through
/// ffmpeg and turned into mp3 on the fly.
pub fn start(bin: Option<&Path>, track: &Track, format: &str) -> Result<Arc<Stream>, String> {
    let s = new_stream(&track.id);
    let format = format.to_string();
    let bin = bin.map(Path::to_path_buf);
    let url = track.watch_url();
    let id = track.id.clone();
    let st = s.clone();
    std::thread::spawn(move || {
        // 1) The fast way: ask YouTube for the link directly (~0.3 s), then fetch it.
        let fast = crate::innertube::resolve(&id, format.starts_with("worst")).and_then(|link| fetch_direct(&st, &link));
        if fast.is_ok() {
            st.finish(None);
            return;
        }
        if st.cancelled.load(Ordering::Acquire) {
            st.finish(Some("cancelled".into()));
            return;
        }
        if st.len() > 0 {
            // Got part of the song and then the connection broke.
            st.finish(fast.err());
            return;
        }
        // 2) The slow way: yt-dlp pipes the audio to us (not on phones).
        let Some(bin) = bin else {
            st.finish(Some(fast.err().unwrap_or_else(|| "couldn't get this song".into())));
            return;
        };
        let first = pump(&st, ytdlp_cmd(&bin, &url, &format), None);
        let err = match first {
            Ok(()) => None,
            // Nothing arrived and it wasn't us cancelling: try the ffmpeg route.
            Err(e) if st.len() == 0 && !st.cancelled.load(Ordering::Acquire) && ytdlp::ffmpeg_available() => {
                let mut ff = ytdlp::plain_command(Path::new("ffmpeg"));
                ff.args(["-loglevel", "error", "-i", "pipe:0", "-vn", "-f", "mp3", "-b:a", "192k", "pipe:1"]);
                pump(&st, ytdlp_cmd(&bin, &url, "bestaudio/best"), Some(ff))
                    .err()
                    .map(|e2| format!("{e} / {e2}"))
            }
            Err(e) => Some(e),
        };
        if st.cancelled.load(Ordering::Acquire) {
            st.finish(Some("cancelled".into()));
        } else {
            st.finish(err);
        }
    });

    Ok(s)
}

/// Start streaming from a link that was looked up in advance (fast path).
/// The audio comes straight from YouTube's servers in chunks; if that fails
/// before any audio arrived, it falls back to the yt-dlp pipe.
pub fn start_direct(bin: Option<&Path>, track: &Track, link: Resolved, format: &str) -> Arc<Stream> {
    let s = new_stream(&track.id);
    let st = s.clone();
    let bin = bin.map(Path::to_path_buf);
    let url = track.watch_url();
    let format = format.to_string();
    std::thread::spawn(move || {
        let result = fetch_direct(&st, &link);
        let err = match result {
            Ok(()) => None,
            Err(_) if st.cancelled.load(Ordering::Acquire) => Some("cancelled".to_string()),
            Err(e) if st.len() == 0 => match &bin {
                // The link didn't work (expired, blocked…): do it the slow way.
                Some(b) => pump(&st, ytdlp_cmd(b, &url, &format), None).err().map(|e2| format!("{e} / {e2}")),
                None => Some(e),
            },
            Err(e) => Some(e),
        };
        st.finish(err);
    });
    s
}

/// Download the audio in 1 MB pieces with HTTP Range requests (YouTube
/// slows down single huge requests). Bytes are handed to the decoder as they
/// arrive, so playback starts after the first few KB. If a link stops working
/// halfway, a fresh one is asked for and the download carries on from the
/// same byte.
fn fetch_direct(s: &Arc<Stream>, first: &Resolved) -> Result<(), String> {
    const CHUNK: u64 = 1 << 20;
    *s.loudness.lock().unwrap_or_else(|e| e.into_inner()) = first.loudness_db;
    let agent = crate::net::media_agent();
    let mut link = first.clone();
    let mut offset: u64 = 0;
    let mut retries = 0;
    let mut refreshes = 0;
    let mut buf = vec![0u8; 64 * 1024];
    if let Some(size) = link.size {
        s.reserve(size as usize);
    }
    loop {
        if s.cancelled.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        if link.size.is_some_and(|size| offset >= size) {
            return Ok(());
        }
        let end = offset + CHUNK - 1;
        let mut req = agent.get(&link.url).header("Range", &format!("bytes={offset}-{end}"));
        for (k, v) in &link.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let before = offset;
        let res = req.call().map_err(|e| e.to_string()).and_then(|mut resp| {
            let status = resp.status().as_u16();
            let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
            loop {
                if s.cancelled.load(Ordering::Acquire) {
                    return Err("cancelled".into());
                }
                match reader.read(&mut buf) {
                    Ok(0) => return Ok(status),
                    Ok(n) => {
                        s.data.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&buf[..n]);
                        s.grew.notify_all();
                        offset += n as u64;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
        });
        match res {
            Ok(status) => {
                retries = 0;
                let got = offset - before;
                // 200 instead of 206: the server ignored the range and sent
                // the whole file.
                if status == 200 && got > CHUNK {
                    return Ok(());
                }
                if got == 0 || (link.size.is_none() && got < CHUNK) {
                    return if offset > 0 { Ok(()) } else { Err("empty response".into()) };
                }
            }
            Err(e) => {
                if e == "cancelled" {
                    return Err(e);
                }
                retries += 1;
                if retries <= 2 {
                    std::thread::sleep(Duration::from_millis(300 * retries));
                    continue;
                }
                // The link has probably expired or been cut off: get a fresh
                // one and carry on from the same byte.
                if refreshes < 2 && offset > 0 {
                    refreshes += 1;
                    if let Ok(fresh) = crate::innertube::resolve(&s.track_id, false) {
                        if fresh.size == link.size || link.size.is_none() {
                            link = fresh;
                            retries = 0;
                            continue;
                        }
                    }
                }
                crate::diag::log(&format!("{}: stream stopped at {} KB via {} — {e}", s.track_id, offset / 1024, link.client));
                return Err(e);
            }
        }
    }
}

fn new_stream(id: &str) -> Arc<Stream> {
    Arc::new(Stream {
        track_id: id.to_string(),
        data: Mutex::new(Vec::new()),
        grew: Condvar::new(),
        done: AtomicBool::new(false),
        failed: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        error: Mutex::new(None),
        children: Mutex::new(Vec::new()),
        loudness: Mutex::new(None),
    })
}

fn ytdlp_cmd(bin: &Path, url: &str, format: &str) -> Command {
    let mut cmd = ytdlp::base_command(bin);
    cmd.args(["-f", format, "--fixup", "never", "-o", "-", "--"]).arg(url);
    cmd
}

/// Run yt-dlp (optionally piped through ffmpeg) and copy its output into the buffer.
fn pump(s: &Arc<Stream>, mut ytdlp: Command, ffmpeg: Option<Command>) -> Result<(), String> {
    ytdlp.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut yt = ytdlp.spawn().map_err(|e| format!("couldn't run yt-dlp: {e}"))?;
    let yt_err = collect_stderr(yt.stderr.take());
    let yt_out = yt.stdout.take().unwrap();

    match ffmpeg {
        None => {
            s.children.lock().unwrap_or_else(|e| e.into_inner()).push(yt);
            copy_into(s, Box::new(yt_out), yt_err, None)
        }
        Some(mut ff) => {
            ff.stdin(Stdio::from(yt_out)).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut f = match ff.spawn() {
                Ok(f) => f,
                Err(e) => {
                    let _ = yt.kill();
                    return Err(format!("couldn't run ffmpeg: {e}"));
                }
            };
            let ff_err = collect_stderr(f.stderr.take());
            let out = f.stdout.take().unwrap();
            s.children.lock().unwrap_or_else(|e| e.into_inner()).extend([yt, f]);
            copy_into(s, Box::new(out), yt_err, Some(ff_err))
        }
    }
}

fn copy_into(
    s: &Arc<Stream>,
    mut out: Box<dyn Read + Send>,
    yt_err: Arc<Mutex<String>>,
    ff_err: Option<Arc<Mutex<String>>>,
) -> Result<(), String> {
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if s.cancelled.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        match out.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                s.data.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk[..n]);
                s.grew.notify_all();
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    if s.cancelled.load(Ordering::Acquire) {
        return Err("cancelled".into());
    }
    // Wait for the processes and check how they ended.
    let mut ok = true;
    for c in s.children.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
        if let Ok(st) = c.wait() {
            ok &= st.success();
        }
    }
    s.children.lock().unwrap_or_else(|e| e.into_inner()).clear();
    if ok && s.len() > 0 {
        return Ok(());
    }
    // Give the stderr threads a moment to finish.
    std::thread::sleep(Duration::from_millis(50));
    let text = format!(
        "{}\n{}",
        yt_err.lock().unwrap_or_else(|e| e.into_inner()),
        ff_err.map(|e| e.lock().unwrap_or_else(|e| e.into_inner()).clone()).unwrap_or_default()
    );
    Err(ytdlp::last_error_line(&text))
}

fn collect_stderr(e: Option<impl Read + Send + 'static>) -> Arc<Mutex<String>> {
    let buf = Arc::new(Mutex::new(String::new()));
    if let Some(mut e) = e {
        let b = buf.clone();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            *b.lock().unwrap_or_else(|e| e.into_inner()) = s;
        });
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_stream() -> Arc<Stream> {
        Arc::new(Stream {
            track_id: "x".into(),
            data: Mutex::new(Vec::new()),
            grew: Condvar::new(),
            done: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            error: Mutex::new(None),
            children: Mutex::new(Vec::new()),
            loudness: Mutex::new(None),
        })
    }

    #[test]
    fn reader_waits_for_data_then_ends() {
        let s = test_stream();
        let mut r = s.reader();
        let w = s.clone();
        let t = std::thread::spawn(move || {
            for i in 0..5u8 {
                std::thread::sleep(Duration::from_millis(20));
                w.data.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&[i; 100]);
                w.grew.notify_all();
            }
            w.finish(None);
        });
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        t.join().unwrap();
        assert_eq!(all.len(), 500);
        assert_eq!(all[499], 4);
        // Once complete it's seekable from the end.
        assert_eq!(r.seek(SeekFrom::End(-10)).unwrap(), 490);
    }

    #[test]
    fn cancel_ends_reader() {
        let s = test_stream();
        let mut r = s.reader();
        let c = s.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            c.cancel();
        });
        let mut b = [0u8; 10];
        assert_eq!(r.read(&mut b).unwrap(), 0);
    }
}

/// Get a whole song into memory without yt-dlp (downloads on Android).
pub fn fetch_whole(track: &Track, format: &str) -> Result<Vec<u8>, String> {
    let s = start(None, track, format)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    while !s.is_finished() {
        if std::time::Instant::now() > deadline {
            s.cancel();
            return Err("download timed out".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    s.bytes().ok_or_else(|| s.error().unwrap_or_else(|| "download failed".into()))
}

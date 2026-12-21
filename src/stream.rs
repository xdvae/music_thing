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

/// The bytes of a song in memory. When the size is known up front the
/// buffer is the full size and filled in pieces (so a seek can download
/// from the middle first); otherwise it just grows.
#[derive(Default)]
pub struct Buf {
    bytes: Vec<u8>,
    /// Downloaded byte ranges, sorted and merged.
    have: Vec<(u64, u64)>,
    /// Total size, when known (sparse mode).
    size: Option<u64>,
}

impl Buf {
    /// Bytes from the start with no gap.
    pub fn prefix(&self) -> u64 {
        match self.have.first() {
            Some(&(0, e)) => e,
            _ => 0,
        }
    }
    /// End of the downloaded range that contains `pos`.
    fn avail_end(&self, pos: u64) -> Option<u64> {
        self.have.iter().find(|r| r.0 <= pos && pos < r.1).map(|r| r.1)
    }
    fn complete(&self) -> bool {
        match self.size {
            Some(sz) => self.have.len() == 1 && self.have[0] == (0, sz),
            None => true,
        }
    }
    fn append(&mut self, b: &[u8]) {
        if self.size.is_some() {
            if self.have.is_empty() {
                // nothing arrived the fast way: start over as a growing buffer
                *self = Buf::default();
            } else {
                let at = self.prefix();
                self.write_at(at, b);
                return;
            }
        }
        let start = self.bytes.len() as u64;
        self.bytes.extend_from_slice(b);
        self.add(start, start + b.len() as u64);
    }
    fn write_at(&mut self, at: u64, b: &[u8]) {
        let Some(sz) = self.size else {
            if at == self.bytes.len() as u64 {
                self.append(b);
            }
            return;
        };
        let end = (at + b.len() as u64).min(sz);
        if at >= end {
            return;
        }
        let n = (end - at) as usize;
        self.bytes[at as usize..end as usize].copy_from_slice(&b[..n]);
        self.add(at, end);
    }
    fn add(&mut self, a: u64, b: u64) {
        if a >= b {
            return;
        }
        self.have.push((a, b));
        self.have.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(self.have.len());
        for &(x, y) in &self.have {
            match merged.last_mut() {
                Some(last) if x <= last.1 => last.1 = last.1.max(y),
                _ => merged.push((x, y)),
            }
        }
        self.have = merged;
    }
    /// The first missing range at or after `from` (wrapping to the start).
    fn gap_from(&self, from: u64) -> Option<(u64, u64)> {
        let sz = self.size?;
        let find = |from: u64| -> Option<(u64, u64)> {
            let mut pos = from;
            for &(a, b) in &self.have {
                if b <= pos {
                    continue;
                }
                if a > pos {
                    return Some((pos, a));
                }
                pos = b;
            }
            (pos < sz).then_some((pos, sz))
        };
        find(from.min(sz)).or_else(|| find(0))
    }
}

/// One song being streamed into memory.
pub struct Stream {
    pub track_id: String,
    data: Mutex<Buf>,
    /// Where a reader is waiting for bytes (the downloader jumps there).
    want: Mutex<Option<u64>>,
    index: Mutex<Option<Arc<Index>>>,
    /// Readers made before the last `detach_readers` stop at once.
    epoch: std::sync::atomic::AtomicU64,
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

    /// The song's size is known: make it a full-size buffer that can be
    /// filled in any order.
    fn set_size(&self, total: u64) {
        let mut d = self.data.lock().unwrap_or_else(|e| e.into_inner());
        if d.size.is_none() && d.bytes.is_empty() && total > 0 && total < (400 << 20) {
            d.bytes = vec![0; total as usize];
            d.size = Some(total);
        }
    }

    /// Bytes from the start with no gap.
    pub fn len(&self) -> usize {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).prefix() as usize
    }
    pub fn is_complete(&self) -> bool {
        self.done.load(Ordering::Acquire) && !self.failed.load(Ordering::Acquire) && self.data.lock().unwrap_or_else(|e| e.into_inner()).complete()
    }
    /// Can jump to any point before it's all downloaded?
    pub fn is_sparse(&self) -> bool {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).size.is_some()
    }
    fn take_want(&self) -> Option<u64> {
        self.want.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
    fn peek_want(&self) -> Option<u64> {
        *self.want.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where each part of the song starts (fragmented .m4a), read from the
    /// song's index once its first bytes are here.
    pub fn index(&self) -> Option<Arc<Index>> {
        if let Some(i) = self.index.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return Some(i);
        }
        let idx = {
            let d = self.data.lock().unwrap_or_else(|e| e.into_inner());
            let pre = d.prefix() as usize;
            Index::parse(&d.bytes[..pre.min(d.bytes.len())])?
        };
        let idx = Arc::new(idx);
        *self.index.lock().unwrap_or_else(|e| e.into_inner()) = Some(idx.clone());
        Some(idx)
    }

    /// The song's header (everything before the first part).
    pub fn init_bytes(&self, idx: &Index) -> Vec<u8> {
        let d = self.data.lock().unwrap_or_else(|e| e.into_inner());
        d.bytes[..(idx.init_end as usize).min(d.bytes.len())].to_vec()
    }
    pub fn is_finished(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// A copy of the whole song (only once it's complete), for "download".
    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.is_complete().then(|| self.data.lock().unwrap_or_else(|e| e.into_inner()).bytes.clone())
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
        self.reader_at(0)
    }

    /// Make every existing reader end now (its decoder is being replaced),
    /// so nothing waits on bytes nobody needs any more.
    pub fn detach_readers(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.want.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.grew.notify_all();
    }

    /// A reader starting at byte `pos`.
    pub fn reader_at(self: &Arc<Self>, pos: u64) -> MemReader {
        MemReader { s: self.clone(), pos, epoch: self.epoch.load(Ordering::Acquire) }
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
            let have = data.prefix() as usize;
            if self.failed.load(Ordering::Acquire) && have < min {
                return Err(self.error().unwrap_or_else(|| "yt-dlp failed".into()));
            }
            if have >= min || data.size.is_some_and(|sz| have as u64 >= sz) || (self.done.load(Ordering::Acquire) && have > 0) {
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
    epoch: u64,
}

impl MemReader {
    /// Total size, once everything arrived.
    pub fn total_len(&self) -> Option<u64> {
        let d = self.s.data.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sz) = d.size {
            return Some(sz);
        }
        drop(d);
        self.s.is_complete().then(|| self.s.len() as u64)
    }
}

impl Read for MemReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut stall = Duration::ZERO;
        let mut data = self.s.data.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.s.cancelled.load(Ordering::Acquire) || self.s.epoch.load(Ordering::Acquire) != self.epoch {
                return Ok(0);
            }
            if let Some(end) = data.avail_end(self.pos) {
                let pos = self.pos as usize;
                let n = buf.len().min(end as usize - pos);
                buf[..n].copy_from_slice(&data.bytes[pos..pos + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if data.size.is_some_and(|sz| self.pos >= sz) {
                return Ok(0);
            }
            if self.s.done.load(Ordering::Acquire) {
                return Ok(0);
            }
            // Network stalled for a minute: end the song rather than hang.
            if stall > Duration::from_secs(60) {
                return Ok(0);
            }
            if data.size.is_some() {
                // ask the downloader to come here next
                *self.s.want.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.pos);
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
    // where the next piece starts; with a known size the buffer can be
    // filled out of order (a seek downloads from there first)
    let mut offset: u64 = 0;
    let mut retries = 0;
    let mut refreshes = 0;
    let mut buf = vec![0u8; 64 * 1024];
    if let Some(size) = link.size {
        s.set_size(size);
    }
    let sparse = s.is_sparse();
    loop {
        if s.cancelled.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let end = if sparse {
            // jump to where a reader is waiting, else carry on (wrapping
            // round to anything skipped); stop when every byte is here
            if let Some(w) = s.take_want() {
                offset = w;
            }
            let gap = s.data.lock().unwrap_or_else(|e| e.into_inner()).gap_from(offset);
            let Some((a, b)) = gap else { return Ok(()) };
            offset = a;
            (a + CHUNK).min(b) - 1
        } else {
            if link.size.is_some_and(|size| offset >= size) {
                return Ok(());
            }
            offset + CHUNK - 1
        };
        let mut req = agent.get(&link.url).header("Range", &format!("bytes={offset}-{end}"));
        for (k, v) in &link.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let before = offset;
        let res = req.call().map_err(|e| e.to_string()).and_then(|mut resp| {
            let status = resp.status().as_u16();
            // 200 instead of 206: the server ignored the range and sends the
            // whole file from the start
            if status == 200 {
                offset = 0;
            }
            let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
            loop {
                if s.cancelled.load(Ordering::Acquire) {
                    return Err("cancelled".into());
                }
                // a reader is waiting somewhere else: go there now
                if sparse && status == 206 && s.peek_want().is_some_and(|w| w < offset || w > offset + 256 * 1024) {
                    return Ok(status);
                }
                match reader.read(&mut buf) {
                    Ok(0) => return Ok(status),
                    Ok(n) => {
                        let mut d = s.data.lock().unwrap_or_else(|e| e.into_inner());
                        if sparse {
                            d.write_at(offset, &buf[..n]);
                        } else {
                            d.append(&buf[..n]);
                        }
                        drop(d);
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
                let got = offset.saturating_sub(before);
                if status == 200 && (got > CHUNK || offset > CHUNK) {
                    if !sparse || s.data.lock().unwrap_or_else(|e| e.into_inner()).complete() {
                        return Ok(());
                    }
                    continue;
                }
                if sparse {
                    if got == 0 && s.peek_want().is_none() {
                        retries += 1;
                        if retries > 3 {
                            return Err("empty response".into());
                        }
                    }
                    continue;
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
                if refreshes < 3 && s.len() > 0 {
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

/// Where the parts of a fragmented .m4a start, from its `sidx` box.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    /// `ftyp` + `moov`: bytes 0..init_end.
    pub init_end: u64,
    /// (byte offset, start time in seconds) of each part.
    pub parts: Vec<(u64, f64)>,
}

impl Index {
    /// Read the top-level boxes at the start of the file up to `sidx`.
    pub fn parse(b: &[u8]) -> Option<Index> {
        let be32 = |i: usize| -> Option<u64> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as u64) };
        let be64 = |i: usize| -> Option<u64> { Some(u64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?)) };
        let mut pos = 0usize;
        let mut init_end = None;
        for _ in 0..16 {
            let mut size = be32(pos)?;
            let kind = b.get(pos + 4..pos + 8)?;
            let mut head = 8;
            if size == 1 {
                size = be64(pos + 8)?;
                head = 16;
            }
            if size < head as u64 {
                return None;
            }
            if kind == b"sidx" {
                let end = pos + size as usize;
                if end > b.len() {
                    return None;
                }
                let mut i = pos + head;
                let version = *b.get(i)?;
                i += 4; // version + flags
                i += 4; // reference id
                let timescale = be32(i)? as f64;
                i += 4;
                let (earliest, first_offset) = if version == 0 {
                    let r = (be32(i)?, be32(i + 4)?);
                    i += 8;
                    r
                } else {
                    let r = (be64(i)?, be64(i + 8)?);
                    i += 16;
                    r
                };
                i += 2; // reserved
                let count = u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize;
                i += 2;
                if timescale <= 0.0 || count == 0 {
                    return None;
                }
                let mut parts = Vec::with_capacity(count);
                let mut off = end as u64 + first_offset;
                let mut t = earliest as f64 / timescale;
                for _ in 0..count {
                    let r = be32(i)?;
                    let dur = be32(i + 4)? as f64 / timescale;
                    i += 12;
                    if r >> 31 == 1 {
                        return None; // nested index: not used by YouTube
                    }
                    parts.push((off, t));
                    off += r & 0x7fff_ffff;
                    t += dur;
                }
                return Some(Index { init_end: init_end.unwrap_or(pos as u64), parts });
            }
            if kind == b"moof" || kind == b"mdat" {
                return None;
            }
            pos += size as usize;
            if kind == b"moov" {
                init_end = Some(pos as u64);
            }
        }
        None
    }

    /// The part that holds `t` seconds: (byte offset, its start time).
    pub fn part_for(&self, t: f64) -> (u64, f64) {
        let i = self.parts.iter().rposition(|p| p.1 <= t + 0.01).unwrap_or(0);
        self.parts[i]
    }
}

/// The song's header followed by the song from some part onward, so a
/// decoder can start in the middle of a song that's still downloading.
pub struct PartReader {
    head: Vec<u8>,
    at: usize,
    rest: MemReader,
    read: u64,
}

impl PartReader {
    pub fn new(s: &Arc<Stream>, idx: &Index, from: u64) -> PartReader {
        PartReader { head: s.init_bytes(idx), at: 0, rest: s.reader_at(from), read: 0 }
    }
}

impl Read for PartReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = if self.at < self.head.len() {
            let n = buf.len().min(self.head.len() - self.at);
            buf[..n].copy_from_slice(&self.head[self.at..self.at + n]);
            self.at += n;
            n
        } else {
            self.rest.read(buf)?
        };
        self.read += n as u64;
        Ok(n)
    }
}

impl Seek for PartReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match pos {
            SeekFrom::Current(0) => Ok(self.read),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, "plays forward only")),
        }
    }
}

fn new_stream(id: &str) -> Arc<Stream> {
    Arc::new(Stream {
        track_id: id.to_string(),
        data: Mutex::new(Buf::default()),
        want: Mutex::new(None),
        index: Mutex::new(None),
        epoch: Default::default(),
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
                s.data.lock().unwrap_or_else(|e| e.into_inner()).append(&chunk[..n]);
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
            data: Mutex::new(Buf::default()),
            want: Mutex::new(None),
            index: Mutex::new(None),
            epoch: Default::default(),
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
                w.data.lock().unwrap_or_else(|e| e.into_inner()).append(&[i; 100]);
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
    fn sparse_buffer_fills_out_of_order() {
        let s = test_stream();
        s.set_size(1000);
        let mut r = s.reader_at(600);
        let w = s.clone();
        let t = std::thread::spawn(move || {
            // the reader asks for byte 600 first
            for _ in 0..100 {
                if w.peek_want() == Some(600) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let want = w.take_want().unwrap();
            w.data.lock().unwrap().write_at(want, &[7u8; 400]);
            w.grew.notify_all();
            w.data.lock().unwrap().write_at(0, &[1u8; 600]);
            w.finish(None);
        });
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        t.join().unwrap();
        assert_eq!(all, vec![7u8; 400]);
        assert!(s.is_complete());
        assert_eq!(s.len(), 1000);
        assert_eq!(s.data.lock().unwrap().gap_from(0), None);
    }

    #[test]
    fn gaps_wrap_round() {
        let mut b = Buf { bytes: vec![0; 100], have: vec![], size: Some(100) };
        b.write_at(50, &[1; 50]);
        assert_eq!(b.gap_from(60), Some((0, 50)));
        b.write_at(0, &[1; 10]);
        assert_eq!(b.gap_from(5), Some((10, 50)));
        assert_eq!(b.prefix(), 10);
    }

    #[test]
    fn reads_sidx_index() {
        // ftyp(16) + moov(24) + sidx with 2 parts
        let mut f = Vec::new();
        f.extend_from_slice(&16u32.to_be_bytes());
        f.extend_from_slice(b"ftypdash");
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&24u32.to_be_bytes());
        f.extend_from_slice(b"moov");
        f.extend_from_slice(&[0; 16]);
        let mut sidx = Vec::new();
        sidx.extend_from_slice(&[0, 0, 0, 0]); // v0
        sidx.extend_from_slice(&1u32.to_be_bytes());
        sidx.extend_from_slice(&1000u32.to_be_bytes()); // timescale
        sidx.extend_from_slice(&0u32.to_be_bytes()); // earliest
        sidx.extend_from_slice(&0u32.to_be_bytes()); // first offset
        sidx.extend_from_slice(&[0, 0]);
        sidx.extend_from_slice(&2u16.to_be_bytes());
        for (size, dur) in [(5000u32, 10_000u32), (6000, 10_000)] {
            sidx.extend_from_slice(&size.to_be_bytes());
            sidx.extend_from_slice(&dur.to_be_bytes());
            sidx.extend_from_slice(&[0x90, 0, 0, 0]);
        }
        f.extend_from_slice(&((sidx.len() + 8) as u32).to_be_bytes());
        f.extend_from_slice(b"sidx");
        f.extend_from_slice(&sidx);
        let end = f.len() as u64;
        let idx = Index::parse(&f).unwrap();
        assert_eq!(idx.init_end, 40);
        assert_eq!(idx.parts, vec![(end, 0.0), (end + 5000, 10.0)]);
        assert_eq!(idx.part_for(12.0), (end + 5000, 10.0));
        assert_eq!(idx.part_for(3.0), (end, 0.0));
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

/// A stream holding `bytes` with only its header and the second half
/// downloaded (for tests).
#[cfg(test)]
pub fn test_sparse(bytes: &[u8]) -> Arc<Stream> {
    let s = new_stream("t");
    s.set_size(bytes.len() as u64);
    {
        let mut d = s.data.lock().unwrap();
        d.write_at(0, &bytes[..4096]);
        let half = bytes.len() / 2;
        d.write_at(half as u64, &bytes[half..]);
    }
    // the gap in the middle arrives later
    let (s2, b) = (s.clone(), bytes.to_vec());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        s2.data.lock().unwrap().write_at(4096, &b[4096..]);
        s2.grew.notify_all();
        s2.finish(None);
    });
    s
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

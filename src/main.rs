// No console window behind the GUI in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod art;
mod lyrics;
mod net;
mod store;
mod stream;
mod tap;
mod theme;
mod track;
mod ui;
mod ytdlp;
mod ytmusic;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use stream::Stream;
use tap::{Levels, Tap};
use track::Track;

fn main() -> eframe::Result {
    // TLS crypto backend for the HTTP client.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    store::remove_old_audio_cache();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("tunebox")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([980.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native("tunebox", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

type BoxSource = Box<dyn Source + Send>;

/// Results coming back from worker threads.
pub enum Msg {
    Search { req: u64, result: Result<Vec<Track>, String>, source: &'static str },
    Picks { result: Result<Vec<Track>, String>, title: String },
    Ready { req: u64, track: Track, result: Result<BoxSource, String> },
    Lyrics { id: String, lyrics: lyrics::Lyrics },
    Saved { result: Result<PathBuf, String> },
}

#[derive(PartialEq, Clone, Copy)]
pub enum State {
    Idle,
    Loading,
    Playing,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Page {
    Home,
    Search,
    Liked,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Repeat {
    Off,
    All,
    One,
}

pub enum LyricsState {
    Loading,
    Done(lyrics::Lyrics),
}

struct Audio {
    // The device sink must stay alive for sound to keep coming out.
    _sink: MixerDeviceSink,
    player: Player,
}

pub struct App {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,

    ytdlp: Option<PathBuf>,
    audio: Option<Audio>,
    pub art: art::ArtStore,
    pub lib: store::Library,

    // navigation
    pub page: Page,
    back: Vec<Page>,
    fwd: Vec<Page>,
    pub now_view: bool,
    pub focus_search: bool,

    // search
    pub query: String,
    pub last_query: String,
    pub results: Vec<Track>,
    pub searching: bool,
    search_req: u64,
    pub picks: Vec<Track>,
    pub picks_title: String,
    pub picks_loading: bool,

    // playback
    pub queue: Vec<Track>,
    pub queue_pos: usize,
    pub now: Option<Track>,
    pub duration: Option<Duration>,
    pub state: State,
    play_req: u64,
    /// The song currently streaming into memory.
    current: Option<Arc<Stream>>,
    /// The next song, streaming ahead so the switch is instant.
    upcoming: Option<Arc<Stream>>,
    /// Whether the playing source can seek (true once fully in memory).
    seekable: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub levels: Arc<Levels>,
    pub viz: Vec<f32>,
    pub seek_drag: Option<f32>,

    pub lyrics: HashMap<String, LyricsState>,
    pub show_lyrics: bool,

    pub status: String,
    pub status_at: Instant,
    pub started: Instant,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        theme::style(&cc.egui_ctx);
        let (tx, rx) = channel();

        let ytdlp = ytdlp::binary();
        let mut status = String::new();
        let audio = match DeviceSinkBuilder::open_default_sink() {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                let player = Player::connect_new(sink.mixer());
                Some(Audio { _sink: sink, player })
            }
            Err(e) => {
                status = format!("no audio output device: {e}");
                None
            }
        };
        if ytdlp.is_none() {
            status = "yt-dlp not found — put yt-dlp next to tunebox or on your PATH".into();
        }

        let mut app = Self {
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            ytdlp,
            audio,
            art: art::ArtStore::new(cc.egui_ctx.clone()),
            lib: store::Library::load(),
            page: Page::Home,
            back: vec![],
            fwd: vec![],
            now_view: false,
            focus_search: false,
            query: String::new(),
            last_query: String::new(),
            results: vec![],
            searching: false,
            search_req: 0,
            picks: vec![],
            picks_title: String::new(),
            picks_loading: false,
            queue: vec![],
            queue_pos: 0,
            now: None,
            duration: None,
            state: State::Idle,
            play_req: 0,
            current: None,
            upcoming: None,
            seekable: false,
            shuffle: false,
            repeat: Repeat::Off,
            levels: Arc::default(),
            viz: vec![0.0; 26],
            seek_drag: None,
            lyrics: HashMap::new(),
            show_lyrics: false,
            status,
            status_at: Instant::now(),
            started: Instant::now(),
        };
        app.apply_volume();
        app.load_picks();
        app
    }

    pub fn set_status(&mut self, s: impl Into<String>) {
        self.status = s.into();
        self.status_at = Instant::now();
    }

    pub fn apply_volume(&self) {
        if let Some(a) = &self.audio {
            let v = self.lib.volume.clamp(0.0, 1.0);
            a.player.set_volume(v * v); // squared feels natural
        }
    }

    // ---------- navigation ----------

    pub fn go(&mut self, page: Page) {
        self.now_view = false;
        if page != self.page {
            self.back.push(self.page);
            self.fwd.clear();
            self.page = page;
        }
    }
    pub fn go_back(&mut self) {
        if self.now_view {
            self.now_view = false;
        } else if let Some(p) = self.back.pop() {
            self.fwd.push(self.page);
            self.page = p;
        }
    }
    pub fn go_forward(&mut self) {
        if let Some(p) = self.fwd.pop() {
            self.back.push(self.page);
            self.page = p;
        }
    }
    pub fn can_back(&self) -> bool {
        self.now_view || !self.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.fwd.is_empty()
    }

    // ---------- search ----------

    pub fn start_search(&mut self, q: &str) {
        let q = q.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.query = q.clone();
        self.last_query = q.clone();
        self.go(Page::Search);
        self.search_req += 1;
        let req = self.search_req;
        self.searching = true;
        self.results.clear();

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let ytdlp = self.ytdlp.clone();
        std::thread::spawn(move || {
            // A pasted YouTube link: just that one song.
            if let Some(id) = ytdlp::video_id_from_link(&q) {
                let result = match &ytdlp {
                    Some(bin) => ytdlp::lookup(bin, &id).map(|t| vec![t]),
                    None => Err("yt-dlp not found".into()),
                };
                let _ = tx.send(Msg::Search { req, result, source: "link" });
                ctx.request_repaint();
                return;
            }
            let (result, source) = search_any(&q, ytdlp.as_deref());
            let _ = tx.send(Msg::Search { req, result, source });
            ctx.request_repaint();
        });
    }

    /// Songs for the home screen: more from the last artist you played.
    fn load_picks(&mut self) {
        let (q, title) = match self.lib.history.first() {
            Some(t) if !t.artist.is_empty() => (format!("{} songs", t.artist), format!("More like {}", t.artist)),
            _ => ("top hits".to_string(), "Start here".to_string()),
        };
        self.picks_loading = true;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let ytdlp = self.ytdlp.clone();
        std::thread::spawn(move || {
            let (result, _) = search_any(&q, ytdlp.as_deref());
            let _ = tx.send(Msg::Picks { result, title });
            ctx.request_repaint();
        });
    }

    // ---------- playback ----------

    /// Play `queue[pos]`, streaming it.
    pub fn play_at(&mut self, queue: Vec<Track>, pos: usize) {
        let Some(track) = queue.get(pos).cloned() else { return };
        let Some(bin) = self.ytdlp.clone() else {
            self.set_status("yt-dlp not found — can't play");
            return;
        };
        if self.audio.is_none() {
            self.set_status("no audio output device");
            return;
        }
        self.queue = queue;
        self.queue_pos = pos;
        self.play_req += 1;
        let req = self.play_req;

        if let Some(a) = &self.audio {
            a.player.clear();
        }
        self.levels.clear();

        // Reuse what's already in memory: the song streaming ahead, or the
        // current one when it's replayed.
        let reuse = match self.upcoming.take() {
            Some(u) if u.track_id == track.id && u.error().is_none() => Some(u),
            Some(u) => {
                self.upcoming = Some(u);
                None
            }
            None => None,
        }
        .or_else(|| self.current.clone().filter(|c| c.track_id == track.id && c.is_complete()));
        if let Some(old) = self.current.take() {
            if reuse.as_ref().map_or(true, |r| !Arc::ptr_eq(r, &old)) {
                old.cancel();
            }
        }
        let stream = match reuse {
            Some(s) => s,
            None => match stream::start(&bin, &track) {
                Ok(s) => s,
                Err(e) => {
                    self.state = State::Idle;
                    self.set_status(e);
                    return;
                }
            },
        };
        self.current = Some(stream.clone());
        self.seekable = false;
        self.state = State::Loading;
        self.now = Some(track.clone());
        self.duration = track.duration_secs.map(Duration::from_secs);
        self.lib.played(&track);
        self.lib.save();
        if self.show_lyrics {
            self.ensure_lyrics();
        }

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = open_streaming(&stream);
            let _ = tx.send(Msg::Ready { req, track, result });
            ctx.request_repaint();
        });
    }

    fn start_source(&mut self, src: BoxSource) {
        let Some(a) = &self.audio else { return };
        if let Some(d) = src.total_duration() {
            self.duration = Some(d);
        }
        a.player.clear();
        a.player.append(Tap::new(src, self.levels.clone()));
        a.player.play();
        self.state = State::Playing;
    }

    pub fn is_paused(&self) -> bool {
        self.audio.as_ref().map_or(true, |a| a.player.is_paused())
    }

    pub fn position(&self) -> Duration {
        match &self.audio {
            Some(a) if self.state == State::Playing => a.player.get_pos(),
            _ => Duration::ZERO,
        }
    }

    /// How much of the current song is in memory, 0..1 (estimate).
    pub fn buffered(&self) -> f32 {
        let Some(s) = &self.current else { return 0.0 };
        if s.is_complete() {
            return 1.0;
        }
        // YouTube AAC audio is ~130 kbit/s.
        let secs = self.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0);
        if secs <= 0.0 {
            return 0.0;
        }
        (s.len() as f32 / (secs * 16_400.0)).min(0.99)
    }

    pub fn toggle_pause(&mut self) {
        match self.state {
            State::Playing => {
                if let Some(a) = &self.audio {
                    if a.player.is_paused() {
                        a.player.play();
                    } else {
                        a.player.pause();
                    }
                }
            }
            State::Idle => {
                if self.now.is_some() && !self.queue.is_empty() {
                    self.play_at(self.queue.clone(), self.queue_pos);
                }
            }
            State::Loading => {}
        }
    }

    pub fn seek(&mut self, to: Duration) {
        if self.state != State::Playing {
            return;
        }
        let Some(a) = &self.audio else { return };
        if self.seekable {
            let _ = a.player.try_seek(to);
            return;
        }
        // Still streaming: we can only seek once the whole song is in memory.
        let Some(s) = self.current.clone() else { return };
        if !s.is_complete() {
            self.set_status("still loading — you can seek in a moment");
            return;
        }
        let paused = a.player.is_paused();
        match open_complete(&s) {
            Ok(src) => {
                a.player.clear();
                a.player.append(Tap::new(src, self.levels.clone()));
                let _ = a.player.try_seek(to);
                if !paused {
                    a.player.play();
                }
                self.seekable = true;
            }
            Err(e) => self.set_status(e),
        }
    }

    fn next_index(&self) -> Option<usize> {
        if self.queue.is_empty() {
            return None;
        }
        if self.shuffle && self.queue.len() > 1 {
            let mut i = fastrand::usize(..self.queue.len());
            if i == self.queue_pos {
                i = (i + 1) % self.queue.len();
            }
            return Some(i);
        }
        if self.queue_pos + 1 < self.queue.len() {
            Some(self.queue_pos + 1)
        } else if self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        }
    }

    pub fn next(&mut self) {
        if let Some(i) = self.next_index() {
            self.play_at(self.queue.clone(), i);
        }
    }

    pub fn prev(&mut self) {
        // Like most players: restart if we're more than 3 s in.
        if self.state == State::Playing && self.position() > Duration::from_secs(3) {
            self.seek(Duration::ZERO);
            return;
        }
        if self.queue_pos > 0 {
            self.play_at(self.queue.clone(), self.queue_pos - 1);
        } else {
            self.seek(Duration::ZERO);
        }
    }

    fn on_track_end(&mut self) {
        self.state = State::Idle;
        self.levels.clear();
        if self.repeat == Repeat::One {
            self.play_at(self.queue.clone(), self.queue_pos);
        } else if self.next_index().is_some() {
            self.next();
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
    }

    /// Once the current song is fully in memory, start streaming the next
    /// one so it plays without a gap. Nothing is saved to disk.
    fn stream_ahead(&mut self) {
        let Some(cur) = &self.current else { return };
        if !cur.is_finished() || self.shuffle || self.repeat == Repeat::One {
            return;
        }
        let Some(next) = self.next_index().and_then(|i| self.queue.get(i)).cloned() else { return };
        if self.upcoming.as_ref().is_some_and(|u| u.track_id == next.id) {
            return;
        }
        if let Some(old) = self.upcoming.take() {
            old.cancel();
        }
        if let Some(bin) = &self.ytdlp {
            self.upcoming = stream::start(bin, &next).ok();
        }
    }

    // ---------- library ----------

    pub fn toggle_like(&mut self, t: &Track) {
        let liked = self.lib.toggle_like(t);
        self.lib.save();
        self.set_status(if liked { format!("liked “{}”", t.title) } else { format!("removed “{}” from liked", t.title) });
    }

    /// The [ v save ] button: put the song in your Downloads folder.
    pub fn download(&mut self, t: &Track) {
        let dir = directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(|d| d.to_path_buf()).or_else(|| Some(u.home_dir().join("Downloads"))))
            .unwrap_or_else(std::env::temp_dir)
            .join("tunebox");
        // Already have the whole song in memory? Write it straight out.
        let in_memory = self
            .current
            .as_ref()
            .filter(|s| s.track_id == t.id)
            .and_then(|s| s.bytes());
        let bin = self.ytdlp.clone();
        let t = t.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        self.set_status(format!("downloading “{}”…", t.title));
        std::thread::spawn(move || {
            let result = match in_memory {
                Some(bytes) => {
                    let p = dir.join(format!("{}.m4a", ytdlp::file_stem(&t)));
                    std::fs::create_dir_all(&dir)
                        .and_then(|_| std::fs::write(&p, &bytes))
                        .map(|_| p)
                        .map_err(|e| e.to_string())
                }
                None => match bin {
                    Some(b) => ytdlp::download(&b, &dir, &t),
                    None => Err("yt-dlp not found".into()),
                },
            };
            let _ = tx.send(Msg::Saved { result });
            ctx.request_repaint();
        });
    }

    pub fn ensure_lyrics(&mut self) {
        let Some(t) = self.now.clone() else { return };
        if self.lyrics.contains_key(&t.id) {
            return;
        }
        self.lyrics.insert(t.id.clone(), LyricsState::Loading);
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let lyrics = lyrics::fetch(&t);
            let _ = tx.send(Msg::Lyrics { id: t.id, lyrics });
            ctx.request_repaint();
        });
    }

    // ---------- per-frame ----------

    fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Search { req, result, source } if req == self.search_req => {
                    self.searching = false;
                    match result {
                        Ok(t) => {
                            if t.is_empty() {
                                self.set_status("no results");
                            } else if source != "YouTube Music" && source != "link" {
                                self.set_status(format!("results from {source}"));
                            }
                            self.results = t;
                        }
                        Err(e) => self.set_status(format!("search failed: {e}")),
                    }
                }
                Msg::Picks { result, title } => {
                    self.picks_loading = false;
                    if let Ok(t) = result {
                        self.picks = t;
                        self.picks_title = title;
                    }
                }
                Msg::Ready { req, track, result } if req == self.play_req => match result {
                    Ok(src) => self.start_source(src),
                    Err(e) => {
                        self.state = State::Idle;
                        self.set_status(format!("couldn't play “{}”: {e}", track.title));
                    }
                },
                Msg::Lyrics { id, lyrics } => {
                    self.lyrics.insert(id, LyricsState::Done(lyrics));
                }
                Msg::Saved { result } => match result {
                    Ok(p) => self.set_status(format!("saved to {}", p.display())),
                    Err(e) => self.set_status(format!("download failed: {e}")),
                },
                _ => {} // stale response from an older request
            }
        }

        if self.state == State::Playing {
            if let Some(a) = &self.audio {
                if a.player.empty() {
                    self.on_track_end();
                }
            }
            self.stream_ahead();
        }

        // Covers we no longer need can go.
        if self.started.elapsed().as_secs() % 30 == 0 {
            let mut keep: HashSet<String> = HashSet::new();
            for t in self.results.iter().chain(&self.picks).chain(&self.queue).chain(&self.lib.history).chain(&self.lib.liked) {
                keep.insert(t.id.clone());
            }
            self.art.trim(&keep);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        ui::draw(self, ui);
        if self.state != State::Idle || self.searching || self.picks_loading {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }

    fn on_exit(&mut self) {
        if let Some(s) = self.current.take() {
            s.cancel();
        }
        if let Some(s) = self.upcoming.take() {
            s.cancel();
        }
        self.lib.save();
    }
}

/// YouTube Music search, falling back to plain YouTube via yt-dlp.
fn search_any(q: &str, ytdlp: Option<&std::path::Path>) -> (Result<Vec<Track>, String>, &'static str) {
    match ytmusic::search(q) {
        Ok(t) if !t.is_empty() => (Ok(t), "YouTube Music"),
        first => {
            let why = match first {
                Err(e) => e,
                Ok(_) => "no results".into(),
            };
            match ytdlp {
                Some(bin) => (
                    ytdlp::search(bin, q, 25).map_err(|e| format!("{why}; yt-dlp: {e}")),
                    "YouTube (yt-dlp)",
                ),
                None => (Err(why), "YouTube Music"),
            }
        }
    }
}

/// Wait for the first bytes and open a decoder that plays while the rest arrives.
fn open_streaming(s: &Arc<Stream>) -> Result<BoxSource, String> {
    if !s.wait_for(160 * 1024, Duration::from_secs(90))? {
        return Err("cancelled".into());
    }
    if s.is_complete() {
        return open_complete(s);
    }
    let dec = Decoder::builder()
        .with_data(s.reader())
        .with_seekable(false)
        .with_hint("m4a")
        .with_gapless(true)
        .build();
    match dec {
        Ok(d) => Ok(Box::new(d)),
        // Some files can't start early (header at the end): wait for all of it.
        Err(_) => {
            while !s.is_finished() {
                std::thread::sleep(Duration::from_millis(100));
            }
            open_complete(s)
        }
    }
}

/// Open a fully-arrived song as a normal, seekable source.
fn open_complete(s: &Arc<Stream>) -> Result<BoxSource, String> {
    let len = s.len() as u64;
    let d = Decoder::builder()
        .with_data(s.reader())
        .with_byte_len(len)
        .with_seekable(true)
        .with_gapless(true)
        .build()
        .map_err(|e| format!("couldn't decode audio: {e}"))?;
    Ok(Box::new(d))
}

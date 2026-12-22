//! tunebox: the whole app. `main.rs` (desktop) and `android.rs` (the
//! Android app) are thin entry points around this.

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod platform;
mod art;
mod charts;
mod diag;
mod innertube;
mod lyrics;
mod net;
mod resolve;
mod settings;
mod spotify;
mod store;
mod stream;
mod fx;
mod theme;
mod track;
mod ui;
pub mod updater;
mod ytdlp;
mod ytmusic;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use resolve::Resolver;
use settings::Settings;
use stream::Stream;
use fx::{Fx, FxCtl, FxGlobal};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use track::{Album, Track};

/// One-time setup shared by every platform.
fn init_process() {
    // TLS crypto backend for the HTTP client.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    store::remove_old_audio_cache();
    install_panic_log();
}

/// Run the desktop app (Windows / Linux).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn run() -> eframe::Result {
    init_process();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("tunebox")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size(if std::env::var_os("TUNEBOX_MOBILE").is_some() { [320.0, 480.0] } else { [560.0, 440.0] })
            .with_icon(Arc::new(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/icon-256.png")).unwrap_or_default(),
            ))
            // Stay hidden until the first frame is drawn, so the window doesn't
            // flash blank and look like it "opens twice".
            .with_visible(false),
        ..Default::default()
    };
    eframe::run_native("tunebox", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Write panics to a log file so a crash leaves a trace.
fn install_panic_log() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(d) = directories::ProjectDirs::from("", "", "tunebox") {
            let _ = std::fs::create_dir_all(d.data_dir());
            let msg = format!("{} — {info}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.data_dir().join("crash.log")) {
                let _ = f.write_all(msg.as_bytes());
            }
        }
        default(info);
    }));
}

type BoxSource = Box<dyn Source + Send>;

/// Results coming back from worker threads.
pub enum Msg {
    Search { req: u64, result: Result<Vec<Track>, String>, source: &'static str },
    Albums { req: u64, result: Result<Vec<Album>, String> },
    AlbumPage { id: String, result: Result<(Album, Vec<Track>), String> },
    Suggest { req: u64, texts: Vec<String>, songs: Vec<Track>, albums: Vec<Album> },
    Recs { sections: Vec<RecSection> },
    Radio { after: String, tracks: Vec<Track> },
    Similar { id: String, tracks: Vec<Track> },
    Ready { req: u64, track: Track, result: Result<(BoxSource, bool), String> },
    Seeked { req: u64, rebuilt: bool },
    Lyrics { id: String, lyrics: lyrics::Lyrics },
    Saved { track: Track, result: Result<PathBuf, String> },
    YtdlpInfo(String),
    Chart(charts::Chart),
    ChartsDone,
}

#[derive(PartialEq, Clone, Copy)]
pub enum State {
    Idle,
    Loading,
    Playing,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(PartialEq, Clone, Copy)]
pub enum SearchTab {
    Songs,
    Albums,
}

#[derive(Clone)]
pub struct SearchView {
    pub query: String,
    pub req: u64,
    pub loading: bool,
    pub songs: Vec<Track>,
    pub albums: Vec<Album>,
    pub albums_loading: bool,
    pub tab: SearchTab,
}

#[derive(Clone)]
pub struct AlbumView {
    pub album: Album,
    pub tracks: Vec<Track>,
    pub loading: bool,
    pub error: Option<String>,
}

/// A row of recommendations on the home screen.
#[derive(Clone)]
pub struct RecSection {
    pub title: String,
    pub subtitle: String,
    pub tracks: Vec<Track>,
}

/// One screen. Back/forward move between these, and each remembers what it
/// was showing (search results, album songs…).
#[derive(Clone)]
pub enum View {
    Home,
    Search(SearchView),
    Album(AlbumView),
    /// A list of songs with a title (e.g. "show all" on a home row).
    List(String, Vec<Track>),
    Liked,
    Downloads,
    History,
    Settings,
    /// Bring songs over from Spotify.
    Import,
}

impl View {
    pub fn same_place(&self, other: &View) -> bool {
        match (self, other) {
            (View::Search(a), View::Search(b)) => a.query == b.query,
            (View::Album(a), View::Album(b)) => a.album.browse_id == b.album.browse_id,
            (View::List(a, _), View::List(b, _)) => a == b,
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        }
    }
}

/// What the Now Playing panel under the controls shows.
#[derive(PartialEq, Clone, Copy)]
pub enum NpTab {
    Similar,
    Queue,
    Lyrics,
}

pub enum LyricsState {
    Loading,
    Done(lyrics::Lyrics),
}

#[derive(Default)]
pub struct Suggest {
    pub for_query: String,
    pub req: u64,
    pub texts: Vec<String>,
    pub songs: Vec<Track>,
    pub albums: Vec<Album>,
    pub open: bool,
    pub typed_at: Option<Instant>,
}

enum SeekCmd {
    Seek { req: u64, deck: usize, to: Duration },
    /// The whole song is in memory now: reopen it as seekable, then seek.
    Rebuild { req: u64, deck: usize, to: Duration, stream: Arc<Stream>, paused: bool, ctl: Arc<FxCtl> },
    /// Still downloading: start a new decoder at the part of the song that
    /// holds `to` (that part is downloaded first).
    Partial { req: u64, deck: usize, to: Duration, stream: Arc<Stream>, paused: bool, ctl: Arc<FxCtl> },
    /// Put a new song on a deck. Emptying a player waits for the audio
    /// thread, so it's never done on the UI thread.
    Start { req: u64, deck: usize, src: Fx<BoxSource>, play: bool, old: Option<Arc<Stream>> },
}

/// Two players on one output, so one song can fade out while the next
/// fades in (crossfade). `deck` in App says which one is playing now.
struct Audio {
    // The device sink must stay alive for sound to keep coming out.
    _sink: MixerDeviceSink,
    decks: [Arc<Player>; 2],
}

/// Holding an arrow key: where the scrub preview is.
pub struct Scrub {
    pub dir: f32,
    pub since: Instant,
    pub preview: Option<f32>,
}

pub struct App {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,

    ytdlp: Option<PathBuf>,
    audio: Option<Audio>,
    seeker: Option<Sender<SeekCmd>>,
    pub resolver: Arc<Resolver>,
    pub art: art::ArtStore,
    pub lib: store::Library,
    pub settings: Settings,

    // navigation
    pub view: View,
    back: Vec<View>,
    fwd: Vec<View>,
    pub now_view: bool,
    pub focus_search: bool,
    req_counter: u64,

    // search box
    pub query: String,
    pub suggest: Suggest,

    // home
    pub recs: Vec<RecSection>,
    pub recs_loading: bool,
    /// Top charts (Spotify's top-50 playlists matched to YouTube Music).
    pub charts: Vec<charts::Chart>,
    pub charts_loading: bool,
    pub update: updater::Shared,
    update_told: bool,
    recs_at: Option<Instant>,
    plays_since_recs: u32,
    radio_for: Option<String>,

    // playback
    pub queue: Vec<Track>,
    pub queue_pos: usize,
    pub now: Option<Track>,
    pub duration: Option<Duration>,
    pub state: State,
    play_req: u64,
    current: Option<Arc<Stream>>,
    upcoming: Option<Arc<Stream>>,
    seekable: bool,
    seek_req: u64,
    pub pending_seek: Option<(Duration, Instant)>,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Shared audio settings + visualizer levels.
    pub fx: Arc<FxGlobal>,
    deck: usize,
    deck_ctl: [Option<Arc<FxCtl>>; 2],
    /// Crossfading: the deck fading out, when it started, how long.
    fading: Option<(usize, Instant, f32, Option<Arc<Stream>>)>,
    /// Set just before play_at when the next song should fade in.
    crossfade_in: Option<f32>,
    xfade_call: bool,
    shuffle_pick: std::cell::Cell<Option<((usize, usize), usize)>>,
    /// True while something plays, so a background ticker keeps the app
    /// logic running even when the window is minimized.
    playing_flag: Arc<AtomicBool>,
    /// Where each deck's current source starts in the song (ms), for sources
    /// that begin part-way through.
    pos_base: Arc<[AtomicU64; 2]>,
    /// The stream each deck is playing (so it can be let go of).
    deck_stream: [Option<Arc<Stream>>; 2],
    pub viz: Vec<f32>,
    pub seek_drag: Option<f32>,
    pub scrub: Option<Scrub>,
    pub play_started: Option<Instant>,

    pub lyrics: HashMap<String, LyricsState>,
    pub np_tab: NpTab,
    /// "More like this" for each song (None = still loading).
    pub similar: HashMap<String, Option<Vec<Track>>>,
    /// Restored from last time: where to continue the song.
    pub resume_at: Option<Duration>,
    /// Waiting for the song to load enough to jump to `resume_at`.
    pub resuming: Option<(Duration, Instant)>,
    session_saved: Instant,
    pub logo: Option<egui::TextureHandle>,
    pub ytdlp_info: String,
    pub confirm: Option<(&'static str, Instant)>,

    // Spotify import
    pub import: Option<Arc<spotify::Job>>,
    pub import_link: String,
    pub import_path: String,
    /// When the user last scrolled the lyrics by hand (auto-follow pauses).
    pub lyrics_scrolled: Option<Instant>,

    pub status: String,
    pub status_at: Instant,
    pub started: Instant,
    frames: u64,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_ctx(&cc.egui_ctx)
    }

    fn with_ctx(egui_ctx: &egui::Context) -> Self {
        struct Cc<'a> {
            egui_ctx: &'a egui::Context,
        }
        let cc = Cc { egui_ctx };
        let settings = Settings::load();
        theme::install_fonts(&cc.egui_ctx);
        theme::style(&cc.egui_ctx);
        theme::set_accent(settings.accent);
        art::set_style(settings.charset);
        art::set_full_colour(settings.full_colour);
        cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        let (tx, rx) = channel();

        let ytdlp = ytdlp::binary();
        let mut status = String::new();
        let audio = match DeviceSinkBuilder::open_default_sink() {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                let a = Arc::new(Player::connect_new(sink.mixer()));
                let b = Arc::new(Player::connect_new(sink.mixer()));
                Some(Audio { _sink: sink, decks: [a, b] })
            }
            Err(e) => {
                status = format!("no audio output device: {e}");
                None
            }
        };
        if ytdlp.is_none() && !cfg!(any(target_os = "android", target_os = "ios")) {
            status = "yt-dlp not found — put yt-dlp next to tunebox or on your PATH".into();
        }

        let mut lib = store::Library::load();
        if lib.refresh_downloads(&settings.download_dir()) {
            lib.save();
        }

        let mut app = Self {
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            resolver: Resolver::new(ytdlp.clone(), settings.quality.format().to_string()),
            ytdlp,
            seeker: None,
            audio,
            art: art::ArtStore::new(cc.egui_ctx.clone()),
            lib,
            settings,
            view: View::Home,
            back: vec![],
            fwd: vec![],
            now_view: false,
            focus_search: false,
            req_counter: 0,
            query: String::new(),
            suggest: Suggest::default(),
            recs: vec![],
            recs_loading: false,
            charts: charts::cached(),
            charts_loading: false,
            update: Default::default(),
            update_told: false,
            recs_at: None,
            plays_since_recs: 0,
            radio_for: None,
            queue: vec![],
            queue_pos: 0,
            now: None,
            duration: None,
            state: State::Idle,
            play_req: 0,
            current: None,
            upcoming: None,
            seekable: false,
            seek_req: 0,
            pending_seek: None,
            shuffle: false,
            repeat: Repeat::Off,
            fx: Arc::default(),
            deck: 0,
            deck_ctl: [None, None],
            fading: None,
            crossfade_in: None,
            xfade_call: false,
            shuffle_pick: std::cell::Cell::new(None),
            playing_flag: Arc::default(),
            pos_base: Arc::new([AtomicU64::new(0), AtomicU64::new(0)]),
            deck_stream: [None, None],
            viz: vec![0.0; 26],
            seek_drag: None,
            scrub: None,
            play_started: None,
            lyrics: HashMap::new(),
            np_tab: NpTab::Similar,
            import: None,
            import_link: String::new(),
            import_path: String::new(),
            lyrics_scrolled: None,
            similar: HashMap::new(),
            resume_at: None,
            resuming: None,
            session_saved: Instant::now(),
            logo: load_logo(&cc.egui_ctx),
            ytdlp_info: String::new(),
            confirm: None,
            status,
            status_at: Instant::now(),
            started: Instant::now(),
            frames: 0,
        };
        app.apply_fx_settings();
        if app.settings.keep_shuffle {
            app.shuffle = app.lib.shuffle;
        }
        app.start_seeker();
        app.start_ticker();
        app.apply_volume();
        app.restore_session();
        app.load_recs();
        app.load_charts(false);
        if app.settings.check_updates {
            updater::check(&app.update, app.ctx.clone());
        }
        // Get links ready for what's on the home screen.
        let ids: Vec<String> = app.lib.history.iter().take(4).map(|t| t.id.clone()).collect();
        app.preload(&ids, false);
        app
    }

    /// Pick up where you left off: last song, queue and position (paused).
    fn restore_session(&mut self) {
        let Some(sess) = self.lib.session.clone() else { return };
        let Some(t) = sess.queue.get(sess.pos).cloned() else { return };
        self.queue = sess.queue;
        self.queue_pos = sess.pos;
        self.duration = t.duration_secs.map(Duration::from_secs);
        self.resume_at = (sess.position > 3.0).then(|| Duration::from_secs_f32(sess.position));
        self.preload(&[t.id.clone()], true);
        self.load_similar(&t);
        self.now = Some(t);
    }

    fn save_session(&mut self) {
        if self.now.is_none() || self.queue.is_empty() {
            return;
        }
        let position = if self.state == State::Playing {
            self.position().as_secs_f32()
        } else {
            self.resume_at.map(|d| d.as_secs_f32()).unwrap_or(0.0)
        };
        // Keep the saved queue a sensible size.
        let start = self.queue_pos.saturating_sub(50);
        let queue: Vec<Track> = self.queue.iter().skip(start).take(250).cloned().collect();
        self.lib.session = Some(store::Session { queue, pos: self.queue_pos - start, position });
        self.lib.save();
        self.session_saved = Instant::now();
    }

    /// "More like this" for a song (YouTube Music's song radio).
    pub fn load_similar(&mut self, t: &Track) {
        if self.similar.contains_key(&t.id) || t.id.starts_with("file:") {
            return;
        }
        self.similar.insert(t.id.clone(), None);
        let (tx, ctx, id) = (self.tx.clone(), self.ctx.clone(), t.id.clone());
        let (artist, ytdlp, source) = (t.artist.clone(), self.ytdlp.clone(), self.settings.search_source);
        std::thread::spawn(move || {
            let mut tracks = ytmusic::radio(&id).unwrap_or_default();
            // No radio for this one: more from the same artist instead.
            if tracks.is_empty() && !artist.is_empty() {
                if let (Ok(t), _) = search_any(&format!("{artist} songs"), ytdlp.as_deref(), source) {
                    tracks = t.into_iter().filter(|x| x.id != id).take(20).collect();
                }
            }
            let _ = tx.send(Msg::Similar { id, tracks });
            ctx.request_repaint();
        });
    }

    fn next_req(&mut self) -> u64 {
        self.req_counter += 1;
        self.req_counter
    }

    pub fn set_status(&mut self, s: impl Into<String>) {
        self.status = s.into();
        self.status_at = Instant::now();
    }

    /// The player for the song playing now.
    fn player(&self) -> Option<&Arc<Player>> {
        self.audio.as_ref().map(|a| &a.decks[self.deck])
    }

    pub fn apply_volume(&self) {
        if let Some(a) = &self.audio {
            let v = self.lib.volume.clamp(0.0, 1.0);
            for d in &a.decks {
                d.set_volume(v * v); // squared feels natural
            }
        }
    }

    pub fn apply_fx_settings(&self) {
        self.fx.normalize.store(self.settings.normalize, Ordering::Relaxed);
        self.fx.skip_silence.store(self.settings.skip_silence, Ordering::Relaxed);
        self.fx.set_eq(self.settings.eq_preset);
    }

    /// While a song plays, wake the app logic a few times a second even if
    /// the window is minimized (so the next song still starts on time).
    fn start_ticker(&self) {
        let (flag, ctx) = (self.playing_flag.clone(), self.ctx.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            if flag.load(Ordering::Relaxed) {
                ctx.request_repaint();
            }
        });
    }

    /// Wrap a decoded song in the effects chain (volume evening, fades, EQ,
    /// skip silence, visualizer levels).
    fn wrap(&self, src: BoxSource, ctl: Arc<FxCtl>, loudness: Option<f64>) -> Fx<BoxSource> {
        Fx::new(src, self.fx.clone(), ctl, loudness)
    }

    pub fn change_volume(&mut self, delta: f32) {
        self.lib.volume = (self.lib.volume + delta).clamp(0.0, 1.0);
        self.apply_volume();
    }

    pub fn format(&self) -> &'static str {
        self.settings.quality.format()
    }

    /// Look up stream links ahead of time (if enabled).
    pub fn preload(&self, ids: &[String], urgent: bool) {
        if !self.settings.preload && !urgent {
            return;
        }
        let ids: Vec<String> = ids
            .iter()
            .filter(|i| !i.starts_with("file:") && self.lib.local_file(i).is_none())
            .cloned()
            .collect();
        self.resolver.want(&ids, urgent);
    }

    // ---------- navigation ----------

    pub fn go(&mut self, v: View) {
        self.now_view = false;
        self.suggest.open = false;
        if self.view.same_place(&v) {
            self.view = v;
            self.on_enter_view();
            return;
        }
        let old = std::mem::replace(&mut self.view, v);
        self.back.push(old);
        if self.back.len() > 50 {
            self.back.remove(0);
        }
        self.fwd.clear();
        self.on_enter_view();
    }
    pub fn go_back(&mut self) {
        if self.now_view {
            self.now_view = false;
        } else if let Some(v) = self.back.pop() {
            let cur = std::mem::replace(&mut self.view, v);
            self.fwd.push(cur);
            self.on_enter_view();
        }
    }
    pub fn go_forward(&mut self) {
        if let Some(v) = self.fwd.pop() {
            let cur = std::mem::replace(&mut self.view, v);
            self.back.push(cur);
            self.on_enter_view();
        }
    }
    pub fn can_back(&self) -> bool {
        self.now_view || !self.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.fwd.is_empty()
    }
    fn on_enter_view(&mut self) {
        match &self.view {
            View::Search(s) => self.query = s.query.clone(),
            View::Downloads => {
                if self.lib.refresh_downloads(&self.settings.download_dir()) {
                    self.lib.save();
                }
            }
            View::Settings => self.load_ytdlp_info(),
            View::Home => {
                // Freshen recommendations after a few new plays.
                let stale = self.recs_at.is_none_or(|t| t.elapsed() > Duration::from_secs(20 * 60));
                if !self.recs_loading && (self.plays_since_recs >= 3 || stale) {
                    self.load_recs();
                }
            }
            _ => {}
        }
    }

    /// Every view, current and in history (to deliver async results).
    fn all_views_mut(&mut self) -> impl Iterator<Item = &mut View> {
        std::iter::once(&mut self.view).chain(self.back.iter_mut()).chain(self.fwd.iter_mut())
    }

    // ---------- search ----------

    pub fn start_search(&mut self, q: &str) {
        let q = q.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.query = q.clone();
        self.suggest.open = false;
        let req = self.next_req();
        let link = ytdlp::video_id_from_link(&q);
        self.go(View::Search(SearchView {
            query: q.clone(),
            req,
            loading: true,
            songs: vec![],
            albums: vec![],
            albums_loading: link.is_none(),
            tab: SearchTab::Songs,
        }));

        let (tx, ctx, ytdlp) = (self.tx.clone(), self.ctx.clone(), self.ytdlp.clone());
        let source = self.settings.search_source;
        let q2 = q.clone();
        let link2 = link.clone();
        std::thread::spawn(move || {
            // A pasted YouTube link: just that one song.
            if let Some(id) = link2 {
                let result = match &ytdlp {
                    Some(bin) => ytdlp::lookup(bin, &id).map(|t| vec![t]),
                    None => Err("yt-dlp not found".into()),
                };
                let _ = tx.send(Msg::Search { req, result, source: "link" });
                ctx.request_repaint();
                return;
            }
            let (result, src) = search_any(&q2, ytdlp.as_deref(), source);
            let _ = tx.send(Msg::Search { req, result, source: src });
            ctx.request_repaint();
        });
        if link.is_none() {
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let result = ytmusic::search_albums(&q);
                let _ = tx.send(Msg::Albums { req, result });
                ctx.request_repaint();
            });
        }
    }

    /// Typing in the search box: ask for suggestions after a short pause.
    pub fn query_changed(&mut self) {
        self.suggest.typed_at = Some(Instant::now());
        self.suggest.open = !self.query.trim().is_empty();
    }

    fn maybe_suggest(&mut self) {
        let Some(t) = self.suggest.typed_at else { return };
        if t.elapsed() < Duration::from_millis(220) {
            return;
        }
        self.suggest.typed_at = None;
        let q = self.query.trim().to_string();
        if q.is_empty() || q == self.suggest.for_query || !self.settings.suggestions || ytdlp::video_id_from_link(&q).is_some() {
            return;
        }
        let req = self.next_req();
        self.suggest.req = req;
        self.suggest.for_query = q.clone();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let (texts, songs, albums) = ytmusic::suggestions(&q).unwrap_or_default();
            let _ = tx.send(Msg::Suggest { req, texts, songs, albums });
            ctx.request_repaint();
        });
    }

    /// Songs from your own liked / history / downloads that match what you type.
    pub fn local_matches(&self, limit: usize) -> Vec<Track> {
        let q = self.query.trim().to_lowercase();
        if q.chars().count() < 2 {
            return vec![];
        }
        let mut out: Vec<Track> = Vec::new();
        for t in self.lib.liked.iter().chain(&self.lib.history).chain(self.lib.downloads.iter().map(|d| &d.track)) {
            if out.len() >= limit {
                break;
            }
            let hay = format!("{} {}", t.title, t.artist).to_lowercase();
            if q.split_whitespace().all(|w| hay.contains(w)) && !out.iter().any(|o| o.id == t.id) {
                out.push(t.clone());
            }
        }
        out
    }

    pub fn open_album(&mut self, album: Album) {
        let id = album.browse_id.clone();
        self.go(View::Album(AlbumView { album, tracks: vec![], loading: true, error: None }));
        let (tx, ctx, ytdlp) = (self.tx.clone(), self.ctx.clone(), self.ytdlp.clone());
        std::thread::spawn(move || {
            let result = ytmusic::album(&id).or_else(|e| match &ytdlp {
                Some(bin) => ytdlp::album(bin, &id).map_err(|e2| format!("{e}; {e2}")),
                None => Err(e),
            });
            let _ = tx.send(Msg::AlbumPage { id, result });
            ctx.request_repaint();
        });
    }

    /// Open the album a song belongs to (or search for it).
    pub fn open_album_of(&mut self, t: &Track) {
        match (&t.album_id, &t.album) {
            (Some(id), name) => self.open_album(Album {
                browse_id: id.clone(),
                title: name.clone().unwrap_or_default(),
                artist: t.artist.clone(),
                kind: "Album".into(),
                year: String::new(),
                thumbnail: t.thumbnail.clone(),
            }),
            (None, Some(name)) => {
                let q = format!("{} {}", t.artist, name);
                self.start_search(&q);
                if let View::Search(s) = &mut self.view {
                    s.tab = SearchTab::Albums;
                }
            }
            _ => {}
        }
    }

    // ---------- recommendations ----------

    /// Build the home screen rows from YouTube Music's song radio, seeded
    /// with what you've played and liked.
    /// Refresh the top charts in the background (old ones stay meanwhile).
    pub fn load_charts(&mut self, force: bool) {
        if self.charts_loading {
            return;
        }
        let stale: Vec<_> = charts::LISTS
            .iter()
            .filter(|l| force || !self.charts.iter().any(|c| c.id == l.0 && charts::is_fresh(c)))
            .copied()
            .collect();
        if stale.is_empty() {
            return;
        }
        self.charts_loading = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            for (id, title, sub) in stale {
                match charts::fetch(id, title, sub) {
                    Ok(c) => {
                        let _ = tx.send(Msg::Chart(c));
                        ctx.request_repaint();
                    }
                    Err(e) => diag::log(&format!("chart {title}: {e}")),
                }
            }
            let _ = tx.send(Msg::ChartsDone);
            ctx.request_repaint();
        });
    }

    pub fn load_recs(&mut self) {
        self.recs_loading = true;
        self.recs_at = Some(Instant::now());
        self.plays_since_recs = 0;
        let history: Vec<Track> = self.lib.history.iter().take(30).cloned().collect();
        let liked: Vec<Track> = self.lib.liked.iter().take(20).cloned().collect();
        let (tx, ctx, ytdlp) = (self.tx.clone(), self.ctx.clone(), self.ytdlp.clone());
        let source = self.settings.search_source;
        std::thread::spawn(move || {
            let sections = build_recs(&history, &liked, ytdlp.as_deref(), source);
            let _ = tx.send(Msg::Recs { sections });
            ctx.request_repaint();
        });
    }

    // ---------- playback ----------

    fn start_seeker(&mut self) {
        let Some(a) = &self.audio else { return };
        let decks = a.decks.clone();
        let fxg = self.fx.clone();
        let (stx, srx) = channel::<SeekCmd>();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let base = self.pos_base.clone();
        // Seeking waits for the audio thread to confirm, which can take a
        // while (or forever, at the very end of a song). Doing it here keeps
        // the window responsive no matter what.
        std::thread::spawn(move || {
            let run = |cmd: SeekCmd| {
                match cmd {
                    SeekCmd::Seek { req, deck, to } => {
                        base[deck].store(0, Ordering::Relaxed);
                        let _ = decks[deck].try_seek(to);
                        let _ = tx.send(Msg::Seeked { req, rebuilt: false });
                    }
                    SeekCmd::Rebuild { req, deck, to, stream, paused, ctl } => {
                        stream.detach_readers();
                        if let Ok(src) = open_complete(&stream) {
                            let p = &decks[deck];
                            p.clear();
                            base[deck].store(0, Ordering::Relaxed);
                            p.append(Fx::new(src, fxg.clone(), ctl, stream.loudness()));
                            if !paused {
                                p.play();
                            }
                            let _ = p.try_seek(to);
                        }
                        let _ = tx.send(Msg::Seeked { req, rebuilt: true });
                    }
                    SeekCmd::Partial { req, deck, to, stream, paused, ctl } => {
                        stream.detach_readers();
                        match open_at(&stream, to) {
                            Ok(src) => {
                                let p = &decks[deck];
                                p.clear();
                                base[deck].store(to.as_millis() as u64, Ordering::Relaxed);
                                p.append(Fx::new(src, fxg.clone(), ctl, stream.loudness()));
                                if !paused {
                                    p.play();
                                }
                            }
                            Err(e) => diag::log(&format!("seek while loading failed: {e}")),
                        }
                        let _ = tx.send(Msg::Seeked { req, rebuilt: false });
                    }
                    SeekCmd::Start { req, deck, src, play, old } => {
                        if let Some(o) = old {
                            o.detach_readers();
                        }
                        let p = &decks[deck];
                        p.clear();
                        base[deck].store(0, Ordering::Relaxed);
                        p.append(src);
                        if play {
                            p.play();
                        } else {
                            p.pause();
                        }
                        let _ = tx.send(Msg::Seeked { req, rebuilt: false });
                    }
                }
                ctx.request_repaint();
            };
            while let Ok(mut cmd) = srx.recv() {
                // Only the newest seek matters, but every song start is done.
                while let Ok(newer) = srx.try_recv() {
                    if matches!(cmd, SeekCmd::Start { .. }) {
                        run(cmd);
                    }
                    cmd = newer;
                }
                run(cmd);
            }
        });
        self.seeker = Some(stx);
    }

    /// Start the next song fading in over the end of this one.
    fn crossfade_to(&mut self, next: usize, secs: f32) {
        let old = self.deck;
        if let Some(c) = &self.deck_ctl[old] {
            c.fade_to(0.0, secs);
        }
        self.fading = Some((old, Instant::now(), secs, self.current.take()));
        self.deck = 1 - old;
        self.crossfade_in = Some(secs);
        self.xfade_call = true;
        self.play_at(self.queue.clone(), next);
    }

    /// Play `queue[pos]`: from a downloaded file, from a link looked up in
    /// advance (fast), or through yt-dlp.
    pub fn play_at(&mut self, queue: Vec<Track>, pos: usize) {
        let Some(track) = queue.get(pos).cloned() else { return };
        if self.audio.is_none() {
            self.set_status("no audio output device");
            return;
        }
        let local = self.lib.local_file(&track.id);
        // Continuing the restored song? Then jump to where it was.
        let resume = match (&self.now, self.resume_at.take()) {
            (Some(n), Some(at)) if n.id == track.id && self.state == State::Idle => Some(at),
            _ => None,
        };
        self.resuming = resume.map(|at| (at, Instant::now()));
        self.queue = queue;
        self.queue_pos = pos;
        self.play_req += 1;
        let req = self.play_req;
        self.pending_seek = None;
        self.seek_drag = None;
        self.scrub = None;

        // only the play_at call made by crossfade_to may fade in
        let crossfading = self.crossfade_in.is_some() && std::mem::take(&mut self.xfade_call);
        if !crossfading {
            self.crossfade_in = None;
        }
        if self.audio.is_some() {
            if crossfading {
                self.release_deck(self.deck);
            } else {
                // a normal change: stop both decks (ends any crossfade)
                self.release_deck(0);
                self.release_deck(1);
                if let Some((_, _, _, Some(st))) = self.fading.take() {
                    st.cancel();
                }
            }
        }
        self.fx.clear_levels();
        self.state = State::Loading;
        self.now = Some(track.clone());
        self.duration = track.duration_secs.map(Duration::from_secs);
        self.seekable = false;
        self.play_started = Some(Instant::now());
        self.lib.played(&track);
        self.lib.save();
        self.plays_since_recs += 1;
        if self.np_tab == NpTab::Lyrics {
            self.ensure_lyrics();
        }
        self.load_similar(&track);
        self.save_session();

        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());

        // Downloaded: play the file.
        if let Some(path) = local {
            if let Some(old) = self.current.take() {
                old.cancel();
            }
            std::thread::spawn(move || {
                let result = std::fs::File::open(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|f| Decoder::try_from(f).map_err(|e| e.to_string()))
                    .map(|d| (Box::new(d) as BoxSource, true));
                let _ = tx.send(Msg::Ready { req, track, result });
                ctx.request_repaint();
            });
            return;
        }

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
            if reuse.as_ref().is_none_or(|r| !Arc::ptr_eq(r, &old)) {
                old.cancel();
            }
        }
        let stream = match reuse {
            Some(s) => s,
            None => match self.new_stream(&track) {
                Ok(s) => s,
                Err(e) => {
                    self.state = State::Idle;
                    self.set_status(e);
                    return;
                }
            },
        };
        self.current = Some(stream.clone());

        // Get the next song's link ready too.
        if let Some(n) = self.next_index().and_then(|i| self.queue.get(i)) {
            self.preload(&[n.id.clone()], true);
        }

        std::thread::spawn(move || {
            let result = open_streaming(&stream).map(|s| (s, false));
            let _ = tx.send(Msg::Ready { req, track, result });
            ctx.request_repaint();
        });
    }

    fn new_stream(&self, track: &Track) -> Result<Arc<Stream>, String> {
        // yt-dlp is only a fallback: phones don't have it at all
        let bin = self.ytdlp.as_deref();
        match self.resolver.get(&track.id) {
            Some(link) => Ok(stream::start_direct(bin, track, link, self.format())),
            None => stream::start(bin, track, self.format()),
        }
    }

    /// Empty a deck without waiting: its stream readers let go first, so
    /// the audio thread is never stuck on bytes that aren't coming, and the
    /// UI thread never waits on the audio thread.
    fn release_deck(&mut self, d: usize) {
        if let Some(s) = self.deck_stream[d].take() {
            s.detach_readers();
        }
        if let Some(a) = &self.audio {
            let p = &a.decks[d];
            for _ in 0..p.len() {
                p.skip_one();
            }
        }
    }

    fn start_source(&mut self, src: BoxSource, seekable: bool) {
        if self.audio.is_none() {
            return;
        }
        if let Some(d) = src.total_duration() {
            self.duration = Some(d);
        }
        let fade = self.crossfade_in.take();
        let ctl = FxCtl::new(if fade.is_some() { 0.0 } else { 1.0 });
        if let Some(secs) = fade {
            ctl.fade_to(1.0, secs);
        }
        let loudness = self.current.as_ref().and_then(|s| s.loudness());
        let wrapped = self.wrap(src, ctl.clone(), loudness);
        self.deck_ctl[self.deck] = Some(ctl);
        let Some(tx) = self.seeker.clone() else { return };
        self.pos_base[self.deck].store(0, Ordering::Relaxed);
        self.seekable = seekable;
        self.state = State::Playing;
        // Streaming a restored song: stay paused until it can jump (see poll).
        let play = !matches!(self.resuming, Some(_) if !seekable);
        self.seek_req += 1;
        let req = self.seek_req;
        let old = std::mem::replace(&mut self.deck_stream[self.deck], self.current.clone());
        let old = old.filter(|o| self.current.as_ref().is_none_or(|c| !Arc::ptr_eq(o, c)));
        let _ = tx.send(SeekCmd::Start { req, deck: self.deck, src: wrapped, play, old });
        // until the audio thread has it, don't treat the empty player as "song over"
        self.pending_seek = Some((self.resuming.map(|r| r.0).unwrap_or_default(), Instant::now()));
        if let Some((at, _)) = self.resuming {
            // A downloaded file can jump straight there.
            if seekable {
                self.resuming = None;
                self.seek(at);
            }
        }
        if let Some(t) = self.play_started.take() {
            log_timing(t.elapsed());
        }
    }

    pub fn is_paused(&self) -> bool {
        self.player().is_none_or(|p| p.is_paused())
    }

    pub fn position(&self) -> Duration {
        if let Some((to, _)) = self.resuming {
            return to;
        }
        if self.state == State::Idle {
            if let Some(r) = self.resume_at {
                return r;
            }
        }
        if let Some((to, at)) = self.pending_seek {
            if at.elapsed() < Duration::from_secs(3) {
                return to;
            }
        }
        match self.player() {
            Some(p) if self.state == State::Playing => {
                // add back any silence that was skipped, so the clock (and
                // synced lyrics) stay right
                Duration::from_millis(self.pos_base[self.deck].load(Ordering::Relaxed))
                    + p.get_pos()
                    + self.deck_ctl[self.deck].as_ref().map(|c| c.skipped()).unwrap_or_default()
            }
            _ => Duration::ZERO,
        }
    }

    /// How much of the current song is in memory, 0..1 (estimate).
    pub fn buffered(&self) -> f32 {
        if self.seekable {
            return 1.0;
        }
        let Some(s) = &self.current else { return 0.0 };
        if s.is_complete() {
            return 1.0;
        }
        let secs = self.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0);
        if secs <= 0.0 {
            return 0.0;
        }
        // YouTube AAC audio is ~130 kbit/s.
        (s.len() as f32 / (secs * 16_400.0)).min(0.99)
    }

    pub fn toggle_pause(&mut self) {
        match self.state {
            State::Playing if self.resuming.is_some() => {}
            State::Playing => {
                if let Some(a) = &self.audio {
                    let paused = a.decks[self.deck].is_paused();
                    // both decks, so a crossfade pauses as a whole
                    for d in &a.decks {
                        if paused { d.play() } else { d.pause() }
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

    /// Seek without ever blocking the window.
    pub fn seek(&mut self, to: Duration) {
        if self.state != State::Playing {
            return;
        }
        // Seeking to (or past) the end just moves on.
        if let Some(d) = self.duration {
            if to + Duration::from_millis(1500) >= d {
                self.on_track_end();
                return;
            }
        }
        let Some(tx) = self.seeker.clone() else { return };
        self.seek_req += 1;
        let req = self.seek_req;
        let deck = self.deck;
        if self.seekable {
            let _ = tx.send(SeekCmd::Seek { req, deck, to });
        } else {
            match self.current.clone() {
                Some(s) if s.is_complete() => {
                    let ctl = FxCtl::new(1.0);
                    self.deck_ctl[deck] = Some(ctl.clone());
                    let _ = tx.send(SeekCmd::Rebuild { req, deck, to, stream: s, paused: self.is_paused(), ctl });
                }
                // still downloading: start again from the right part of the song
                Some(s) if s.index().is_some() => {
                    let ctl = FxCtl::new(1.0);
                    self.deck_ctl[deck] = Some(ctl.clone());
                    let _ = tx.send(SeekCmd::Partial { req, deck, to, stream: s, paused: self.is_paused(), ctl });
                }
                _ => {
                    self.set_status("still loading — you can seek in a moment");
                    return;
                }
            }
        }
        self.pending_seek = Some((to, Instant::now()));
    }

    pub fn seek_by(&mut self, secs: f32) {
        let p = self.position().as_secs_f32();
        self.seek(Duration::from_secs_f32((p + secs).max(0.0)));
    }

    fn next_index(&self) -> Option<usize> {
        if self.queue.is_empty() {
            return None;
        }
        if self.shuffle && self.queue.len() > 1 {
            // picked once per song, so preloading and crossfade know what's next
            let key = (self.queue_pos, self.queue.len());
            if let Some((k, i)) = self.shuffle_pick.get() {
                if k == key {
                    return Some(i);
                }
            }
            let mut i = fastrand::usize(..self.queue.len());
            if i == self.queue_pos {
                i = (i + 1) % self.queue.len();
            }
            self.shuffle_pick.set(Some((key, i)));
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
        match self.next_index() {
            Some(i) => self.play_at(self.queue.clone(), i),
            None => self.queue_ran_out(),
        }
    }

    /// Play `t` now as the next song in the queue, so Previous goes back to
    /// the song that was playing (tapping a song under the player).
    pub fn play_now_keep(&mut self, t: Track) {
        let mut q = self.queue.clone();
        let at = if self.now.is_some() && !q.is_empty() { self.queue_pos + 1 } else { 0 };
        if let Some(i) = q.iter().position(|x| x.id == t.id) {
            if i >= at {
                q.remove(i);
            }
        }
        let at = at.min(q.len());
        q.insert(at, t);
        self.play_at(q, at);
    }

    pub fn prev(&mut self) {
        // Like most players: restart if we're more than 5 s in (press again to go back).
        if self.state == State::Playing && self.position() > Duration::from_secs(5) {
            self.seek(Duration::ZERO);
            return;
        }
        if self.queue_pos > 0 {
            self.play_at(self.queue.clone(), self.queue_pos - 1);
        } else {
            self.seek(Duration::ZERO);
        }
    }

    /// Nothing left in the queue: keep going with similar songs (if that's
    /// on), otherwise stop cleanly.
    fn queue_ran_out(&mut self) {
        self.release_deck(self.deck);
        self.state = State::Idle;
        self.fx.clear_levels();
        self.pending_seek = None;
        let Some(last) = self.now.clone() else { return };
        if self.settings.autoplay_radio {
            if let Some(Some(sim)) = self.similar.get(&last.id) {
                let recent: HashSet<&str> = self.lib.history.iter().take(20).map(|t| t.id.as_str()).collect();
                let fresh: Vec<Track> = sim.iter().filter(|t| !recent.contains(t.id.as_str())).take(25).cloned().collect();
                if !fresh.is_empty() {
                    let start = self.queue.len();
                    self.queue.extend(fresh);
                    self.play_at(self.queue.clone(), start);
                    self.set_status("playing similar songs");
                    return;
                }
            }
        }
        if self.settings.autoplay_radio && self.radio_for.as_deref() != Some(&last.id) && !last.id.starts_with("file:") {
            self.radio_for = Some(last.id.clone());
            self.set_status("queue finished — finding similar songs…");
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let tracks = ytmusic::radio(&last.id).unwrap_or_default();
                let _ = tx.send(Msg::Radio { after: last.id, tracks });
                ctx.request_repaint();
            });
        } else {
            self.set_status("end of the queue");
        }
    }

    fn on_track_end(&mut self) {
        self.fx.clear_levels();
        if self.repeat == Repeat::One {
            self.play_at(self.queue.clone(), self.queue_pos);
        } else if self.next_index().is_some() {
            self.next();
        } else {
            self.queue_ran_out();
        }
    }

    pub fn start_import(&mut self, source: spotify::Source) {
        if let Some(j) = &self.import {
            j.stop.store(true, Ordering::Relaxed);
        }
        let ctx = self.ctx.clone();
        self.import = Some(spotify::start(source, move || ctx.request_repaint()));
    }

    /// Put finished (or stopped) import results into Liked songs, keeping
    /// the source's order at the top.
    fn apply_import(&mut self) {
        let Some(job) = self.import.clone() else { return };
        let mut st = job.lock();
        let finished = st.phase == spotify::Phase::Done;
        if !finished || st.applied {
            return;
        }
        st.applied = true;
        let found: Vec<Track> = st.results.iter().flatten().cloned().collect();
        drop(st);
        let mut added = 0;
        let mut fresh: Vec<Track> = Vec::new();
        for t in found {
            if !self.lib.is_liked(&t.id) && !fresh.iter().any(|f| f.id == t.id) {
                fresh.push(t);
                added += 1;
            }
        }
        fresh.extend(std::mem::take(&mut self.lib.liked));
        self.lib.liked = fresh;
        self.lib.save();
        if added > 0 {
            self.set_status(format!("added {added} songs to Liked songs"));
        }
    }

    /// Work that must keep happening while no frames are drawn (the Android
    /// app in the background): change songs on time, finish imports.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn background_tick(&mut self) {
        self.poll();
        self.apply_import();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.sync_platform();
        self.sync_platform();
    }

    /// Keep the phone's notification in step, and act on its buttons and
    /// the back button.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    fn sync_platform(&mut self) {
        if let Some((name, text)) = platform::take_picked_file() {
            self.start_import(spotify::Source::Text { name, text });
        }
        for cmd in platform::take_commands() {
            let playing = self.state == State::Playing && !self.is_paused();
            match cmd {
                platform::Cmd::PlayPause => self.toggle_pause(),
                platform::Cmd::Next => self.next(),
                platform::Cmd::Prev => self.prev(),
                platform::Cmd::Seek(d) => self.seek(d),
                platform::Cmd::Play if !playing => self.toggle_pause(),
                platform::Cmd::Pause if playing => self.toggle_pause(),
                _ => {}
            }
        }
        let playing = self.state != State::Idle && !self.is_paused();
        match &self.now {
            Some(t) => platform::set_now_playing(&t.id, &t.title, &t.artist, playing, self.position(), self.duration, &t.cover_url()),
            None => platform::set_now_playing("", "", "", false, Duration::ZERO, None, ""),
        }
    }

    /// Save everything (Android can stop the app without warning).
    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn save_all(&mut self) {
        self.save_session();
        self.lib.save();
        self.settings.save();
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        if self.settings.keep_shuffle {
            self.lib.shuffle = self.shuffle;
            self.lib.save();
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
    }

    /// Put a song right after the current one.
    pub fn play_next(&mut self, t: &Track) {
        if self.queue.is_empty() || self.now.is_none() {
            self.play_at(vec![t.clone()], 0);
            return;
        }
        let at = (self.queue_pos + 1).min(self.queue.len());
        self.queue.insert(at, t.clone());
        self.preload(&[t.id.clone()], true);
        self.set_status(format!("“{}” plays next", t.title));
    }

    pub fn add_to_queue(&mut self, t: &Track) {
        if self.queue.is_empty() || self.now.is_none() {
            self.play_at(vec![t.clone()], 0);
            return;
        }
        self.queue.push(t.clone());
        self.set_status(format!("added “{}” to the queue", t.title));
    }

    pub fn remove_from_queue(&mut self, i: usize) {
        if i < self.queue.len() && i != self.queue_pos {
            self.queue.remove(i);
            if i < self.queue_pos {
                self.queue_pos -= 1;
            }
        }
    }

    /// Once the current song is fully in memory, start streaming the next
    /// one so it plays without a gap. Nothing is saved to disk.
    fn stream_ahead(&mut self) {
        let Some(cur) = &self.current else { return };
        if !cur.is_finished() || self.repeat == Repeat::One {
            return;
        }
        let Some(next) = self.next_index().and_then(|i| self.queue.get(i)).cloned() else { return };
        if self.lib.local_file(&next.id).is_some() || self.upcoming.as_ref().is_some_and(|u| u.track_id == next.id) {
            return;
        }
        if let Some(old) = self.upcoming.take() {
            old.cancel();
        }
        self.upcoming = self.new_stream(&next).ok();
    }

    // ---------- library ----------

    pub fn toggle_like(&mut self, t: &Track) {
        let liked = self.lib.toggle_like(t);
        self.lib.save();
        self.set_status(if liked { format!("liked “{}”", t.title) } else { format!("removed “{}” from liked", t.title) });
    }

    /// The download button: save the song to the downloads folder.
    pub fn download(&mut self, t: &Track) {
        if self.lib.local_file(&t.id).is_some() {
            self.set_status(format!("“{}” is already downloaded", t.title));
            return;
        }
        let dir = self.settings.download_dir();
        // Already have the whole song in memory? Write it straight out.
        let in_memory = self.current.as_ref().filter(|s| s.track_id == t.id).and_then(|s| s.bytes());
        let (bin, t, tx, ctx) = (self.ytdlp.clone(), t.clone(), self.tx.clone(), self.ctx.clone());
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
                    // no yt-dlp (phones): fetch it the same way songs stream
                    None => stream::fetch_whole(&t, "bestaudio[ext=m4a]/bestaudio").and_then(|bytes| {
                        let p = dir.join(format!("{}.m4a", ytdlp::file_stem(&t)));
                        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&p, &bytes)).map(|_| p).map_err(|e| e.to_string())
                    }),
                },
            };
            let _ = tx.send(Msg::Saved { track: t, result });
            ctx.request_repaint();
        });
    }

    pub fn delete_download(&mut self, t: &Track) {
        if let Some(p) = self.lib.local_file(&t.id) {
            let _ = std::fs::remove_file(&p);
        }
        self.lib.downloads.retain(|d| d.track.id != t.id);
        self.lib.save();
        self.set_status(format!("deleted “{}”", t.title));
    }

    pub fn ensure_lyrics(&mut self) {
        let Some(t) = self.now.clone() else { return };
        if self.lyrics.contains_key(&t.id) {
            return;
        }
        self.lyrics.insert(t.id.clone(), LyricsState::Loading);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let only = self.settings.lyrics_source();
        std::thread::spawn(move || {
            let id = t.id.clone();
            let (tx2, ctx2, id2) = (tx.clone(), ctx.clone(), id.clone());
            lyrics::fetch_all(&t, only, move |l| {
                let _ = tx2.send(Msg::Lyrics { id: id2.clone(), lyrics: l });
                ctx2.request_repaint();
            });
            // all sources done: let the app know, even if nobody had any
            let _ = tx.send(Msg::Lyrics { id, lyrics: lyrics::Lyrics::None });
            ctx.request_repaint();
        });
    }

    // ---------- settings ----------

    pub fn settings_changed(&mut self) {
        theme::set_accent(self.settings.accent);
        art::set_style(self.settings.charset);
        art::set_full_colour(self.settings.full_colour);
        self.apply_fx_settings();
        self.ctx.set_zoom_factor(self.settings.ui_scale);
        self.settings.save();
    }

    pub fn quality_changed(&mut self) {
        self.resolver.reset(self.format().to_string());
        if let Some(u) = self.upcoming.take() {
            u.cancel();
        }
        self.settings.save();
    }

    pub fn load_ytdlp_info(&mut self) {
        let Some(bin) = self.ytdlp.clone() else {
            self.ytdlp_info = "not found".into();
            return;
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let v = ytdlp::plain_command(&bin)
                .arg("--version")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_else(|e| e.to_string());
            let _ = tx.send(Msg::YtdlpInfo(format!("{v}  ·  {}", bin.display())));
            ctx.request_repaint();
        });
    }

    pub fn update_ytdlp(&mut self) {
        let Some(bin) = self.ytdlp.clone() else { return };
        self.ytdlp_info = "updating…".into();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let out = ytdlp::plain_command(&bin).arg("-U").output();
            let msg = match out {
                Ok(o) => {
                    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                    all.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("done").trim().to_string()
                }
                Err(e) => e.to_string(),
            };
            let _ = tx.send(Msg::YtdlpInfo(msg));
            ctx.request_repaint();
        });
    }

    pub fn is_fullscreen(&self) -> bool {
        self.ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }

    pub fn toggle_fullscreen(&self) {
        let fs = self.is_fullscreen();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
    }

    // ---------- per-frame ----------

    fn poll(&mut self) {
        if !self.update_told {
            let avail = updater::lock(&self.update).available.as_ref().map(|r| r.version.clone());
            if let Some(v) = avail {
                self.update_told = true;
                if !ui::is_mobile() {
                    self.set_status(format!("tunebox {v} is out — settings ▸ updates"));
                }
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Search { req, result, source } => {
                    let mut ids = vec![];
                    let mut status = None;
                    for v in self.all_views_mut() {
                        if let View::Search(s) = v {
                            if s.req == req {
                                s.loading = false;
                                match &result {
                                    Ok(t) => {
                                        s.songs = t.clone();
                                        ids = t.iter().take(6).map(|t| t.id.clone()).collect();
                                        if t.is_empty() {
                                            status = Some("no results".to_string());
                                        } else if source == "YouTube (yt-dlp)" {
                                            status = Some(format!("results from {source}"));
                                        }
                                    }
                                    Err(e) => status = Some(format!("search failed: {e}")),
                                }
                            }
                        }
                    }
                    if let Some(s) = status {
                        self.set_status(s);
                    }
                    // Have links ready for the top results.
                    self.preload(&ids, false);
                }
                Msg::Albums { req, result } => {
                    for v in self.all_views_mut() {
                        if let View::Search(s) = v {
                            if s.req == req {
                                s.albums_loading = false;
                                s.albums = result.clone().unwrap_or_default();
                            }
                        }
                    }
                }
                Msg::AlbumPage { id, result } => {
                    let mut first_ids = vec![];
                    for v in self.all_views_mut() {
                        if let View::Album(a) = v {
                            if a.album.browse_id == id {
                                a.loading = false;
                                match &result {
                                    Ok((al, tracks)) => {
                                        if !al.title.is_empty() {
                                            a.album = al.clone();
                                        }
                                        a.tracks = tracks.clone();
                                        first_ids = tracks.iter().take(3).map(|t| t.id.clone()).collect();
                                    }
                                    Err(e) => a.error = Some(e.clone()),
                                }
                            }
                        }
                    }
                    self.preload(&first_ids, false);
                }
                Msg::Suggest { req, texts, songs, albums } if req == self.suggest.req => {
                    self.suggest.texts = texts;
                    self.suggest.songs = songs;
                    self.suggest.albums = albums;
                    let ids: Vec<String> = self.suggest.songs.iter().take(2).map(|t| t.id.clone()).collect();
                    self.preload(&ids, false);
                }
                Msg::ChartsDone => self.charts_loading = false,
                Msg::Chart(c) => {
                    match self.charts.iter_mut().find(|x| x.id == c.id) {
                        Some(x) => *x = c,
                        None => self.charts.push(c),
                    }
                    let order = |id: &str| charts::LISTS.iter().position(|l| l.0 == id).unwrap_or(99);
                    self.charts.sort_by_key(|c| order(&c.id));
                    charts::save(&self.charts);
                }
                Msg::Recs { sections } => {
                    self.recs_loading = false;
                    if !sections.is_empty() {
                        let ids: Vec<String> = sections.iter().filter_map(|s| s.tracks.first()).map(|t| t.id.clone()).collect();
                        self.recs = sections;
                        self.preload(&ids, false);
                    }
                }
                Msg::Radio { after, tracks } => {
                    let still_here = self.state == State::Idle && self.now.as_ref().is_some_and(|n| n.id == after);
                    let recent: HashSet<&str> = self.lib.history.iter().take(20).map(|t| t.id.as_str()).collect();
                    let fresh: Vec<Track> = tracks.into_iter().filter(|t| !recent.contains(t.id.as_str())).take(25).collect();
                    if still_here && !fresh.is_empty() {
                        let start = self.queue.len();
                        self.queue.extend(fresh);
                        self.play_at(self.queue.clone(), start);
                        self.set_status("playing similar songs");
                    } else if still_here {
                        self.set_status("end of the queue");
                    }
                }
                Msg::Ready { req, track, result } if req == self.play_req => match result {
                    Ok((src, seekable)) => self.start_source(src, seekable),
                    Err(e) => {
                        self.state = State::Idle;
                        self.resolver.forget(&track.id);
                        self.set_status(format!("couldn't play “{}”: {e}", track.title));
                    }
                },
                Msg::Seeked { req, rebuilt } => {
                    if rebuilt {
                        self.seekable = true;
                    }
                    if req == self.seek_req {
                        self.pending_seek = None;
                    }
                }
                Msg::Lyrics { id, lyrics } => {
                    // keep the best answer so far; "None" only marks the end of the search
                    let better = match self.lyrics.get(&id) {
                        Some(LyricsState::Done(old)) => lyrics.rank() > old.rank(),
                        _ => true,
                    };
                    if better {
                        self.lyrics.insert(id, LyricsState::Done(lyrics));
                    }
                }
                Msg::Saved { track, result } => match result {
                    Ok(p) => {
                        self.lib.add_download(&track, p);
                        self.lib.save();
                        self.set_status(format!("downloaded “{}” — it's under Downloads", track.title));
                    }
                    Err(e) => self.set_status(format!("download failed: {e}")),
                },
                Msg::YtdlpInfo(s) => self.ytdlp_info = s,
                Msg::Similar { id, tracks } => {
                    let ids: Vec<String> = tracks.iter().take(2).map(|t| t.id.clone()).collect();
                    self.similar.insert(id, Some(tracks));
                    self.preload(&ids, false);
                }
                _ => {} // stale response from an older request
            }
        }

        self.maybe_suggest();

        // Restored song: once it's in memory, jump to where it was and play.
        if let Some((at, since)) = self.resuming {
            if self.state == State::Playing {
                let complete = self.current.as_ref().is_some_and(|s| s.is_complete());
                if complete {
                    self.resuming = None;
                    if let Some(tx) = &self.seeker {
                        if let Some(s) = self.current.clone() {
                            self.seek_req += 1;
                            let ctl = FxCtl::new(1.0);
                            self.deck_ctl[self.deck] = Some(ctl.clone());
                            let _ = tx.send(SeekCmd::Rebuild { req: self.seek_req, deck: self.deck, to: at, stream: s, paused: false, ctl });
                            self.pending_seek = Some((at, Instant::now()));
                        }
                    }
                } else if let Some(s) = self.current.clone().filter(|s| s.index().is_some()) {
                    // jump there now; that part downloads first
                    self.resuming = None;
                    if let Some(tx) = &self.seeker {
                        self.seek_req += 1;
                        let ctl = FxCtl::new(1.0);
                        self.deck_ctl[self.deck] = Some(ctl.clone());
                        let _ = tx.send(SeekCmd::Partial { req: self.seek_req, deck: self.deck, to: at, stream: s, paused: false, ctl });
                        self.pending_seek = Some((at, Instant::now()));
                    }
                } else if since.elapsed() > Duration::from_secs(15) {
                    // Taking too long: just play from the start.
                    self.resuming = None;
                    if let Some(p) = self.player() {
                        p.play();
                    }
                }
            } else if self.state == State::Idle {
                self.resuming = None;
            }
        }
        if self.state == State::Playing && self.session_saved.elapsed() > Duration::from_secs(10) {
            self.save_session();
        }

        // crossfade: start the next song before this one ends
        let cf = self.settings.crossfade_secs as f32;
        if cf > 0.0 && self.state == State::Playing && self.fading.is_none() && self.resuming.is_none() && self.pending_seek.is_none() && !self.is_paused() && self.repeat != Repeat::One {
            if let (Some(d), Some(i)) = (self.duration, self.next_index()) {
                let pos = self.position().as_secs_f32();
                let rem = d.as_secs_f32() - pos;
                if rem <= cf && rem > 0.5 && pos > cf {
                    let next = &self.queue[i];
                    let ready = self.lib.local_file(&next.id).is_some()
                        || self.upcoming.as_ref().is_some_and(|u| u.track_id == next.id && (u.is_complete() || u.len() > 256 * 1024));
                    if ready {
                        self.crossfade_to(i, rem.min(cf));
                    }
                }
            }
        }
        if let Some((deck, at, secs, _)) = &self.fading {
            if at.elapsed().as_secs_f32() > secs + 0.25 {
                let deck = *deck;
                self.release_deck(deck);
                if let Some((_, _, _, Some(st))) = self.fading.take() {
                    st.cancel();
                }
                self.deck_ctl[deck] = None;
            }
        }

        if self.state == State::Playing {
            let ended = self.resuming.is_none() && self.player().is_some_and(|p| p.empty());
            if ended && self.pending_seek.is_none() {
                self.on_track_end();
            }
            self.stream_ahead();
        }
        if let Some((_, at)) = self.pending_seek {
            if at.elapsed() > Duration::from_secs(3) {
                self.pending_seek = None;
            }
        }
    }
}

impl eframe::App for App {
    /// Runs before each frame, and also while the window is minimized, so
    /// songs keep changing on time in the background.
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.apply_import();
        self.playing_flag.store(self.state != State::Idle, Ordering::Relaxed);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frames += 1;
        theme::load_extra_fonts_if_needed(ui.ctx());
        if (self.frames == 10 || self.frames % 300 == 0) && std::env::var_os("TUNEBOX_DEBUG").is_some() {
            let (res, fill, galleys) = ui.ctx().fonts(|f| (f.font_image_resolution(), f.font_atlas_fill_ratio(), f.num_galleys_in_cache()));
            eprintln!("[debug] font atlas {res:?} fill {:.0}% galleys {galleys}", fill * 100.0);
        }
        theme::note_text(&self.query);
        // Draw the UI; if a bug panics while drawing, keep the app alive and
        // say so instead of crashing.
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ui::draw(self, ui)));
        if let Err(e) = res {
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "unknown error".into());
            self.set_status(format!("something went wrong: {msg}"));
        }
        if self.frames == 2 {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        // Going full screen only once the window is showing; doing it while
        // hidden leaves Windows with a half-size "full screen" window.
        if self.frames == 5 && self.settings.start_fullscreen {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        let busy = self.state != State::Idle
            || self.frames < 8
            || self.recs_loading
            || self.suggest.typed_at.is_some()
            || self.scrub.is_some()
            || self.pending_seek.is_some()
            || matches!(&self.view, View::Search(s) if s.loading || s.albums_loading)
            || matches!(&self.view, View::Album(a) if a.loading);
        if busy || self.frames < 4 {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
    }

    #[cfg(not(target_os = "android"))]
    fn on_exit(&mut self) {
        self.shutdown();
    }

    #[cfg(target_os = "android")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}

impl App {
    /// Save and stop downloads when the app closes.
    fn shutdown(&mut self) {
        self.save_session();
        if let Some(s) = self.current.take() {
            s.cancel();
        }
        if let Some(s) = self.upcoming.take() {
            s.cancel();
        }
        self.lib.save();
    }
}

/// The headphones figure from the logo, for the sidebar.
fn load_logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(include_bytes!("../assets/icon/mark-128.png")).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("logo", color, egui::TextureOptions::LINEAR))
}

/// Note how long it took from pressing play to sound (debug builds only).
fn log_timing(d: Duration) {
    if cfg!(debug_assertions) {
        eprintln!("[tunebox] time to first audio: {:.2}s", d.as_secs_f32());
    }
}

/// Recommendations: song radios for your recent and liked songs, mixed so no
/// artist dominates and songs you just heard are left out.
fn build_recs(
    history: &[Track],
    liked: &[Track],
    ytdlp: Option<&std::path::Path>,
    source: settings::SearchSource,
) -> Vec<RecSection> {
    // Seeds: the last few distinct songs you played, plus a few liked ones.
    let mut seeds: Vec<Track> = Vec::new();
    for t in history.iter().filter(|t| !t.id.starts_with("file:")) {
        if seeds.len() >= 3 {
            break;
        }
        if !seeds.iter().any(|s| s.id == t.id || (s.artist == t.artist && !t.artist.is_empty())) {
            seeds.push(t.clone());
        }
    }
    let mut liked_seeds: Vec<Track> = liked.iter().filter(|t| !seeds.iter().any(|s| s.id == t.id)).cloned().collect();
    fastrand::shuffle(&mut liked_seeds);
    liked_seeds.truncate(3);

    // Fetch all radios at once.
    let all_seeds: Vec<Track> = seeds.iter().chain(&liked_seeds).cloned().collect();
    let handles: Vec<_> = all_seeds
        .iter()
        .map(|s| {
            let id = s.id.clone();
            std::thread::spawn(move || ytmusic::radio(&id).unwrap_or_default())
        })
        .collect();
    let radios: Vec<Vec<Track>> = handles.into_iter().map(|h| h.join().unwrap_or_default()).collect();
    let (recent_radios, liked_radios) = radios.split_at(seeds.len().min(radios.len()));

    let heard: HashSet<String> = history.iter().take(25).map(|t| t.id.clone()).collect();
    let mix = |lists: &[Vec<Track>], skip: &HashSet<String>, n: usize| -> Vec<Track> {
        let mut out: Vec<Track> = Vec::new();
        let mut per_artist: HashMap<String, usize> = HashMap::new();
        let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
        for i in 0..longest {
            for l in lists {
                let Some(t) = l.get(i) else { continue };
                if out.len() >= n {
                    return out;
                }
                let a = per_artist.entry(t.artist.to_lowercase()).or_default();
                if skip.contains(&t.id) || *a >= 2 || out.iter().any(|o| o.id == t.id) {
                    continue;
                }
                *a += 1;
                out.push(t.clone());
            }
        }
        out
    };

    let mut sections = Vec::new();
    let mixed = mix(&radios, &heard, 12);
    let mut used: HashSet<String> = heard.clone();
    used.extend(mixed.iter().map(|t| t.id.clone()));
    if !mixed.is_empty() {
        sections.push(RecSection {
            title: "Mixed for you".into(),
            subtitle: "based on what you've been playing".into(),
            tracks: mixed,
        });
    }
    if let (Some(seed), Some(r)) = (seeds.first(), recent_radios.first()) {
        let because = mix(std::slice::from_ref(r), &used, 12);
        used.extend(because.iter().map(|t| t.id.clone()));
        if !because.is_empty() {
            sections.push(RecSection {
                title: format!("Because you played {}", seed.title),
                subtitle: seed.artist.clone(),
                tracks: because,
            });
        }
    }
    if !liked_radios.is_empty() {
        let fl = mix(liked_radios, &used, 12);
        if !fl.is_empty() {
            sections.push(RecSection { title: "From your likes".into(), subtitle: "similar to songs you liked".into(), tracks: fl });
        }
    }

    // Nothing played yet, or the radio didn't answer: fall back to search.
    if sections.is_empty() {
        let (q, title) = match history.first() {
            Some(t) if !t.artist.is_empty() => (format!("{} songs", t.artist), format!("More like {}", t.artist)),
            _ => ("top hits this week".to_string(), "Start here".to_string()),
        };
        if let (Ok(t), _) = search_any(&q, ytdlp, source) {
            if !t.is_empty() {
                sections.push(RecSection { title, subtitle: String::new(), tracks: t.into_iter().take(12).collect() });
            }
        }
    }
    sections
}

/// Song search with the chosen source, falling back to the other.
fn search_any(
    q: &str,
    ytdlp: Option<&std::path::Path>,
    source: settings::SearchSource,
) -> (Result<Vec<Track>, String>, &'static str) {
    if source == settings::SearchSource::YouTube {
        if let Some(bin) = ytdlp {
            if let Ok(t) = ytdlp::search(bin, q, 25) {
                if !t.is_empty() {
                    return (Ok(t), "YouTube (yt-dlp)");
                }
            }
        }
    }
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
    // ~64 KB is enough for the header and the first couple of seconds.
    if !s.wait_for(64 * 1024, Duration::from_secs(90))? {
        return Err("cancelled".into());
    }
    if s.is_complete() {
        return open_complete(s);
    }
    let build = || Decoder::builder().with_data(s.reader()).with_seekable(false).with_hint("m4a").with_gapless(true).build();
    if let Ok(d) = build() {
        return Ok(Box::new(d));
    }
    // Maybe it needs a little more first; worst case wait for the whole
    // song (files with the header at the end).
    if s.wait_for(320 * 1024, Duration::from_secs(60)).unwrap_or(false) {
        if let Ok(d) = build() {
            return Ok(Box::new(d));
        }
    }
    let t0 = Instant::now();
    while !s.is_finished() && t0.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(100));
    }
    open_complete(s)
}

/// Start a song part-way through while it's still downloading: the header,
/// then the part of the song that holds `to`, skipping ahead within it.
fn open_at(s: &Arc<Stream>, to: Duration) -> Result<BoxSource, String> {
    let idx = s.index().ok_or("no index")?;
    let (off, start) = idx.part_for(to.as_secs_f64());
    let d = Decoder::builder()
        .with_data(stream::PartReader::new(s, &idx, off))
        .with_seekable(false)
        .with_hint("m4a")
        .with_gapless(true)
        .build()
        .map_err(|e| format!("couldn't decode audio: {e}"))?;
    let skip = to.saturating_sub(Duration::from_secs_f64(start.max(0.0)));
    Ok(Box::new(d.skip_duration(skip)))
}

/// Open a fully-arrived song as a normal, seekable source.
fn open_complete(s: &Arc<Stream>) -> Result<BoxSource, String> {
    let len = s.len() as u64;
    if len == 0 {
        return Err(s.error().unwrap_or_else(|| "no audio received".into()));
    }
    let d = Decoder::builder()
        .with_data(s.reader())
        .with_byte_len(len)
        .with_seekable(true)
        .with_gapless(true)
        .build()
        .map_err(|e| format!("couldn't decode audio: {e}"))?;
    Ok(Box::new(d))
}

#[cfg(test)]
mod seek_tests {
    use super::*;

    #[test]
    fn starts_mid_song_while_downloading() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/frag-60s.m4a")).unwrap();
        let s = stream::test_sparse(&bytes);
        let src = open_at(&s, Duration::from_secs(42)).expect("opens");
        let rate = src.sample_rate().get() as f64 * src.channels().get() as f64;
        let n = src.count() as f64 / rate;
        // 60 s song from 42 s on: about 18 s left
        assert!((n - 18.0).abs() < 0.6, "{n}");
    }
}

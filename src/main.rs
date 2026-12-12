// No console window behind the GUI in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod track;
mod ytdlp;
mod ytmusic;

use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use track::{Track, fmt_clock};

fn main() -> eframe::Result {
    // TLS crypto backend for the HTTP client.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TuneBox")
            .with_inner_size([760.0, 560.0])
            .with_min_inner_size([480.0, 360.0]),
        ..Default::default()
    };
    eframe::run_native("TuneBox", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Results coming back from worker threads.
enum Msg {
    Search { req: u64, result: Result<Vec<Track>, String>, source: &'static str },
    Ready { req: u64, track: Track, result: Result<PathBuf, String> },
}

#[derive(PartialEq)]
enum State {
    Idle,
    Loading,
    Playing,
}

struct Audio {
    // The device sink must stay alive for sound to keep coming out.
    _sink: MixerDeviceSink,
    player: Player,
}

struct App {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,

    ytdlp: Option<PathBuf>,
    cache_dir: PathBuf,
    audio: Option<Audio>,

    query: String,
    results: Vec<Track>,
    searching: bool,
    search_req: u64,

    queue: Vec<Track>,
    queue_pos: usize,
    now: Option<Track>,
    duration: Option<Duration>,
    state: State,
    play_req: u64,
    volume: f32,
    seek_drag: Option<f32>,

    status: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = channel();
        let cache_dir = directories::ProjectDirs::from("", "", "tunebox")
            .map(|d| d.cache_dir().join("audio"))
            .unwrap_or_else(|| std::env::temp_dir().join("tunebox-audio"));

        let ytdlp = ytdlp::binary();
        let mut status = String::new();

        let audio = match DeviceSinkBuilder::open_default_sink() {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                let player = Player::connect_new(sink.mixer());
                Some(Audio { _sink: sink, player })
            }
            Err(e) => {
                status = format!("No audio output device: {e}");
                None
            }
        };
        if ytdlp.is_none() {
            status = "yt-dlp not found. Put yt-dlp next to this app or on your PATH.".into();
        }

        let app = Self {
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            ytdlp,
            cache_dir,
            audio,
            query: String::new(),
            results: vec![],
            searching: false,
            search_req: 0,
            queue: vec![],
            queue_pos: 0,
            now: None,
            duration: None,
            state: State::Idle,
            play_req: 0,
            volume: 0.8,
            seek_drag: None,
            status,
        };
        app.apply_volume();
        app
    }

    fn apply_volume(&self) {
        if let Some(a) = &self.audio {
            // Squared feels more natural than linear.
            a.player.set_volume(self.volume * self.volume);
        }
    }

    // ---------- actions ----------

    fn start_search(&mut self) {
        let q = self.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_req += 1;
        let req = self.search_req;
        self.searching = true;
        self.status = format!("Searching “{q}”…");

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let ytdlp = self.ytdlp.clone();
        std::thread::spawn(move || {
            // 1) YouTube Music directly (songs only, with artist/album/duration).
            let (result, source) = match ytmusic::search(&q) {
                Ok(t) if !t.is_empty() => (Ok(t), "YouTube Music"),
                first => {
                    // 2) Fall back to plain YouTube search through yt-dlp.
                    let why = match first {
                        Err(e) => e,
                        Ok(_) => "no results".into(),
                    };
                    match &ytdlp {
                        Some(bin) => (
                            ytdlp::search(bin, &q, 25).map_err(|e| format!("{why}; yt-dlp: {e}")),
                            "YouTube (yt-dlp)",
                        ),
                        None => (Err(why), "YouTube Music"),
                    }
                }
            };
            let _ = tx.send(Msg::Search { req, result, source });
            ctx.request_repaint();
        });
    }

    /// Play `queue[pos]`.
    fn play_at(&mut self, queue: Vec<Track>, pos: usize) {
        let Some(track) = queue.get(pos).cloned() else { return };
        let Some(bin) = self.ytdlp.clone() else {
            self.status = "yt-dlp not found — can't play.".into();
            return;
        };
        if self.audio.is_none() {
            return;
        }
        self.queue = queue;
        self.queue_pos = pos;
        self.play_req += 1;
        let req = self.play_req;

        if let Some(a) = &self.audio {
            a.player.clear();
        }
        self.state = State::Loading;
        self.now = Some(track.clone());
        self.duration = track.duration_secs.map(Duration::from_secs);
        self.status = format!("Loading {}…", track.title);

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let cache = self.cache_dir.clone();
        std::thread::spawn(move || {
            let result = ytdlp::download(&bin, &cache, &track);
            let _ = tx.send(Msg::Ready { req, track, result });
            ctx.request_repaint();
        });
    }

    fn start_playback(&mut self, track: Track, path: PathBuf) {
        let Some(a) = &self.audio else { return };
        let decoder = File::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|f| Decoder::try_from(f).map_err(|e| e.to_string()));
        match decoder {
            Ok(src) => {
                if let Some(d) = src.total_duration() {
                    self.duration = Some(d);
                }
                a.player.clear();
                a.player.append(src);
                a.player.play();
                self.state = State::Playing;
                self.status = String::new();
                self.now = Some(track);
            }
            Err(e) => {
                // Corrupt cache file? Remove it so a retry re-downloads.
                let _ = std::fs::remove_file(&path);
                self.state = State::Idle;
                self.status = format!("Couldn't decode audio: {e}");
            }
        }
    }

    fn toggle_pause(&mut self) {
        if self.state != State::Playing {
            if self.state == State::Idle && self.now.is_some() {
                self.play_at(self.queue.clone(), self.queue_pos);
            }
            return;
        }
        if let Some(a) = &self.audio {
            if a.player.is_paused() {
                a.player.play();
            } else {
                a.player.pause();
            }
        }
    }

    fn next(&mut self) {
        if self.queue_pos + 1 < self.queue.len() {
            self.play_at(self.queue.clone(), self.queue_pos + 1);
        }
    }

    fn prev(&mut self) {
        // Like most players: restart if we're more than 3s in.
        if let Some(a) = &self.audio {
            if self.state == State::Playing && a.player.get_pos() > Duration::from_secs(3) {
                let _ = a.player.try_seek(Duration::ZERO);
                return;
            }
        }
        if self.queue_pos > 0 {
            self.play_at(self.queue.clone(), self.queue_pos - 1);
        }
    }

    fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Search { req, result, source } if req == self.search_req => {
                    self.searching = false;
                    match result {
                        Ok(t) => {
                            self.status = format!("{} results from {source}", t.len());
                            self.results = t;
                        }
                        Err(e) => self.status = format!("Search failed: {e}"),
                    }
                }
                Msg::Ready { req, track, result } if req == self.play_req => match result {
                    Ok(path) => self.start_playback(track, path),
                    Err(e) => {
                        self.state = State::Idle;
                        self.status = format!("Couldn't load “{}”: {e}", track.title);
                    }
                },
                _ => {} // stale response from an older request
            }
        }

        // Song finished -> next one.
        if self.state == State::Playing {
            if let Some(a) = &self.audio {
                if a.player.empty() {
                    self.state = State::Idle;
                    self.next();
                }
            }
        }
    }

    // ---------- UI ----------

    fn search_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search songs, artists…")
                .desired_width(ui.available_width() - 90.0);
            let resp = ui.add(edit);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let clicked = ui
                .add_enabled(!self.searching, egui::Button::new("Search"))
                .clicked();
            if enter || clicked {
                self.start_search();
                resp.request_focus();
            }
            if self.searching {
                ui.spinner();
            }
        });
    }

    fn results_list(&mut self, ui: &mut egui::Ui) {
        if self.results.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.weak(if self.searching { "Searching…" } else { "Search for something to play." });
            });
            return;
        }
        let mut clicked: Option<usize> = None;
        let playing_id = self.now.as_ref().map(|t| t.id.clone());

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, t) in self.results.iter().enumerate() {
                let is_now = playing_id.as_deref() == Some(t.id.as_str());
                let row = ui.horizontal(|ui| {
                    ui.set_min_height(36.0);
                    let icon = if is_now { "🔊" } else { "▶" };
                    if ui.button(icon).on_hover_text("Play").clicked() {
                        clicked = Some(i);
                    }
                    ui.vertical(|ui| {
                        let title = egui::RichText::new(&t.title).strong();
                        let title = if is_now { title.color(ui.visuals().selection.stroke.color) } else { title };
                        ui.add(egui::Label::new(title).truncate());
                        let mut sub = t.artist.clone();
                        if let Some(al) = &t.album {
                            sub.push_str(" · ");
                            sub.push_str(al);
                        }
                        ui.add(egui::Label::new(egui::RichText::new(sub).weak()).truncate());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(d) = t.duration_secs {
                            ui.weak(fmt_clock(d));
                        }
                    });
                });
                let r = row.response.interact(egui::Sense::click());
                if r.double_clicked() {
                    clicked = Some(i);
                }
                ui.separator();
            }
        });

        if let Some(i) = clicked {
            self.play_at(self.results.clone(), i);
        }
    }

    fn player_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        // Now playing
        match &self.now {
            Some(t) => {
                ui.add(egui::Label::new(egui::RichText::new(&t.title).strong().size(15.0)).truncate());
                ui.add(egui::Label::new(egui::RichText::new(&t.artist).weak()).truncate());
            }
            None => {
                ui.weak("Nothing playing");
            }
        }

        // Seek bar
        let (pos, paused) = match &self.audio {
            Some(a) if self.state == State::Playing => (a.player.get_pos(), a.player.is_paused()),
            _ => (Duration::ZERO, true),
        };
        let total = self.duration.unwrap_or_default().as_secs_f32().max(1.0);
        ui.horizontal(|ui| {
            ui.weak(fmt_clock(self.seek_drag.map(|s| s as u64).unwrap_or(pos.as_secs())));
            let mut v = self.seek_drag.unwrap_or(pos.as_secs_f32()).min(total);
            let w = ui.available_width() - 50.0;
            ui.spacing_mut().slider_width = w.max(50.0);
            let resp = ui.add_enabled(
                self.state == State::Playing,
                egui::Slider::new(&mut v, 0.0..=total).show_value(false),
            );
            if resp.dragged() || resp.changed() {
                self.seek_drag = Some(v);
            }
            if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                if let (Some(a), Some(target)) = (&self.audio, self.seek_drag.take()) {
                    let _ = a.player.try_seek(Duration::from_secs_f32(target));
                }
            }
            ui.weak(self.duration.map(|d| fmt_clock(d.as_secs())).unwrap_or_else(|| "--:--".into()));
        });

        // Controls
        ui.horizontal(|ui| {
            let big = |s: &str| egui::Button::new(egui::RichText::new(s).size(18.0)).min_size(egui::vec2(40.0, 32.0));
            if ui.add(big("⏮")).on_hover_text("Previous").clicked() {
                self.prev();
            }
            let pp = if self.state == State::Loading {
                "…"
            } else if self.state == State::Playing && !paused {
                "⏸"
            } else {
                "▶"
            };
            if ui.add(big(pp)).on_hover_text("Play / pause (Space)").clicked() {
                self.toggle_pause();
            }
            if ui.add(big("⏭")).on_hover_text("Next").clicked() {
                self.next();
            }
            if self.state == State::Loading {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Slider::new(&mut self.volume, 0.0..=1.0).show_value(false)).changed() {
                    self.apply_volume();
                }
                ui.label("🔈");
            });
        });

        if !self.status.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&self.status).small().weak()).wrap());
        }
        ui.add_space(4.0);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();

        // Space = play/pause when not typing.
        // (skip if a text box or button has focus, they handle Space themselves)
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing && ui.input(|i| i.key_pressed(egui::Key::Space)) {
            self.toggle_pause();
        }

        egui::Panel::top("search").show(ui, |ui| {
            ui.add_space(6.0);
            self.search_bar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("player").show(ui, |ui| self.player_bar(ui));
        egui::CentralPanel::default().show(ui, |ui| self.results_list(ui));

        // Keep the seek bar moving while something plays.
        if self.state != State::Idle || self.searching {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }
}

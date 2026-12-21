//! The Android app: entry point, phone storage paths, a background pump that
//! keeps songs changing while the screen is off, and the bridge to the small
//! Java side (`android/…/MainActivity.java`, `PlaybackService.java`) that runs
//! the media notification.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};
use winit::platform::android::activity::AndroidApp;

use crate::App;

static EGUI_CTX: OnceLock<egui::Context> = OnceLock::new();

fn wake() {
    if let Some(ctx) = EGUI_CTX.get() {
        ctx.request_repaint();
    }
}

// ---------- Java → Rust ----------

/// Buttons pressed in the notification, on the lock screen or on headphones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    PlayPause,
    Next,
    Prev,
    Seek(Duration),
    Play,
    Pause,
}

static COMMANDS: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());

pub fn take_commands() -> Vec<Cmd> {
    std::mem::take(&mut *COMMANDS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeCommand(_env: JNIEnv, _class: JClass, cmd: jint, arg: jlong) {
    let c = match cmd {
        0 => Cmd::PlayPause,
        1 => Cmd::Next,
        2 => Cmd::Prev,
        3 => Cmd::Seek(Duration::from_millis(arg.max(0) as u64)),
        4 => Cmd::Play,
        5 => Cmd::Pause,
        _ => return,
    };
    COMMANDS.lock().unwrap_or_else(|e| e.into_inner()).push(c);
    wake();
}

/// Status bar, navigation bar and keyboard sizes in pixels.
static INSET_TOP: AtomicI32 = AtomicI32::new(0);
static INSET_BOTTOM: AtomicI32 = AtomicI32::new(0);
static INSET_KEYBOARD: AtomicI32 = AtomicI32::new(0);

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeInsets(_env: JNIEnv, _class: JClass, top: jint, bottom: jint, keyboard: jint) {
    INSET_TOP.store(top, Ordering::Relaxed);
    INSET_BOTTOM.store(bottom, Ordering::Relaxed);
    INSET_KEYBOARD.store(keyboard, Ordering::Relaxed);
    wake();
}

/// (top, bottom, keyboard) insets in pixels.
pub fn insets_px() -> (f32, f32, f32) {
    (
        INSET_TOP.load(Ordering::Relaxed) as f32,
        INSET_BOTTOM.load(Ordering::Relaxed) as f32,
        INSET_KEYBOARD.load(Ordering::Relaxed) as f32,
    )
}

/// A file the user picked for importing: (name, contents).
static PICKED: Mutex<Option<(String, String)>> = Mutex::new(None);

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativePickedFile(mut env: JNIEnv, _class: JClass, name: JString, text: JString) {
    let name: String = env.get_string(&name).map(|s| s.into()).unwrap_or_default();
    let text: String = env.get_string(&text).map(|s| s.into()).unwrap_or_default();
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some((name, text));
    wake();
}

pub fn take_picked_file() -> Option<(String, String)> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

// ---------- Rust → Java (Java asks for these a few times a second) ----------

static REQUESTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STATE: Mutex<String> = Mutex::new(String::new());

fn request(s: String) {
    REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).push(s);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeTakeRequests<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>) -> jstring {
    let lines = std::mem::take(&mut *REQUESTS.lock().unwrap_or_else(|e| e.into_inner())).join("\n");
    env.new_string(lines).map(|s| jni::objects::JObject::from(s).into_raw()).unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeState<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>) -> jstring {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    env.new_string(s).map(|s| jni::objects::JObject::from(s).into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Open a web page in the phone's browser.
pub fn open_url(url: &str) {
    request(format!("url\t{url}"));
}

/// Open the phone's file picker (for a Spotify export).
pub fn pick_file() {
    request("pick".into());
}

/// Back with nowhere to go back to: put the app in the background (music
/// keeps playing), like other music apps.
pub fn move_to_back() {
    request("back".into());
}

/// Hand a downloaded update (a file in the app's cache folder) to Android's installer.
pub fn install_apk(file_name: &str) {
    request(format!("install\t{file_name}"));
}

static HAPTICS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static HAPTIC_READY: std::sync::Condvar = std::sync::Condvar::new();

/// A short vibration: "tap", "tick" or "strong". Java has a thread waiting
/// for these, so it buzzes right away.
pub fn haptic(kind: &str) {
    let k = match kind {
        "strong" => "strong",
        "tick" => "tick",
        _ => "tap",
    };
    let mut q = HAPTICS.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() < 4 {
        q.push(k);
    }
    HAPTIC_READY.notify_one();
}

/// Called by Java's haptics thread: waits (up to a second) for the next
/// vibration to play; "" means none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeWaitHaptic<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>) -> jstring {
    let mut q = HAPTICS.lock().unwrap_or_else(|e| e.into_inner());
    if q.is_empty() {
        q = HAPTIC_READY.wait_timeout(q, Duration::from_secs(1)).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0);
    }
    let k = if q.is_empty() { "" } else { q.remove(0) };
    drop(q);
    env.new_string(k).map(|s| jni::objects::JObject::from(s).into_raw()).unwrap_or(std::ptr::null_mut())
}

/// What the notification should show (read by Java once a second).
pub fn set_now_playing(id: &str, title: &str, artist: &str, playing: bool, pos: Duration, dur: Option<Duration>, cover_url: &str) {
    let s = if id.is_empty() {
        String::new()
    } else {
        let clean = |s: &str| s.replace('\u{1f}', " ");
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            clean(id),
            clean(title),
            clean(artist),
            if playing { 1 } else { 0 },
            pos.as_millis(),
            dur.map(|d| d.as_millis()).unwrap_or(0),
            clean(cover_url)
        )
    };
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

/// The app as eframe sees it on Android: the real `App` behind a lock, so a
/// background thread can keep it going while Android isn't drawing frames.
type Shared = Arc<Mutex<Option<SendApp>>>;

/// The app, for saving from Java just before Android ends the process.
static APP: OnceLock<Shared> = OnceLock::new();

/// Save settings, library and where the song was (called from Java when
/// the app goes to the background or is closed).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeSave(_env: JNIEnv, _class: JClass) {
    let Some(app) = APP.get() else { return };
    // never wait long: the UI thread may be holding it
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(400) {
        if let Ok(mut g) = app.try_lock() {
            if let Some(a) = g.as_mut() {
                a.0.save_all();
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Shows the splash first, then builds the app (which takes a moment),
/// so the screen never goes black between the system splash and the app.
struct Shell {
    app: Shared,
    last_frame: Arc<Mutex<Instant>>,
    splash: Option<egui::TextureHandle>,
    frames: u32,
}

/// `App` only ever runs under the lock, one thread at a time.
struct SendApp(App);
unsafe impl Send for SendApp {}

impl Shell {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let _ = EGUI_CTX.set(cc.egui_ctx.clone());
        let splash = image::load_from_memory(include_bytes!("../assets/icon/mark-512.png")).ok().map(|i| {
            let i = i.to_rgba8();
            let size = [i.width() as usize, i.height() as usize];
            cc.egui_ctx.load_texture("splash", egui::ColorImage::from_rgba_unmultiplied(size, i.as_raw()), egui::TextureOptions::LINEAR)
        });
        let app: Shared = Arc::new(Mutex::new(None));
        let _ = APP.set(app.clone());
        Self { app, last_frame: Arc::new(Mutex::new(Instant::now())), splash, frames: 0 }
    }

    fn start_pump(&self) {
        let (a, lf) = (self.app.clone(), self.last_frame.clone());
        static SAVED: AtomicBool = AtomicBool::new(false);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            let idle = lf.lock().map(|t| t.elapsed() > Duration::from_millis(900)).unwrap_or(false);
            if !idle {
                SAVED.store(false, Ordering::Relaxed);
                continue;
            }
            // In the background: no frames, so run the app's logic here.
            if let Ok(mut g) = a.try_lock() {
                if let Some(app) = g.as_mut() {
                    app.0.background_tick();
                    if !SAVED.swap(true, Ordering::Relaxed) {
                        app.0.save_all();
                    }
                }
            }
        });
    }

    /// The same picture as Android's splash screen: the logo in the middle.
    fn draw_splash(&self, ui: &mut egui::Ui) {
        let r = ui.max_rect();
        ui.painter().rect_filled(r, egui::CornerRadius::ZERO, crate::theme::BG);
        if let Some(t) = &self.splash {
            let logo = egui::Rect::from_center_size(r.center(), egui::vec2(160.0, 160.0));
            ui.painter().image(t.id(), logo, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
    }
}

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let mut g = self.app.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = g.as_mut() {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| eframe::App::logic(&mut a.0, ctx, frame)));
            if let Err(e) = r {
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                crate::diag::log(&format!("error (recovered): {msg}"));
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        *self.last_frame.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.frames += 1;
        if self.frames == 2 {
            // our splash frame is on screen: Java can take its cover away
            request("ready".into());
        }
        let ready = self.app.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        if !ready {
            self.draw_splash(ui);
            // build the app once the splash is on screen
            if self.frames >= 2 {
                let app = App::with_ctx(ui.ctx());
                *self.app.lock().unwrap_or_else(|e| e.into_inner()) = Some(SendApp(app));
                self.start_pump();
            }
            ui.ctx().request_repaint();
            return;
        }
        let mut g = self.app.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = g.as_mut() {
            // A bug in one frame must never stop the app: on Android that
            // freezes it ("isn't responding"). Log it and carry on.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| eframe::App::ui(&mut a.0, ui, frame)));
            if let Err(e) = r {
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                crate::diag::log(&format!("UI error (recovered): {msg}"));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(a) = self.app.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            a.0.shutdown();
        }
    }
}

/// Where Android starts the app.
#[unsafe(no_mangle)]
pub fn android_main(app: AndroidApp) {
    // The app can run only once per process; Java restarts the process
    // before this could happen, but never hang on a blank screen.
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        std::process::exit(0);
    }
    // Settings, liked songs and history go in the app's private storage;
    // downloads in its own Music folder (no storage permission needed).
    if let Some(p) = app.internal_data_path() {
        unsafe {
            std::env::set_var("HOME", &p);
            std::env::set_var("XDG_DATA_HOME", p.join("data"));
            std::env::set_var("XDG_CONFIG_HOME", p.join("config"));
            std::env::set_var("XDG_CACHE_HOME", p.join("cache"));
            std::env::set_var("TMPDIR", p.join("cache"));
        }
        let _ = std::fs::create_dir_all(p.join("cache"));
    }
    if let Some(p) = app.external_data_path() {
        unsafe { std::env::set_var("TUNEBOX_DOWNLOADS", p.join("Music").join("tunebox")) };
    }
    crate::init_process();

    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let _ = eframe::run_native("tunebox", options, Box::new(|cc| Ok(Box::new(Shell::new(cc)))));
}

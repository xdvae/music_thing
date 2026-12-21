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

/// A short vibration: "tap", "tick" or "strong".
pub fn haptic(kind: &str) {
    request(format!("haptic\t{kind}"));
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
struct Shell {
    app: Arc<Mutex<SendApp>>,
    last_frame: Arc<Mutex<Instant>>,
}

/// `App` only ever runs under the lock, one thread at a time.
struct SendApp(App);
unsafe impl Send for SendApp {}

impl Shell {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let _ = EGUI_CTX.set(cc.egui_ctx.clone());
        let app = Arc::new(Mutex::new(SendApp(App::new(cc))));
        let last_frame = Arc::new(Mutex::new(Instant::now()));
        let (a, lf) = (app.clone(), last_frame.clone());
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
                g.0.background_tick();
                if !SAVED.swap(true, Ordering::Relaxed) {
                    g.0.save_all();
                }
            }
        });
        Self { app, last_frame }
    }
}

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let mut g = self.app.lock().unwrap_or_else(|e| e.into_inner());
        eframe::App::logic(&mut g.0, ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        *self.last_frame.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        let mut g = self.app.lock().unwrap_or_else(|e| e.into_inner());
        eframe::App::ui(&mut g.0, ui, frame);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.app.lock().unwrap_or_else(|e| e.into_inner()).0.shutdown();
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

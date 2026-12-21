//! The Android app: entry point, phone storage paths, a background pump that
//! keeps songs changing while the screen is off, and the bridge to the small
//! Java side (`android/…/MainActivity.java`, `PlaybackService.java`) that runs
//! the media notification.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use jni::objects::{JClass, JObject, JValue};
use jni::sys::jint;
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

use crate::App;

static EGUI_CTX: OnceLock<egui::Context> = OnceLock::new();

/// Buttons pressed in the notification (or on headphones).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    PlayPause,
    Next,
    Prev,
}

static COMMANDS: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());

pub fn take_commands() -> Vec<Cmd> {
    std::mem::take(&mut *COMMANDS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Called by Java (`MainActivity.nativeCommand`) when a notification button
/// is pressed.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeCommand(_env: JNIEnv, _class: JClass, cmd: jint) {
    let c = match cmd {
        0 => Cmd::PlayPause,
        1 => Cmd::Next,
        2 => Cmd::Prev,
        _ => return,
    };
    COMMANDS.lock().unwrap_or_else(|e| e.into_inner()).push(c);
    // wake the app up if it's on screen (the background pump handles the rest)
    if let Some(ctx) = EGUI_CTX.get() {
        ctx.request_repaint();
    }
}

/// Run `f` with a JNI env and the activity object.
fn with_activity(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<()>) {
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { JavaVM::from_raw(ctx.vm().cast()) }) else { return };
    let Ok(mut guard) = vm.attach_current_thread() else { return };
    let env: &mut JNIEnv = &mut guard;
    let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
    if f(env, &activity).is_err() {
        // a Java exception must be cleared before the env is used again
        let _ = env.exception_clear();
    }
}

/// Open a web page in the phone's browser.
pub fn open_url(url: &str) {
    with_activity(|env, act| {
        let s = env.new_string(url)?;
        env.call_method(act, "openUrl", "(Ljava/lang/String;)V", &[JValue::Object(&*s)])?;
        Ok(())
    });
}

/// Show what's playing in the notification (only calls Java on a change).
pub fn set_now_playing(title: &str, artist: &str, playing: bool) {
    static LAST: Mutex<Option<(String, String, bool)>> = Mutex::new(None);
    let key = (title.to_string(), artist.to_string(), playing);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&key) {
            return;
        }
        *last = Some(key);
    }
    with_activity(|env, act| {
        let t = env.new_string(title)?;
        let a = env.new_string(artist)?;
        env.call_method(
            act,
            "setNowPlaying",
            "(Ljava/lang/String;Ljava/lang/String;Z)V",
            &[JValue::Object(&*t), JValue::Object(&*a), JValue::Bool(playing as u8)],
        )?;
        Ok(())
    });
}

/// Back with nowhere to go back to: put the app in the background (music
/// keeps playing), like other music apps.
pub fn move_to_back() {
    with_activity(|env, act| {
        env.call_method(act, "moveTaskToBack", "(Z)Z", &[JValue::Bool(1)])?;
        Ok(())
    });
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
        let (a, lf, ctx) = (app.clone(), last_frame.clone(), cc.egui_ctx.clone());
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
            ctx.request_repaint();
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

    fn on_exit(&mut self) {
        let mut g = self.app.lock().unwrap_or_else(|e| e.into_inner());
        eframe::App::on_exit(&mut g.0);
    }
}

/// Where Android starts the app.
#[unsafe(no_mangle)]
pub fn android_main(app: AndroidApp) {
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

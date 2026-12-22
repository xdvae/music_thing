//! Android: where the app starts, its storage paths, and the functions the
//! Java side (`android/…/MainActivity.java`, `PlaybackService.java`) calls.

use std::sync::atomic::{AtomicBool, Ordering};

use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};
use winit::platform::android::activity::AndroidApp;

use crate::platform::{self, Shell};

fn jstr(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s).map(|s| jni::objects::JObject::from(s).into_raw()).unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeCommand(_env: JNIEnv, _class: JClass, cmd: jint, arg: jlong) {
    platform::push_command(cmd, arg);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeInsets(_env: JNIEnv, _class: JClass, top: jint, bottom: jint, keyboard: jint) {
    platform::set_insets(top, bottom, keyboard);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativePickedFile(mut env: JNIEnv, _class: JClass, name: JString, text: JString) {
    let name: String = env.get_string(&name).map(|s| s.into()).unwrap_or_default();
    let text: String = env.get_string(&text).map(|s| s.into()).unwrap_or_default();
    platform::set_picked_file(name, text);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeTakeRequests<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>) -> jstring {
    let s = platform::take_requests();
    jstr(&mut env, &s)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeState<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>) -> jstring {
    let s = platform::now_playing_state();
    jstr(&mut env, &s)
}

/// Called by Java's haptics thread: waits (up to a second) for the next
/// vibration to play; "" means none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeWaitHaptic<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>) -> jstring {
    let k = platform::wait_haptic();
    jstr(&mut env, k)
}

/// Save settings, library and where the song was (called from Java when
/// the app goes to the background or is closed).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_xdvae_tunebox_MainActivity_nativeSave(_env: JNIEnv, _class: JClass) {
    platform::save_now();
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

//! iPhone: where the app starts, its storage paths, and the functions the
//! Swift side (`ios/tunebox/*.swift`) calls. The Swift side runs the lock
//! screen and Control Center controls, background audio, haptics, the
//! file picker and links, and asks for what it needs a few times a second.

use std::ffi::{CStr, CString, c_char};

use crate::platform::{self, Shell};

/// Copy a C string from Swift (empty if null).
unsafe fn from_c(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// A string for Swift; Swift gives it back to `tunebox_free`.
fn to_c(s: String) -> *mut c_char {
    CString::new(s.replace('\0', " ")).map(|c| c.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn tunebox_free(p: *mut c_char) {
    if !p.is_null() {
        drop(unsafe { CString::from_raw(p) });
    }
}

/// 0 play/pause, 1 next, 2 previous, 3 seek to `arg` ms, 4 play, 5 pause.
#[unsafe(no_mangle)]
pub extern "C" fn tunebox_command(cmd: i32, arg: i64) {
    platform::push_command(cmd, arg);
}

/// Safe-area and keyboard sizes in pixels.
#[unsafe(no_mangle)]
pub extern "C" fn tunebox_insets(top: i32, bottom: i32, keyboard: i32) {
    platform::set_insets(top, bottom, keyboard);
}

#[unsafe(no_mangle)]
pub extern "C" fn tunebox_picked_file(name: *const c_char, text: *const c_char) {
    let (name, text) = unsafe { (from_c(name), from_c(text)) };
    platform::set_picked_file(name, text);
}

#[unsafe(no_mangle)]
pub extern "C" fn tunebox_take_requests() -> *mut c_char {
    to_c(platform::take_requests())
}

#[unsafe(no_mangle)]
pub extern "C" fn tunebox_now_playing() -> *mut c_char {
    to_c(platform::now_playing_state())
}

/// Text typed on the iPhone keyboard.
#[unsafe(no_mangle)]
pub extern "C" fn tunebox_text(text: *const c_char) {
    platform::push_text(unsafe { from_c(text) });
}

/// A key on the iPhone keyboard: 0 backspace, 1 return.
#[unsafe(no_mangle)]
pub extern "C" fn tunebox_key(k: i32) {
    platform::push_key(k);
}

#[unsafe(no_mangle)]
pub extern "C" fn tunebox_save() {
    platform::save_now();
}

/// Start the app. Never returns (iOS runs the app from here on).
#[unsafe(no_mangle)]
pub extern "C" fn tunebox_main() {
    // Settings, liked songs and history in the app's Library folder;
    // downloads in Documents (visible in the Files app).
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        let support = home.join("Library").join("Application Support");
        let caches = home.join("Library").join("Caches");
        let _ = std::fs::create_dir_all(&support);
        let _ = std::fs::create_dir_all(&caches);
        unsafe {
            std::env::set_var("XDG_DATA_HOME", &support);
            std::env::set_var("XDG_CONFIG_HOME", &support);
            std::env::set_var("XDG_CACHE_HOME", &caches);
            std::env::set_var("TUNEBOX_DOWNLOADS", home.join("Documents").join("Music"));
        }
    }
    crate::init_process();
    let options = eframe::NativeOptions::default();
    let _ = eframe::run_native("tunebox", options, Box::new(|cc| Ok(Box::new(Shell::new(cc)))));
}

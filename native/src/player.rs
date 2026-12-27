use std::{ffi::CString, os::raw::c_void};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

extern "C" {
    fn mediathek_appearance(handle: *mut c_void, mode: i32);
    fn mediathek_player_open_mode(
        handle: *mut c_void,
        link: *const std::ffi::c_char,
        resume: f64,
        subtitles: *const std::ffi::c_char,
        restore_floating: bool,
    ) -> bool;
    fn mediathek_player_close();
    fn mediathek_player_position() -> f64;
    fn mediathek_player_layout(x: f64, y: f64, width: f64, height: f64, scale: f64);
}

fn view(window: &impl HasWindowHandle) -> Option<*mut c_void> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr()),
        _ => None,
    }
}

pub fn appearance(window: &impl HasWindowHandle, mode: i32) {
    if let Some(handle) = view(window) {
        unsafe { mediathek_appearance(handle, mode) }
    }
}

pub fn open(window: &impl HasWindowHandle, url: &str, resume: f64, subtitles: &str) -> bool {
    open_mode(window, url, resume, subtitles, true)
}

pub fn open_inline(window: &impl HasWindowHandle, url: &str, resume: f64, subtitles: &str) -> bool {
    open_mode(window, url, resume, subtitles, false)
}

fn open_mode(
    window: &impl HasWindowHandle,
    url: &str,
    resume: f64,
    subtitles: &str,
    restore_floating: bool,
) -> bool {
    let (Some(handle), Ok(url)) = (view(window), CString::new(url)) else {
        return false;
    };
    let subtitles = CString::new(subtitles).unwrap_or_default();
    unsafe {
        mediathek_player_open_mode(
            handle,
            url.as_ptr(),
            resume,
            subtitles.as_ptr(),
            restore_floating,
        )
    }
}

pub fn close() {
    unsafe { mediathek_player_close() }
}

pub fn position() -> Option<f64> {
    let seconds = unsafe { mediathek_player_position() };
    (seconds.is_finite() && seconds >= 0.).then_some(seconds)
}

pub fn layout(rect: egui::Rect, scale: f32) {
    unsafe {
        mediathek_player_layout(
            rect.min.x.into(),
            rect.min.y.into(),
            rect.width().max(0.).into(),
            rect.height().max(0.).into(),
            scale.into(),
        )
    }
}

extern "C" {
    fn mediathek_player_restart();
    fn mediathek_player_failed() -> bool;
    fn mediathek_player_ended() -> bool;
    fn mediathek_player_update();
    fn mediathek_player_switch(
        link: *const std::ffi::c_char,
        resume: f64,
        subtitles: *const std::ffi::c_char,
    ) -> bool;
    fn mediathek_player_is_floating() -> bool;
    fn mediathek_player_toggle_floating();
    fn mediathek_player_set_paused(paused: bool);
    fn mediathek_player_is_zoom_fill() -> bool;
    fn mediathek_player_toggle_zoom();
    fn mediathek_player_has_captions() -> bool;
    fn mediathek_player_captions_enabled() -> bool;
    fn mediathek_player_toggle_captions();
}

pub fn restart() {
    unsafe { mediathek_player_restart() }
}

pub fn failed() -> bool {
    unsafe { mediathek_player_failed() }
}

pub fn update() {
    unsafe { mediathek_player_update() }
}

pub fn ended() -> bool {
    unsafe { mediathek_player_ended() }
}

pub fn switch(url: &str, resume: f64, subtitles: &str) -> bool {
    let Ok(url) = CString::new(url) else {
        return false;
    };
    let subtitles = CString::new(subtitles).unwrap_or_default();
    unsafe { mediathek_player_switch(url.as_ptr(), resume, subtitles.as_ptr()) }
}

#[allow(dead_code)]
pub fn is_floating() -> bool {
    unsafe { mediathek_player_is_floating() }
}

#[allow(dead_code)]
pub fn toggle_floating() {
    unsafe { mediathek_player_toggle_floating() }
}

pub fn set_paused(paused: bool) {
    unsafe { mediathek_player_set_paused(paused) }
}

#[allow(dead_code)]
pub fn is_zoom_fill() -> bool {
    unsafe { mediathek_player_is_zoom_fill() }
}

#[allow(dead_code)]
pub fn toggle_zoom() {
    unsafe { mediathek_player_toggle_zoom() }
}

#[allow(dead_code)]
pub fn has_captions() -> bool {
    unsafe { mediathek_player_has_captions() }
}

#[allow(dead_code)]
pub fn captions_enabled() -> bool {
    unsafe { mediathek_player_captions_enabled() }
}

#[allow(dead_code)]
pub fn toggle_captions() {
    unsafe { mediathek_player_toggle_captions() }
}

use std::{ffi::CString, os::raw::c_void};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

extern "C" {
    fn mediathek_appearance(handle: *mut c_void, mode: i32);
    fn mediathek_player_open(
        handle: *mut c_void,
        link: *const std::ffi::c_char,
        resume: f64,
        subtitles: *const std::ffi::c_char,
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
    let (Some(handle), Ok(url)) = (view(window), CString::new(url)) else {
        return false;
    };
    let subtitles = CString::new(subtitles).unwrap_or_default();
    unsafe { mediathek_player_open(handle, url.as_ptr(), resume, subtitles.as_ptr()) }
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
}

pub fn restart() {
    unsafe { mediathek_player_restart() }
}

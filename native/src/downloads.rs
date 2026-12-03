//! Typed download queue with live progress, cancellation, retry, and exFAT/NAS-safe file finalization.

use crate::net;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DownloadState {
    Queued,
    Downloading { downloaded: u64, total: Option<u64> },
    Completed,
    Cancelled,
    Failed(String),
}

impl DownloadState {
    pub fn label(&self) -> String {
        match self {
            Self::Queued => "In Warteschlange".into(),
            Self::Downloading { downloaded, total } => match total {
                Some(total) if *total > 0 => {
                    let pct = ((*downloaded as f64 / *total as f64) * 100.).clamp(0., 100.);
                    format!(
                        "Wird geladen … {:.0} % ({} / {})",
                        pct,
                        format_bytes(*downloaded),
                        format_bytes(*total)
                    )
                }
                _ if *downloaded > 0 => format!("Wird geladen … {}", format_bytes(*downloaded)),
                _ => "Wird geladen …".into(),
            },
            Self::Completed => "Gespeichert".into(),
            Self::Cancelled => "Abgebrochen".into(),
            Self::Failed(reason) => reason.clone(),
        }
    }

    pub fn fraction(&self) -> Option<f32> {
        match self {
            Self::Downloading {
                downloaded,
                total: Some(total),
            } if *total > 0 => Some((*downloaded as f64 / *total as f64).clamp(0., 1.) as f32),
            _ => None,
        }
    }
}

pub struct DownloadItem {
    pub id: u64,
    pub title: String,
    pub file: PathBuf,
    pub state: DownloadState,
    pub url: String,
    pub film_url: String,
    pub cancel: Arc<AtomicBool>,
}

pub fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1_000_000.;
    const GB: f64 = 1_000_000_000.;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB).replace('.', ",")
    } else if b >= MB {
        format!("{:.1} MB", b / MB).replace('.', ",")
    } else if bytes >= 1000 {
        format!("{} KB", bytes / 1000)
    } else {
        format!("{bytes} B")
    }
}

/// Finds a non-colliding file path for a download in `folder`.
pub fn unique_destination(
    folder: &Path,
    base_title: &str,
    extension: &str,
    reserved: &[PathBuf],
) -> PathBuf {
    let clean: String = base_title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect::<String>()
        .trim()
        .to_owned();
    let stem = if clean.is_empty() { "Sendung" } else { &clean };
    let mut n = 1usize;
    let mut file = folder.join(format!("{stem}.{extension}"));
    while file.exists() || reserved.iter().any(|r| r == &file) {
        n += 1;
        file = folder.join(format!("{stem} ({n}).{extension}"));
    }
    file
}

/// Executes a single download (direct HTTP via `ureq` with progress, or HLS via `ffmpeg`).
pub fn run_download(
    id: u64,
    url: &str,
    dest: &Path,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let extension = dest.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
    let temp = dest.with_extension(format!("{extension}.{}.{id}.part", std::process::id()));
    let hls = url.split('?').next().unwrap_or("").ends_with(".m3u8");

    let download_result = if hls {
        net::validate_public_url(url, false)?;
        download_hls(url, &temp, &cancel)
    } else {
        let mut last_report = Instant::now() - Duration::from_secs(1);
        net::download_to_file(
            url,
            &temp,
            false,
            Duration::from_secs(7200),
            None,
            Some(&cancel),
            |downloaded, total| {
                if last_report.elapsed() >= Duration::from_millis(120)
                    || total.is_some_and(|t| downloaded >= t)
                {
                    last_report = Instant::now();
                    on_progress(downloaded, total);
                }
            },
        )
    };

    match download_result {
        Ok(()) => {
            if cancel.load(Ordering::Relaxed) {
                let _ = fs::remove_file(&temp);
                return Err("Abgebrochen".into());
            }
            // Avoid overwriting a file that appeared while downloading.
            let final_dest = if dest.exists() {
                let parent = dest.parent().unwrap_or_else(|| Path::new("."));
                let stem = dest
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Sendung");
                unique_destination(parent, stem, extension, &[])
            } else {
                dest.to_path_buf()
            };
            match net::finalize_file(&temp, &final_dest) {
                Ok(()) => Ok(final_dest),
                Err(e) => {
                    // Keep the temp file on unexpected move error? Better report clearly; only remove if empty.
                    if fs::metadata(&temp).is_ok_and(|m| m.len() == 0) {
                        let _ = fs::remove_file(&temp);
                    }
                    Err(format!("Datei konnte nicht verschoben werden: {e}"))
                }
            }
        }
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

fn find_ffmpeg() -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| {
            dir.join(if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            })
        })
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

fn download_hls(url: &str, temp: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let mut child = Command::new(find_ffmpeg())
        .args([
            "-nostdin",
            "-y",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "http,https,tcp,tls,crypto",
            "-i",
            url,
            "-c",
            "copy",
            "-f",
            "mp4",
        ])
        .arg(temp)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Für HLS-Streams (.m3u8) wird FFmpeg benötigt.".to_owned())?;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Abgebrochen".into());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => {
                return Err(
                    "Stream konnte nicht gespeichert werden · FFmpeg oder Quelle prüfen".into(),
                )
            }
            Ok(None) => thread::sleep(Duration::from_millis(120)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

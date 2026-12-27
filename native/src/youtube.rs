//! Kuratierte YouTube-Quelle: ausgewählte Kanäle mit ganzen Filmen, Serien und Dokus
//! (Deutsch und Englisch). Die Daten holt das frei installierbare Werkzeug `yt-dlp`;
//! die App speichert keine Anmeldedaten. Ein eingeloggtes Profil wird nur genutzt,
//! wenn die Person es in den Einstellungen ausdrücklich einschaltet.

use crate::{
    catalog::{CatalogData, Film},
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{action, card, chip, CardAction},
    },
    App, Event,
};
use egui::{Context, Frame, Margin, ScrollArea, Stroke, Ui};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub const CHANNEL: &str = "YouTube";
const REFRESH_AFTER_SECS: i64 = 12 * 3600;
const RESOLVE_TTL: Duration = Duration::from_secs(3 * 3600);

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct YoutubeSource {
    pub name: String,
    pub url: String,
    /// "de" oder "en"
    pub lang: String,
    /// "Film", "Serie" oder "Doku"
    pub kind: String,
    pub min_minutes: u32,
    pub enabled: bool,
}

impl Default for YoutubeSource {
    fn default() -> Self {
        Self {
            name: String::new(),
            url: String::new(),
            lang: "de".into(),
            kind: "Film".into(),
            min_minutes: 40,
            enabled: true,
        }
    }
}

fn src(name: &str, handle: &str, lang: &str, kind: &str, min: u32) -> YoutubeSource {
    YoutubeSource {
        name: name.into(),
        url: format!("https://www.youtube.com/{handle}"),
        lang: lang.into(),
        kind: kind.into(),
        min_minutes: min,
        enabled: true,
    }
}

/// Offizielle Kanäle, die ganze Filme, Folgen oder Dokus frei zeigen (Stand Dezember 2026 geprüft).
pub fn starter_sources() -> Vec<YoutubeSource> {
    vec![
        // Netzkino veröffentlicht ganze Filme in Playlists, nicht im Videos-Reiter.
        src("Netzkino", "playlist?list=PLfEblejE-l3mQUfkPfjivRDLPXYkAkpRT", "de", "Film", 60),
        src("Netzkino Top 100", "playlist?list=PLfEblejE-l3m9R_rlxPry73wSN8X8NyOg", "de", "Film", 60),
        src("Terra X History", "@TerraXHistory", "de", "Doku", 20),
        src("ARTE", "@artede", "de", "Doku", 40),
        src("Knallerfrauen", "@KnallerfrauenDE", "de", "Serie", 15),
        src("FilmRise Movies", "@FilmRiseMovies", "en", "Film", 60),
        src("Popcornflix", "@Popcornflix", "en", "Film", 60),
        src("Moviedome UK", "@moviedomeuk", "en", "Film", 60),
        src("Timeline", "@TimelineChannel", "en", "Doku", 40),
        src("Real Stories", "@RealStories", "en", "Doku", 40),
        src("Free Documentary", "@FreeDocumentary", "en", "Doku", 40),
    ]
}

/// Settings for every source the person can switch on or off.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SourceToggles {
    pub mediathek: bool,
    pub archive: bool,
    pub youtube: bool,
}

impl Default for SourceToggles {
    fn default() -> Self {
        Self {
            mediathek: true,
            archive: true,
            youtube: true,
        }
    }
}

pub fn is_youtube(url: &str) -> bool {
    video_id(url).is_some()
}

pub fn video_id(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://www.youtube.com/watch?v=")
        .or_else(|| url.strip_prefix("https://youtube.com/watch?v="))
        .or_else(|| url.strip_prefix("https://m.youtube.com/watch?v="))
        .or_else(|| url.strip_prefix("https://youtu.be/"))?;
    let id = rest.split(['&', '#', '?']).next().unwrap_or("");
    (id.len() >= 6 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .then_some(id)
}

pub fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

pub fn thumb_url(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")
}

pub fn find_tool() -> Option<PathBuf> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" }))
        .find(|path| path.is_file())
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn lang_label(lang: &str) -> &'static str {
    match lang {
        "de" => "Deutsch",
        "en" => "Englisch",
        _ => "Sprache offen",
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "Film" => "Ganzer Film",
        "Serie" => "Ganze Folge",
        "Doku" => "Doku",
        _ => "Video",
    }
}

/// Simple guess for search results without language data (estimated).
pub fn guess_lang(title: &str) -> &'static str {
    let lower = format!(" {} ", title.to_lowercase());
    let german = ["ä", "ö", "ü", "ß", " der ", " die ", " das ", " und ", " mit ", "deutsch", "ganzer film", "folge", "doku "];
    if german.iter().any(|w| lower.contains(w)) {
        "de"
    } else {
        "en"
    }
}

/// Removes promotional suffixes such as "| Full Movie" or "(… ganzer Film Deutsch …)".
pub fn clean_title(raw: &str) -> (String, String) {
    let promo = [
        "full movie", "ganzer film", "voller länge", "free movie", "kostenlos", "komplett",
        "full documentary", "ganze folge", "in full", "deutsch", "english", "hd",
    ];
    let mut note = Vec::new();
    let mut title = raw.trim().to_owned();
    // Parenthetical marketing blocks.
    if let (Some(open), true) = (title.find(" ("), title.ends_with(')')) {
        let inner = title[open + 2..title.len() - 1].to_owned();
        let lower = inner.to_lowercase();
        if promo.iter().any(|w| lower.contains(w)) {
            note.push(inner);
            title.truncate(open);
        }
    }
    let parts: Vec<String> = title.split(" | ").map(|s| s.trim().to_owned()).collect();
    if parts.len() > 1 {
        let mut kept = vec![parts[0].clone()];
        for part in &parts[1..] {
            let lower = part.to_lowercase();
            if promo.iter().any(|w| lower.contains(w)) || lower == "terra x" || lower.starts_with("arte") {
                if !lower.contains("full movie") && !lower.contains("ganze") {
                    note.push(part.clone());
                }
            } else if kept.len() < 2 && part.len() < 40 {
                kept.push(part.clone());
            } else {
                note.push(part.clone());
            }
        }
        title = kept.join(" · ");
    }
    title = title.replace("|GANZE FOLGE|", "").replace("| GANZE FOLGE |", "");
    let title = title.trim().trim_end_matches(['|', '-', '–']).trim().to_owned();
    let title = if title.chars().count() < 2 { raw.trim().to_owned() } else { title };
    (title, note.join(" · "))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct YtItem {
    pub film: Film,
    pub lang: String,
    pub kind: String,
    #[serde(default)]
    pub channel_url: String,
    #[serde(default)]
    pub views: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct CacheFile {
    fetched_unix: i64,
    items: Vec<YtItem>,
}

pub fn make_item(
    entry: &Value,
    source_name: &str,
    lang: &str,
    kind: &str,
    min_secs: u32,
    order: usize,
    now: i64,
) -> Option<YtItem> {
    let id = entry.get("id")?.as_str()?;
    if !matches!(entry.get("availability").and_then(Value::as_str), None | Some("public") | Some("unlisted")) {
        return None;
    }
    if matches!(entry.get("live_status").and_then(Value::as_str), Some("is_live" | "is_upcoming")) {
        return None;
    }
    let seconds = entry.get("duration").and_then(Value::as_f64).unwrap_or(0.) as u32;
    if seconds < min_secs.max(60) {
        return None;
    }
    let raw_title = entry.get("title").and_then(Value::as_str).unwrap_or("").trim();
    let lower = raw_title.to_lowercase();
    if raw_title.is_empty()
        || ["#shorts", "trailer", "teaser", "[private", "[deleted"]
            .iter()
            .any(|w| lower.contains(w))
    {
        return None;
    }
    let (title, note) = clean_title(raw_title);
    let topic = entry
        .get("channel")
        .or_else(|| entry.get("uploader"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(source_name)
        .to_owned();
    let topic = if source_name.is_empty() { topic } else { source_name.to_owned() };
    let views = entry.get("view_count").and_then(Value::as_u64).unwrap_or(0);
    let timestamp = entry
        .get("timestamp")
        .and_then(Value::as_i64)
        .unwrap_or(now - order as i64 * 3600);
    let date = entry
        .get("upload_date")
        .and_then(Value::as_str)
        .filter(|d| d.len() == 8)
        .map(|d| format!("{}.{}.{}", &d[6..8], &d[4..6], &d[0..4]))
        .unwrap_or_default();
    let mut description = format!("{} · {} · YouTube-Kanal {}", kind_label(kind), lang_label(lang), topic);
    if !note.is_empty() {
        description.push_str(&format!("\n{note}"));
    }
    let url = watch_url(id);
    let mut film = Film {
        channel: Arc::from(CHANNEL),
        topic: Arc::from(topic.as_str()),
        title,
        date,
        seconds,
        description,
        url: url.clone(),
        hd: url.clone(),
        website: url,
        timestamp,
        ..Film::default()
    };
    film.prepare();
    Some(YtItem {
        film,
        lang: lang.into(),
        kind: kind.into(),
        channel_url: entry
            .get("channel_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        views,
    })
}

fn base_args(tool: &Path, lang: &str, cookies: &str) -> Command {
    let mut cmd = Command::new(tool);
    cmd.args(["--no-warnings", "--ignore-config", "--extractor-args"])
        .arg(format!("youtube:lang={}", if lang == "en" { "en" } else { "de" }))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped());
    if !cookies.is_empty() {
        cmd.args(["--cookies-from-browser", cookies]);
    }
    if crate::geo::always() {
        if let Some(proxy) = crate::geo::active() {
            cmd.arg("--proxy").arg(proxy);
        }
    }
    cmd
}

fn run_json(mut cmd: Command) -> Result<Value, String> {
    let out = cmd
        .output()
        .map_err(|e| format!("yt-dlp konnte nicht gestartet werden: {e}"))?;
    if !out.status.success() && out.stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("Unbekannter Fehler");
        return Err(line.trim().chars().take(180).collect());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Antwort von yt-dlp unlesbar: {e}"))
}

fn listing_url(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    let is_channel = (u.contains("/@") || u.contains("/channel/") || u.contains("/c/"))
        && !u.ends_with("/videos")
        && !u.ends_with("/streams")
        && !u.ends_with("/playlists");
    if is_channel {
        format!("{u}/videos")
    } else {
        u.to_owned()
    }
}

pub fn fetch_source(tool: &Path, source: &YoutubeSource) -> Result<Vec<YtItem>, String> {
    let mut cmd = base_args(tool, &source.lang, "");
    cmd.args(["--flat-playlist", "-J", "--playlist-end", "150"]).arg(listing_url(&source.url));
    let json = run_json(cmd)?;
    let now = now_unix();
    Ok(json
        .get("entries")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    make_item(e, &source.name, &source.lang, &source.kind, source.min_minutes * 60, i, now)
                })
                .collect()
        })
        .unwrap_or_default())
}

/// YouTube-Suche. `newest` sortiert nach Datum, sonst nach Relevanz.
pub fn search(tool: &Path, query: &str, min_minutes: u32, newest: bool, count: usize) -> Result<Vec<YtItem>, String> {
    let prefix = if newest { "ytsearchdate" } else { "ytsearch" };
    let lang = guess_lang(query);
    let mut cmd = base_args(tool, lang, "");
    cmd.args(["--flat-playlist", "-J"]).arg(format!("{prefix}{count}:{query}"));
    let json = run_json(cmd)?;
    let now = now_unix();
    Ok(json
        .get("entries")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let title = e.get("title").and_then(Value::as_str).unwrap_or("");
                    let lang = guess_lang(title);
                    let secs = e.get("duration").and_then(Value::as_f64).unwrap_or(0.) as u32;
                    let kind = if secs >= 70 * 60 { "Film" } else if secs >= 20 * 60 { "Doku" } else { "Video" };
                    make_item(e, "", lang, kind, min_minutes * 60, i, now)
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Search with any yt-dlp target (a `ytsearchN:` query or a YouTube results address with an
/// upload-date filter). Keeps the order YouTube returns.
pub fn search_target(tool: &Path, target: &str, min_minutes: u32) -> Result<Vec<YtItem>, String> {
    let mut cmd = base_args(tool, guess_lang(target), "");
    cmd.args(["--flat-playlist", "-J", "--playlist-end", "30"]).arg(target);
    let json = run_json(cmd)?;
    let now = now_unix();
    Ok(json
        .get("entries")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let title = e.get("title").and_then(Value::as_str).unwrap_or("");
                    let secs = e.get("duration").and_then(Value::as_f64).unwrap_or(0.) as u32;
                    let kind = if secs >= 70 * 60 {
                        "Film"
                    } else if secs >= 20 * 60 {
                        "Doku"
                    } else {
                        "Video"
                    };
                    make_item(e, "", guess_lang(title), kind, min_minutes * 60, i, now)
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Address of a YouTube search limited to uploads of the last week.
pub fn recent_search_url(query: &str) -> String {
    let q: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    format!("https://www.youtube.com/results?search_query={q}&sp=EgIIAw%253D%253D")
}

/// Details for one video link (title, length, channel), for adding it to a channel.
pub fn fetch_video(tool: &Path, url: &str) -> Result<Film, String> {
    let mut cmd = base_args(tool, "de", "");
    cmd.args(["-j", "--no-playlist", "--skip-download"]).arg(url);
    let mut json = run_json(cmd)?;
    let id = json
        .get("id")
        .and_then(Value::as_str)
        .ok_or("Kein Video gefunden")?
        .to_owned();
    json["availability"] = Value::Null;
    let title = json.get("title").and_then(Value::as_str).unwrap_or("").to_owned();
    let item = make_item(&json, "", guess_lang(&title), "Video", 0, 0, now_unix())
        .ok_or("Video konnte nicht übernommen werden")?;
    let mut film = item.film;
    film.url = watch_url(&id);
    film.hd = film.url.clone();
    film.website = film.url.clone();
    if let Some(desc) = json.get("description").and_then(Value::as_str) {
        if !desc.is_empty() {
            film.description = desc.chars().take(1200).collect();
        }
    }
    film.prepare();
    Ok(film)
}

/// Neue Videos aus den Abos des eingeloggten Profils (nur bei ausdrücklicher Freigabe).
pub fn subscriptions(tool: &Path, browser: &str, count: usize) -> Result<Vec<YtItem>, String> {
    let mut cmd = base_args(tool, "de", browser);
    cmd.args(["--flat-playlist", "-J", "--playlist-end"])
        .arg(count.to_string())
        .arg("https://www.youtube.com/feed/subscriptions");
    let json = run_json(cmd)?;
    let now = now_unix();
    Ok(json
        .get("entries")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let title = e.get("title").and_then(Value::as_str).unwrap_or("");
                    make_item(e, "", guess_lang(title), "Video", 2 * 60, i, now)
                })
                .collect()
        })
        .unwrap_or_default())
}

#[derive(Clone)]
pub struct Resolved {
    pub stream: String,
    pub description: String,
    pub date: String,
    pub seconds: u32,
}

/// Finds a stream AVPlayer can play: the HLS master playlist carries picture and sound up to 1080p.
pub fn resolve(tool: &Path, url: &str, cookies: &str) -> Result<Resolved, String> {
    let mut cmd = base_args(tool, "de", cookies);
    cmd.args(["-j", "--no-playlist"]).arg(url);
    let mut via_proxy = crate::geo::always();
    let json = match run_json(cmd) {
        Ok(json) => json,
        Err(e) if !via_proxy && crate::geo::is_country_block(&e) => {
            // Blocked here: try again through the app-only proxy, if one is set.
            let Some(proxy) = crate::geo::active() else {
                return Err(format!("{e} · Tipp: Deutschland-Zugang in den Einstellungen unter „Quellen“ eintragen."));
            };
            let mut cmd = base_args(tool, "de", cookies);
            cmd.args(["-j", "--no-playlist", "--proxy"]).arg(proxy).arg(url);
            via_proxy = true;
            run_json(cmd)?
        }
        Err(e) => return Err(e),
    };
    let formats = json.get("formats").and_then(Value::as_array).cloned().unwrap_or_default();
    let manifest = formats
        .iter()
        .filter_map(|f| f.get("manifest_url").and_then(Value::as_str))
        .find(|u| u.contains("hls"))
        .map(str::to_owned);
    let combined = || {
        formats
            .iter()
            .rev()
            .filter(|f| {
                f.get("vcodec").and_then(Value::as_str).is_some_and(|v| v != "none")
                    && f.get("acodec").and_then(Value::as_str).is_some_and(|a| a != "none")
            })
            .find_map(|f| f.get("url").and_then(Value::as_str).map(str::to_owned))
    };
    let stream = manifest
        .or_else(combined)
        .ok_or_else(|| "Für dieses Video gibt es keinen abspielbaren Stream (evtl. Altersfreigabe oder Mitglieder-Video).".to_owned())?;
    // The stream address is tied to the address that asked for it, so play it through the relay too.
    let stream = if via_proxy {
        crate::geo::relay_url(&stream).ok_or("Proxy-Relay konnte nicht starten.")?
    } else {
        stream
    };
    let date = json
        .get("upload_date")
        .and_then(Value::as_str)
        .filter(|d| d.len() == 8)
        .map(|d| format!("{}.{}.{}", &d[6..8], &d[4..6], &d[0..4]))
        .unwrap_or_default();
    Ok(Resolved {
        stream,
        description: json.get("description").and_then(Value::as_str).unwrap_or("").to_owned(),
        date,
        seconds: json.get("duration").and_then(Value::as_f64).unwrap_or(0.) as u32,
    })
}

/// Download with yt-dlp into `temp` (mp4). `url` may carry `#h=<height>`.
pub fn download(
    url: &str,
    temp: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let tool = find_tool().ok_or("Für YouTube-Downloads wird yt-dlp benötigt (brew install yt-dlp).")?;
    let (watch, height) = match url.split_once("#h=") {
        Some((w, h)) => (w, h.parse::<u32>().unwrap_or(1080)),
        None => (url, 1080),
    };
    let first = download_attempt(&tool, watch, height, temp, cancel, crate::geo::always(), &mut on_progress);
    match first {
        Err(e) if e != "Abgebrochen" && !crate::geo::always() && crate::geo::active().is_some() => {
            download_attempt(&tool, watch, height, temp, cancel, true, &mut on_progress)
        }
        other => other,
    }
}

fn download_attempt(
    tool: &Path,
    watch: &str,
    height: u32,
    temp: &Path,
    cancel: &AtomicBool,
    via_proxy: bool,
    on_progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let work = temp.with_extension("ytdir");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let format = format!(
        "bv*[height<={height}][ext=mp4]+ba[ext=m4a]/b[height<={height}][ext=mp4]/bv*[height<={height}]+ba/b"
    );
    let mut child = Command::new(tool)
        .args(["--no-warnings", "--ignore-config", "--no-playlist", "--newline", "-f"])
        .arg(format)
        .args(["--merge-output-format", "mp4", "--progress-template"])
        .arg("download:PROG %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s")
        .args(if via_proxy {
            vec!["--proxy".to_owned(), crate::geo::active().unwrap_or_default()]
        } else {
            Vec::new()
        })
        .arg("-o")
        .arg(work.join("video.%(ext)s"))
        .arg(watch)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("yt-dlp konnte nicht starten: {e}"))?;
    let stdout = child.stdout.take();
    let mut part_base = 0u64;
    let mut last_done = 0u64;
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            if let Some(rest) = line.strip_prefix("PROG ") {
                let mut it = rest.split_whitespace().map(|s| s.parse::<f64>().ok());
                let done = it.next().flatten().unwrap_or(0.) as u64;
                let total = it.next().flatten().or(it.next().flatten()).map(|t| t as u64);
                // Video and sound come as two parts; keep the bar moving forward.
                if done + 1_000_000 < last_done {
                    part_base += last_done;
                }
                last_done = done;
                on_progress(part_base + done, total.map(|t| part_base + t));
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_dir_all(&work);
        return Err("Abgebrochen".into());
    }
    if !status.success() {
        let _ = fs::remove_dir_all(&work);
        return Err("YouTube-Download fehlgeschlagen · yt-dlp aktualisieren (brew upgrade yt-dlp)".into());
    }
    let file = fs::read_dir(&work)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "mp4" || x == "mkv" || x == "webm"))
        .ok_or("yt-dlp hat keine Videodatei erzeugt")?;
    fs::rename(&file, temp).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&work);
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub enum YtAction {
    Play { start: Option<f64> },
    Inline,
}

pub struct YoutubeState {
    pub items: Vec<YtItem>,
    pub fetched_unix: i64,
    pub refreshing: bool,
    pub errors: Vec<String>,
    pub merge_pending: bool,
    pub lang: String,
    pub kind: String,
    pub local_query: String,
    pub search_input: String,
    pub search_newest: bool,
    pub searching: bool,
    pub search_results: Vec<YtItem>,
    pub search_error: Option<String>,
    pub resolved: HashMap<String, (Resolved, Instant)>,
    pub resolving: Option<String>,
    pub resolve_failed: HashMap<String, Instant>,
    pub manage_open: bool,
    pub new_url: String,
    pub new_name: String,
    pub new_lang: String,
    pub new_kind: String,
    pub tool: Option<PathBuf>,
    /// Sources whose videos are blocked at the current location.
    pub blocked_sources: HashSet<String>,
}

impl Default for YoutubeState {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            fetched_unix: 0,
            refreshing: false,
            errors: Vec::new(),
            merge_pending: false,
            lang: String::new(),
            kind: String::new(),
            local_query: String::new(),
            search_input: String::new(),
            search_newest: false,
            searching: false,
            search_results: Vec::new(),
            search_error: None,
            resolved: HashMap::new(),
            resolving: None,
            resolve_failed: HashMap::new(),
            manage_open: false,
            new_url: String::new(),
            new_name: String::new(),
            new_lang: "de".into(),
            new_kind: "Film".into(),
            tool: find_tool(),
            blocked_sources: HashSet::new(),
        }
    }
}

impl YoutubeState {
    pub fn load_cache(&mut self, storage: &Path) {
        let Ok(bytes) = fs::read(storage.join("youtube.json")) else {
            return;
        };
        if let Ok(mut cache) = serde_json::from_slice::<CacheFile>(&bytes) {
            for item in &mut cache.items {
                item.film.prepare();
            }
            self.items = cache.items;
            self.fetched_unix = cache.fetched_unix;
        }
    }

    fn save_cache(&self, storage: &Path) {
        if storage.as_os_str().is_empty() {
            return;
        }
        let cache = CacheFile {
            fetched_unix: self.fetched_unix,
            items: self.items.clone(),
        };
        if let Ok(bytes) = serde_json::to_vec(&cache) {
            let tmp = storage.join("youtube.json.tmp");
            if fs::write(&tmp, bytes).is_ok() {
                let _ = fs::rename(tmp, storage.join("youtube.json"));
            }
        }
    }

    pub fn films(&self) -> Vec<Film> {
        self.items.iter().map(|i| i.film.clone()).collect()
    }

    pub fn stale(&self) -> bool {
        now_unix() - self.fetched_unix > REFRESH_AFTER_SECS
    }

    pub fn item_for(&self, url: &str) -> Option<&YtItem> {
        self.items
            .iter()
            .chain(self.search_results.iter())
            .find(|i| i.film.url == url)
    }

    /// Fictional examples so the screenshot check shows the page without network access.
    pub fn sample(&mut self) {
        let rows = [
            ("Die Spur im Schnee", "Netzkino", "de", "Film", 98),
            ("Nachtzug nach Lissabon-Süd", "Netzkino", "de", "Film", 104),
            ("Der letzte Sommer am Fluss", "Netzkino", "de", "Film", 91),
            ("Kommissarin Brandt ermittelt", "Netzkino", "de", "Film", 88),
            ("Das Erbe der Hanse", "Terra X History", "de", "Doku", 43),
            ("Rom und die Germanen", "Terra X History", "de", "Doku", 44),
            ("Gold der Pharaonen", "Terra X History", "de", "Doku", 42),
            ("Midnight on Route 9", "FilmRise Movies", "en", "Film", 93),
            ("The Lighthouse Keeper", "Popcornflix", "en", "Film", 101),
            ("A Winter Wedding", "FilmRise Movies", "en", "Film", 86),
            ("Rivers of Steel", "Timeline", "en", "Doku", 52),
            ("Inside the Arctic Station", "Free Documentary", "en", "Doku", 48),
            ("Starthilfe geben", "Knallerfrauen", "de", "Serie", 22),
            ("Ein Tag im Büro", "Knallerfrauen", "de", "Serie", 21),
        ];
        let now = now_unix();
        self.items = rows
            .iter()
            .enumerate()
            .map(|(i, (title, channel, lang, kind, min))| {
                let mut film = Film {
                    channel: Arc::from(CHANNEL),
                    topic: Arc::from(*channel),
                    title: (*title).into(),
                    seconds: min * 60,
                    description: format!("{} · {} · YouTube-Kanal {} (Beispiel)", kind_label(kind), lang_label(lang), channel),
                    url: format!("demo-yt:{i}"),
                    timestamp: now - i as i64 * 3600,
                    ..Film::default()
                };
                film.prepare();
                YtItem {
                    film,
                    lang: (*lang).into(),
                    kind: (*kind).into(),
                    channel_url: String::new(),
                    views: 1000,
                }
            })
            .collect();
        self.fetched_unix = now;
    }
}

impl App {
    pub fn youtube_enabled(&self) -> bool {
        self.profile.sources.youtube
    }

    pub fn youtube_init(&mut self, ctx: &Context) {
        if !self.profile.youtube_seeded {
            self.profile.youtube_sources = starter_sources();
            self.profile.youtube_seeded = true;
            self.save();
        }
        self.youtube.load_cache(&self.storage);
        if self.youtube_enabled() && (self.youtube.stale() || self.youtube.items.is_empty()) {
            self.youtube_refresh(ctx);
        }
    }

    pub fn youtube_refresh(&mut self, ctx: &Context) {
        if self.youtube.refreshing || self.shot.is_some() {
            return;
        }
        let Some(tool) = self.youtube.tool.clone() else {
            self.youtube.errors = vec!["yt-dlp fehlt. Installieren mit: brew install yt-dlp".into()];
            return;
        };
        let sources: Vec<YoutubeSource> = self
            .profile
            .youtube_sources
            .iter()
            .filter(|s| s.enabled)
            .cloned()
            .collect();
        self.youtube.refreshing = true;
        self.status = format!("YouTube: {} Kanäle werden aktualisiert …", sources.len());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let mut handles = Vec::new();
            for chunk in sources.chunks(sources.len().div_ceil(4).max(1)) {
                let chunk = chunk.to_vec();
                let tool = tool.clone();
                handles.push(thread::spawn(move || {
                    chunk
                        .iter()
                        .map(|s| (s.name.clone(), fetch_source(&tool, s)))
                        .collect::<Vec<_>>()
                }));
            }
            let mut items = Vec::new();
            let mut errors = Vec::new();
            for h in handles {
                for (name, result) in h.join().unwrap_or_default() {
                    match result {
                        Ok(mut list) => items.append(&mut list),
                        Err(e) => errors.push(format!("{name}: {e}")),
                    }
                }
            }
            let _ = tx.send(Event::YoutubeLoaded { items, errors });
            ctx.request_repaint();
        });
    }

    pub fn youtube_loaded(&mut self, ctx: &Context, items: Vec<YtItem>, errors: Vec<String>) {
        self.youtube.refreshing = false;
        self.youtube.errors = errors;
        if !items.is_empty() {
            let mut seen = HashSet::new();
            self.youtube.items = items.into_iter().filter(|i| seen.insert(i.film.url.clone())).collect();
            self.youtube.fetched_unix = now_unix();
            self.youtube.save_cache(&self.storage);
        }
        self.status = format!("YouTube: {} ganze Filme, Folgen und Dokus", self.youtube.items.len());
        self.youtube_sync_catalog(ctx);
        self.youtube_probe(ctx);
    }

    /// Checks one title per channel to find channels that are blocked at this location.
    pub fn youtube_probe(&mut self, ctx: &Context) {
        let Some(tool) = self.youtube.tool.clone() else {
            return;
        };
        let mut samples: Vec<(String, String)> = Vec::new();
        for item in &self.youtube.items {
            if !samples.iter().any(|(name, _)| *name == item.film.topic.as_ref()) {
                samples.push((item.film.topic.to_string(), item.film.url.clone()));
            }
        }
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let blocked: Vec<String> = samples
                .into_iter()
                .filter(|(_, url)| {
                    let mut cmd = base_args(&tool, "de", "");
                    cmd.args(["--simulate", "--no-playlist", "-f", "b/bv*"]).arg(url);
                    match cmd.output() {
                        Ok(out) if !out.status.success() => {
                            crate::geo::is_country_block(&String::from_utf8_lossy(&out.stderr))
                        }
                        _ => false,
                    }
                })
                .map(|(name, _)| name)
                .collect();
            let _ = tx.send(Event::YoutubeProbe(blocked));
            ctx.request_repaint();
        });
    }

    /// Puts the YouTube titles into the shared catalog (or takes them out when switched off),
    /// so search, filters, bookmarks and history work the same for every source.
    pub fn youtube_sync_catalog(&mut self, ctx: &Context) {
        if self.demo || self.shot.is_some() {
            return;
        }
        if self.busy {
            self.youtube.merge_pending = true;
            return;
        }
        self.youtube.merge_pending = false;
        self.busy = true;
        let films = Arc::clone(&self.films);
        let extra = if self.youtube_enabled() { self.youtube.films() } else { Vec::new() };
        let started: HashSet<String> = self.profile.playback_positions.keys().cloned().collect();
        let country = self.active_country().map(str::to_owned);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let mut all: Vec<Film> = films
                .iter()
                .filter(|f| f.channel.as_ref() != CHANNEL)
                .cloned()
                .collect();
            all.extend(extra);
            let _ = tx.send(Event::Catalog(Ok(CatalogData::build(all, &started, country.as_deref()))));
            ctx.request_repaint();
        });
    }

    pub fn youtube_search(&mut self, ctx: &Context) {
        let query = self.youtube.search_input.trim().to_owned();
        if query.is_empty() || self.youtube.searching {
            return;
        }
        let Some(tool) = self.youtube.tool.clone() else {
            self.youtube.search_error = Some("yt-dlp fehlt. Installieren mit: brew install yt-dlp".into());
            return;
        };
        self.youtube.searching = true;
        self.youtube.search_error = None;
        let newest = self.youtube.search_newest;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = search(&tool, &query, 20, newest, 40);
            let _ = tx.send(Event::YoutubeSearchDone(query, result));
            ctx.request_repaint();
        });
    }

    /// Returns a film whose address the player can open. Starts the lookup in the background
    /// when needed and plays as soon as it is ready.
    pub fn youtube_playable(&mut self, film: &Film, action: YtAction) -> Option<Film> {
        let key = film.url.clone();
        if let Some((resolved, when)) = self.youtube.resolved.get(&key) {
            if when.elapsed() < RESOLVE_TTL {
                let mut f = film.clone();
                f.url = resolved.stream.clone();
                f.hd = resolved.stream.clone();
                f.low = String::new();
                f.website = key;
                return Some(f);
            }
        }
        if self.youtube.resolving.as_deref() == Some(key.as_str()) {
            return None;
        }
        if action == YtAction::Inline
            && self
                .youtube
                .resolve_failed
                .get(&key)
                .is_some_and(|t| t.elapsed() < Duration::from_secs(120))
        {
            return None;
        }
        let Some(tool) = self.youtube.tool.clone() else {
            self.status = "Für YouTube-Wiedergabe wird yt-dlp benötigt (brew install yt-dlp).".into();
            return None;
        };
        if self.shot.is_some() {
            return None;
        }
        self.youtube.resolving = Some(key.clone());
        self.status = format!("YouTube-Stream für „{}“ wird vorbereitet …", film.title);
        let cookies = self.profile.youtube_browser.clone();
        let (tx, film) = (self.tx.clone(), film.clone());
        let ctx = self.last_ctx.clone();
        thread::spawn(move || {
            let mut result = resolve(&tool, &film.url, "");
            if result.is_err() && !cookies.is_empty() {
                result = resolve(&tool, &film.url, &cookies);
            }
            let _ = tx.send(Event::YoutubeResolved { film, action, result });
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        None
    }

    pub fn youtube_resolved(&mut self, film: Film, action: YtAction, result: Result<Resolved, String>) {
        if self.youtube.resolving.as_deref() == Some(film.url.as_str()) {
            self.youtube.resolving = None;
        }
        match result {
            Ok(resolved) => {
                if let Some(sel) = self.selected.as_mut() {
                    if sel.url == film.url && !resolved.description.is_empty() {
                        sel.description = resolved.description.clone();
                        if sel.date.is_empty() {
                            sel.date = resolved.date.clone();
                        }
                    }
                }
                self.youtube.resolved.insert(film.url.clone(), (resolved, Instant::now()));
                self.status.clear();
                if let YtAction::Play { start } = action {
                    self.play_at(&film, start, None);
                }
            }
            Err(e) => {
                self.youtube.resolve_failed.insert(film.url.clone(), Instant::now());
                self.status = format!("YouTube · {e}");
            }
        }
    }

    pub fn youtube_page(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        ScrollArea::vertical().id_salt("youtube_page").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(text("YouTube", 29., p.text).family(crate::art::heading()));
                ui.add_space(10.);
                ui.label(text(
                    format!(
                        "{} ganze Filme, Folgen und Dokus aus {} ausgewählten Kanälen · Deutsch & Englisch",
                        self.youtube.items.len(),
                        self.profile.youtube_sources.iter().filter(|s| s.enabled).count()
                    ),
                    13.,
                    p.muted,
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.youtube.refreshing { "Aktualisiert …" } else { "Aktualisieren" };
                    if action(ui, p, label, false).clicked() {
                        self.youtube_refresh(&ctx);
                    }
                    let manage = "Kanäle & Regeln";
                    if action(ui, p, manage, false).clicked() {
                        self.youtube.manage_open = !self.youtube.manage_open;
                    }
                });
            });
            if self.youtube.tool.is_none() {
                ui.label(text("yt-dlp ist nicht installiert. Im Terminal: brew install yt-dlp", 13., p.warning));
            }
            for err in self.youtube.errors.iter().take(3) {
                ui.label(text(err, 11., p.muted));
            }
            ui.add_space(8.);
            if self.youtube.manage_open {
                self.youtube_manage(ui, p);
                ui.add_space(10.);
            }

            // Featured film (Netflix-style banner), changes daily among the most-watched titles.
            let proxy_ok = crate::geo::active().is_some();
            let mut top: Vec<&YtItem> = self
                .youtube
                .items
                .iter()
                .filter(|i| i.kind == "Film" && !self.profile.hidden.contains(&i.film.url))
                .filter(|i| proxy_ok || !self.youtube.blocked_sources.contains(i.film.topic.as_ref()))
                .collect();
            top.sort_by(|a, b| b.views.cmp(&a.views));
            if !top.is_empty() {
                let day = (now_unix() / 86_400) as usize;
                let featured = top[day % top.len().min(5)].film.clone();
                self.hero(ui, p, &featured);
                ui.add_space(14.);
            }

            // Filters
            ui.horizontal_wrapped(|ui| {
                for (code, label) in [("", "Alle Sprachen"), ("de", "Deutsch"), ("en", "Englisch")] {
                    if chip(ui, p, label, self.youtube.lang == code).clicked() {
                        self.youtube.lang = code.into();
                    }
                }
                ui.add_space(12.);
                for (code, label) in [("", "Alles"), ("Film", "Filme"), ("Serie", "Serien"), ("Doku", "Dokus")] {
                    if chip(ui, p, label, self.youtube.kind == code).clicked() {
                        self.youtube.kind = code.into();
                    }
                }
                ui.add_space(12.);
                ui.add(
                    egui::TextEdit::singleline(&mut self.youtube.local_query)
                        .hint_text("In YouTube-Titeln filtern")
                        .desired_width(200.),
                );
            });
            ui.add_space(10.);

            // Search on YouTube
            Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1., p.line))
                .corner_radius(10)
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        Glyph::Search.paint(ui.painter(), ui.cursor().min + egui::vec2(9., 11.), p.muted);
                        ui.add_space(20.);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.youtube.search_input)
                                .hint_text("Auf YouTube nach ganzen Filmen, Folgen oder Dokus suchen")
                                .desired_width((ui.available_width() - 260.).max(160.)),
                        );
                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if chip(ui, p, "Neueste zuerst", self.youtube.search_newest).clicked() {
                            self.youtube.search_newest = !self.youtube.search_newest;
                        }
                        let label = if self.youtube.searching { "Sucht …" } else { "Suchen" };
                        if action(ui, p, label, true).clicked() || enter {
                            self.youtube_search(&ctx);
                        }
                    });
                    ui.label(text("Nur Videos ab 20 Minuten. Treffer lassen sich abspielen, merken, laden oder ihr Kanal als Quelle übernehmen.", 11., p.muted));
                    if let Some(err) = &self.youtube.search_error {
                        ui.label(text(err, 12., p.warning));
                    }
                });
            if !self.youtube.search_results.is_empty() {
                ui.add_space(10.);
                let results: Vec<Film> = self.youtube.search_results.iter().map(|i| i.film.clone()).collect();
                let _ = self.film_row(ui, p, "Suchergebnisse", &results, "yt_search");
                let mut channels: Vec<(String, String, String)> = Vec::new();
                for item in &self.youtube.search_results {
                    if !item.channel_url.is_empty()
                        && !channels.iter().any(|c| c.1 == item.channel_url)
                        && !self.profile.youtube_sources.iter().any(|s| s.url == item.channel_url)
                    {
                        channels.push((item.film.topic.to_string(), item.channel_url.clone(), item.lang.clone()));
                    }
                }
                if !channels.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(text("Kanal als Quelle übernehmen:", 12., p.muted));
                        for (name, url, lang) in channels.into_iter().take(6) {
                            if chip(ui, p, &format!("+ {name}"), false).clicked() {
                                self.profile.youtube_sources.push(YoutubeSource {
                                    name,
                                    url,
                                    lang,
                                    kind: "Film".into(),
                                    min_minutes: 40,
                                    enabled: true,
                                });
                                self.save();
                                self.youtube_refresh(&ctx);
                            }
                        }
                    });
                }
            }
            ui.add_space(12.);

            // Rows per kind and language, then per channel (Netflix-style shelves).
            let q = self.youtube.local_query.to_lowercase();
            let proxy_on = crate::geo::active().is_some();
            if !self.youtube.blocked_sources.is_empty() && !proxy_on {
                let mut names: Vec<String> = self.youtube.blocked_sources.iter().cloned().collect();
                names.sort_unstable();
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(
                        format!(
                            "An deinem Standort gesperrt und ausgeblendet: {}. Mit einem Deutschland-Zugang nur für diese App abspielbar.",
                            names.join(", ")
                        ),
                        12.,
                        p.warning,
                    ));
                    if ui.small_button("Einrichten").clicked() {
                        self.go(crate::Page::Settings);
                    }
                });
                ui.add_space(6.);
            }
            let visible: Vec<&YtItem> = self
                .youtube
                .items
                .iter()
                .filter(|i| self.youtube.lang.is_empty() || i.lang == self.youtube.lang)
                .filter(|i| self.youtube.kind.is_empty() || i.kind == self.youtube.kind)
                .filter(|i| q.is_empty() || i.film.index.contains(&q))
                .filter(|i| !self.profile.hidden.contains(&i.film.url))
                .filter(|i| proxy_on || !self.youtube.blocked_sources.contains(i.film.topic.as_ref()))
                .collect();

            if visible.is_empty() {
                ui.label(text(
                    if self.youtube.refreshing {
                        "Kanäle werden geladen …"
                    } else {
                        "Keine Titel für diese Auswahl."
                    },
                    14.,
                    p.muted,
                ));
                return;
            }
            let mut shelves: Vec<(String, Vec<Film>)> = Vec::new();
            let mut popular: Vec<&&YtItem> = visible.iter().filter(|i| i.kind == "Film").collect();
            popular.sort_by(|a, b| b.views.cmp(&a.views));
            if popular.len() > 3 {
                shelves.push(("Beliebte Filme".into(), popular.iter().take(20).map(|i| i.film.clone()).collect()));
            }
            for (kind, lang, title) in [
                ("Film", "de", "Filme auf Deutsch"),
                ("Film", "en", "Filme auf Englisch"),
                ("Serie", "", "Serien & ganze Folgen"),
                ("Doku", "de", "Dokus auf Deutsch"),
                ("Doku", "en", "Dokus auf Englisch"),
            ] {
                let mut list: Vec<Film> = visible
                    .iter()
                    .filter(|i| i.kind == kind && (lang.is_empty() || i.lang == lang))
                    .map(|i| i.film.clone())
                    .collect();
                list.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
                if !list.is_empty() {
                    list.truncate(30);
                    shelves.push((title.into(), list));
                }
            }
            let mut by_channel: Vec<(String, Vec<Film>)> = Vec::new();
            for item in &visible {
                match by_channel.iter_mut().find(|(n, _)| *n == item.film.topic.as_ref()) {
                    Some((_, list)) => list.push(item.film.clone()),
                    None => by_channel.push((item.film.topic.to_string(), vec![item.film.clone()])),
                }
            }
            for (name, mut list) in by_channel {
                list.truncate(30);
                shelves.push((format!("Kanal · {name}"), list));
            }
            for (i, (title, list)) in shelves.iter().enumerate() {
                let _ = self.film_row(ui, p, title, list, &format!("yt_row_{i}"));
                ui.add_space(6.);
            }
        });
    }

    fn youtube_manage(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        p.panel_frame(14).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(text("Kanäle & Regeln", 17., p.text).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::ui::widgets::glyph_button(ui, p, Glyph::Close, "Ausblenden", false).clicked() {
                        self.youtube.manage_open = false;
                    }
                });
            });
            ui.label(text(
                "Nur diese Kanäle fließen in die Mediathek ein. Kurze Clips, Trailer und Mitglieder-Videos werden aussortiert.",
                12.,
                p.muted,
            ));
            ui.add_space(6.);
            let mut remove = None;
            let mut changed = false;
            let blocked = self.youtube.blocked_sources.clone();
            for (idx, s) in self.profile.youtube_sources.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    if chip(ui, p, if s.enabled { "An" } else { "Aus" }, s.enabled).clicked() {
                        s.enabled = !s.enabled;
                        changed = true;
                    }
                    ui.label(text(&s.name, 14., p.text).strong());
                    ui.label(text(format!("{} · {}", lang_label(&s.lang), s.kind), 12., p.muted));
                    if blocked.contains(&s.name) {
                        ui.label(text("an deinem Standort gesperrt", 12., p.warning));
                    }
                    ui.label(text("ab", 12., p.muted));
                    let mut min = s.min_minutes;
                    if ui
                        .add(egui::DragValue::new(&mut min).range(1..=240).suffix(" Min."))
                        .changed()
                    {
                        s.min_minutes = min;
                        changed = true;
                    }
                    if ui.small_button("Entfernen").clicked() {
                        remove = Some(idx);
                    }
                });
            }
            if let Some(idx) = remove {
                self.profile.youtube_sources.remove(idx);
                changed = true;
            }
            ui.add_space(8.);
            ui.label(text("Kanal oder Playlist hinzufügen", 13., p.text).strong());
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.youtube.new_url)
                        .hint_text("https://www.youtube.com/@kanal oder Playlist-Link")
                        .desired_width(300.),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.youtube.new_name)
                        .hint_text("Anzeigename")
                        .desired_width(140.),
                );
                for (code, label) in [("de", "Deutsch"), ("en", "Englisch")] {
                    if chip(ui, p, label, self.youtube.new_lang == code).clicked() {
                        self.youtube.new_lang = code.into();
                    }
                }
                for kind in ["Film", "Serie", "Doku"] {
                    if chip(ui, p, kind, self.youtube.new_kind == kind).clicked() {
                        self.youtube.new_kind = kind.into();
                    }
                }
                let url = self.youtube.new_url.trim().to_owned();
                if action(ui, p, "Hinzufügen", true).clicked() && url.starts_with("https://") && url.contains("youtube.com/") {
                    let name = if self.youtube.new_name.trim().is_empty() {
                        url.rsplit('/').find(|s| !s.is_empty() && *s != "videos").unwrap_or("Kanal").trim_start_matches('@').to_owned()
                    } else {
                        self.youtube.new_name.trim().to_owned()
                    };
                    let kind = self.youtube.new_kind.clone();
                    self.profile.youtube_sources.push(YoutubeSource {
                        name,
                        url,
                        lang: self.youtube.new_lang.clone(),
                        min_minutes: if kind == "Film" { 60 } else if kind == "Serie" { 15 } else { 30 },
                        kind,
                        enabled: true,
                    });
                    self.youtube.new_url.clear();
                    self.youtube.new_name.clear();
                    changed = true;
                }
            });
            if ui.small_button("Empfohlene Startkanäle wiederherstellen").clicked() {
                for s in starter_sources() {
                    if !self.profile.youtube_sources.iter().any(|x| x.url == s.url) {
                        self.profile.youtube_sources.push(s);
                    }
                }
                changed = true;
            }
            if changed {
                self.save();
                self.youtube_refresh(&ctx);
            }
        });
    }

    /// One horizontal shelf of cards. Shared by YouTube and „Meine Kanäle“.
    pub fn film_row(&mut self, ui: &mut Ui, p: &Palette, title: &str, films: &[Film], salt: &str) -> Option<Film> {
        let ctx = ui.ctx().clone();
        if !title.is_empty() {
            ui.label(text(title, 18., p.text).strong());
            ui.add_space(4.);
        }
        let mut chosen = None;
        let mut play = None;
        let mut download = None;
        let mut bookmark = None;
        let mut hide = None;
        // A pending jump from the arrow buttons of the previous frame.
        let jump_id = ui.make_persistent_id((salt, "shelf_jump"));
        let jump: Option<f32> = ctx.data_mut(|d| d.remove_temp(jump_id));
        let mut area = ScrollArea::horizontal()
            .id_salt(salt)
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible);
        if let Some(x) = jump {
            area = area.horizontal_scroll_offset(x);
        }
        let out = area.show(ui, |ui| {
            ui.horizontal(|ui| {
                for film in films {
                    let saved = self.saved(film);
                    let progress = self.progress(film);
                    let preview = self.previews.get(&ctx, film).cloned();
                    match card(ui, p, film, 220., preview.as_ref(), saved, progress, "Ausblenden", false) {
                        CardAction::Open => chosen = Some(film.clone()),
                        CardAction::Play => play = Some(film.clone()),
                        CardAction::Download => download = Some(film.clone()),
                        CardAction::Bookmark => bookmark = Some(film.clone()),
                        CardAction::Remove => hide = Some(film.clone()),
                        CardAction::None => {}
                    }
                }
            });
        });
        // Visible arrows at both ends: one click moves about one screen width.
        let view = out.inner_rect;
        let x = out.state.clamped_offset().x;
        let max = (out.content_size.x - view.width()).max(0.);
        let page = (view.width() - 120.).max(220.);
        let image_mid = view.top() + crate::ui::widgets::card_image_height(220.) / 2.;
        for (left, show, target) in [
            (true, x > 1., (x - page).max(0.)),
            (false, x < max - 1., (x + page).min(max)),
        ] {
            if !show {
                continue;
            }
            let center = egui::pos2(
                if left { view.left() + 22. } else { view.right() - 22. },
                image_mid,
            );
            let r = egui::Rect::from_center_size(center, egui::Vec2::splat(40.));
            let resp = ui.interact(r, ui.make_persistent_id((salt, left)), egui::Sense::click());
            let painter = ui.painter();
            painter.circle_filled(
                center,
                19.,
                egui::Color32::from_black_alpha(if resp.hovered() { 220 } else { 160 }),
            );
            let glyph = if left { Glyph::Back } else { Glyph::Forward };
            glyph.paint(painter, center, egui::Color32::WHITE);
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.on_hover_text(if left { "Zurück blättern" } else { "Weiter blättern" }).clicked() {
                ctx.data_mut(|d| d.insert_temp(jump_id, target));
                ctx.request_repaint();
            }
        }
        if let Some(film) = bookmark {
            self.bookmark(&film);
        } else if let Some(film) = download {
            self.download(&ctx, &film);
        } else if let Some(film) = hide {
            self.hide_film(&film);
        } else if let Some(film) = play {
            self.play(&film);
            self.selected = Some(film.clone());
            self.selected_row = None;
            return Some(film);
        } else if let Some(film) = chosen {
            self.show_film(&film);
            return Some(film);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_ids_and_titles() {
        assert_eq!(video_id("https://www.youtube.com/watch?v=cu_rfuSPbrE#h=720"), Some("cu_rfuSPbrE"));
        assert_eq!(video_id("https://example.com/x.mp4"), None);
        let (t, _) = clean_title("Clash of The Santas | Full Movie");
        assert_eq!(t, "Clash of The Santas");
        let (t, n) = clean_title("Tom Sawyer vs. Zombies (ACTION HORROR ganzer Film Deutsch, Zombiefilme in voller Länge anschauen)");
        assert_eq!(t, "Tom Sawyer vs. Zombies");
        assert!(n.contains("HORROR"));
        assert_eq!(guess_lang("Der grausamste Konzern der Geschichte"), "de");
        assert_eq!(guess_lang("The Attack on Pearl Harbor"), "en");
    }

    #[test]
    fn short_and_member_videos_are_skipped() {
        let e: Value = serde_json::json!({"id":"abcdefgh","title":"Clip","duration":120.0});
        assert!(make_item(&e, "X", "de", "Film", 3600, 0, 0).is_none());
        let e: Value = serde_json::json!({"id":"abcdefgh","title":"Film","duration":5400.0,"availability":"subscriber_only"});
        assert!(make_item(&e, "X", "de", "Film", 3600, 0, 0).is_none());
        let e: Value = serde_json::json!({"id":"abcdefgh","title":"Film | Full Movie","duration":5400.0});
        let item = make_item(&e, "X", "en", "Film", 3600, 0, 0).unwrap();
        assert_eq!(item.film.channel.as_ref(), CHANNEL);
        assert_eq!(item.film.title, "Film");
    }

    /// Live check against YouTube: `cargo test -- --ignored youtube_live`
    #[test]
    #[ignore]
    fn youtube_live() {
        let tool = find_tool().expect("yt-dlp");
        let mut items = Vec::new();
        for s in starter_sources() {
            match fetch_source(&tool, &s) {
                Ok(list) => {
                    eprintln!("{:<20} {:>4}", s.name, list.len());
                    items.extend(list);
                }
                Err(e) => eprintln!("{:<20} FEHLER {e}", s.name),
            }
        }
        assert!(items.len() > 50, "only {} items", items.len());
        for i in items.iter().take(3) {
            eprintln!("{} | {} | {} Min.", i.film.topic, i.film.title, i.film.seconds / 60);
        }
        let mut first = None;
        for s in starter_sources() {
            let mine: Vec<&YtItem> = items.iter().filter(|i| i.film.topic.as_ref() == s.name).take(2).collect();
            let ok = mine.iter().filter(|i| resolve(&tool, &i.film.url, "").map(|r| first.get_or_insert(r)).is_ok()).count();
            eprintln!("PLAY {:<20} {ok}/{}", s.name, mine.len());
        }
        let r = first.expect("stream");
        assert!(r.stream.starts_with("https://"));
        eprintln!("stream ok, {} s, desc {} chars", r.seconds, r.description.len());
        let found = search(&tool, "Grateful Dead documentary", 4, false, 10).expect("search");
        eprintln!("search: {}", found.len());
        assert!(!found.is_empty());
    }
}

//! Private, local video index. Never merge these records into the public catalog or MCP.
pub(crate) mod filmdata;
mod groups;
mod matching;
mod queue;
mod research;
use crate::{
    art,
    catalog::{self, Film},
    ui::{
        theme::{text, Palette},
        widgets::{action, chip, program_text},
    },
    App, Page,
};
use egui::{Ui, Vec2};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, OnceLock},
    thread,
    time::{Duration, Instant},
};
type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Folder(PathBuf),
    Mega(String),
    Drive(String),
}

impl Source {
    fn badge(&self) -> &str {
        match self {
            Self::Folder(p) if p.to_string_lossy().contains("/CloudStorage/GoogleDrive-") => {
                "Drive"
            }
            Self::Folder(p) if p.starts_with("/Volumes") => "Extern",
            Self::Folder(_) => "Lokal",
            Self::Mega(_) => "MEGA",
            Self::Drive(_) => "Drive",
        }
    }
    fn label(&self) -> String {
        let name = match self {
            Self::Folder(p) => p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Mega(s) | Self::Drive(s) => s.clone(),
        };
        format!("{} · {}", self.badge(), name)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Movie {
    path: String,
    id: String,
    title: String,
    year: String,
    group: String,
    format: String,
    seconds: u32,
    height: u32,
    bytes: u64,
    episode: String,
    summary: String,
    #[serde(skip)]
    info: Option<filmdata::Info>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Library {
    sources: Vec<(Source, Vec<Movie>)>,
}

fn video(path: &str) -> bool {
    let p = Path::new(path);
    if p.components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
    {
        return false;
    }
    matches!(
        p.extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "mp4"
            | "mkv"
            | "m4v"
            | "mov"
            | "avi"
            | "webm"
            | "ogv"
            | "mpg"
            | "mpeg"
            | "ts"
            | "wmv"
            | "m2ts"
    )
}
fn pattern(cell: &'static OnceLock<Regex>, s: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(s).unwrap())
}
fn identify(path: &str, id: String, bytes: u64) -> Movie {
    static YEAR: OnceLock<Regex> = OnceLock::new();
    static PART: OnceLock<Regex> = OnceLock::new();
    static END: OnceLock<Regex> = OnceLock::new();
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static HEIGHT: OnceLock<Regex> = OnceLock::new();
    let p = Path::new(path);
    let stem = p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(['.', '_'], " ");
    let raw = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    let year_re = pattern(&YEAR, r"\b(?:19[0-9]{2}|20[0-3][0-9])\b");
    let year = year_re.find_iter(&raw).last();
    let part = pattern(
        &PART,
        r"(?i)\b(?:s\d{1,2}\s*e\d{1,3}|(?:folge|teil|episode)\s*\d{1,3})\b",
    )
    .find(&raw);
    let suffix=pattern(&END,r"(?i)(?:\s+-\s+Spielfilm\b|\s+\[[^\]]{6,}\]$|\b(?:2160p|1080[pi]|720p|480p|4k|BluRay|HDTV|HDRip|WEB[- ]?(?:Rip|DL)|DVDRip|x26[45]|HEVC|BDRip|XviD)\b)").find(&raw);
    let mut end = suffix.map_or(raw.len(), |m| m.start());
    if let Some(y) = year {
        if y.start() > 0 {
            end = end.min(y.start());
        }
    }
    let base = raw[..end].trim_matches([' ', '-', '[', '(', ')', ']']);
    let base = pattern(
        &PREFIX,
        r"(?i)^(?:Spielfilm-|[0-9]{1,3} - |(?:19|20)\d{2} )",
    )
    .replace(base, "");
    let title = if base.is_empty() {
        raw.clone()
    } else {
        base.to_string()
    };
    let height = pattern(&HEIGHT, r"(?i)\b(2160|1080|720|480)[pi]\b")
        .captures(&raw)
        .and_then(|c| c[1].parse().ok())
        .unwrap_or(0);
    let low = path.to_lowercase();
    let group = if low.contains("documentar") || low.contains("/doku") {
        "Dokus"
    } else if low.contains("krimi") {
        "Krimis"
    } else if part.is_some_and(|v| !v.as_str().to_lowercase().starts_with("teil"))
        || low.contains("staffel ")
    {
        "Serien"
    } else if low.contains("/bonus") || low.contains("/extras/") {
        "Extras"
    } else {
        "Filme"
    };
    Movie {
        path: path.to_owned(),
        id,
        title,
        group: group.into(),
        year: year.map_or("", |m| m.as_str()).into(),
        format: p
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase(),
        seconds: 0,
        height,
        bytes,
        episode: part.map_or("", |m| m.as_str()).to_owned(),
        summary: String::new(),
        info: None,
    }
}
fn key(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn tool(name: &str) -> Res<Command> {
    for parent in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/Applications/MEGAcmd.app/Contents/MacOS",
        "/usr/bin",
    ] {
        let file = Path::new(parent).join(name);
        if file.is_file() {
            let mut c = Command::new(file);
            c.stdin(Stdio::null()).stderr(Stdio::null());
            return Ok(c);
        }
    }
    Err(format!("{name} ist auf diesem Mac nicht verfügbar."))
}
fn output(cmd: &mut Command, timeout: u64) -> Res<Vec<u8>> {
    use std::io::Read;
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "Werkzeug konnte nicht starten.")?;
    let out = child.stdout.take().unwrap();
    let limit = 32 * 1024 * 1024;
    let reader = thread::spawn(move || {
        let mut data = vec![];
        out.take(limit + 1).read_to_end(&mut data).map(|_| data)
    });
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let data = reader
                .join()
                .map_err(|_| "Lesefehler")?
                .map_err(|_| "Lesefehler")?;
            if !status.success() || data.len() as u64 > limit {
                return Err("Quelle nicht lesbar. Bitte Pfad und Anmeldung prüfen.".into());
            }
            return Ok(data);
        }
        if start.elapsed() > Duration::from_secs(timeout) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Zeitüberschreitung beim Lesen der Quelle.".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}
fn probe(m: &mut Movie, root: &Path) {
    let file = Path::new(&m.path);
    if file.starts_with(catalog::home().join("Library/CloudStorage"))
        || file.starts_with(catalog::home().join("MEGA"))
    {
        return;
    }
    let fields = "format=duration:format_tags=title,description,synopsis,genre:stream=height";
    if let Ok(mut cmd) = tool("ffprobe") {
        if let Ok(raw) = output(
            cmd.args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-select_streams",
                "v:0",
                "-show_entries",
                fields,
                "-of",
                "json",
                "-i",
                &m.path,
            ]),
            10,
        ) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw) {
                m.seconds = v["format"]["duration"]
                    .as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.)
                    .round() as u32;
                m.height = v["streams"][0]["height"]
                    .as_u64()
                    .unwrap_or(m.height as u64) as u32;
                let tags = &v["format"]["tags"];
                m.summary = ["genre", "synopsis", "description"]
                    .iter()
                    .filter_map(|k| tags[*k].as_str())
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" · ")
                    .chars()
                    .take(600)
                    .collect();
                if let Some(name) = tags["title"].as_str().filter(|s| {
                    s.len() < 120
                        && s.len() > 2
                        && !s.contains("://")
                        && !s.contains("1080p")
                        && !s.contains("www.")
                }) {
                    if name.to_lowercase().contains(&m.title.to_lowercase())
                        && name.len() <= m.title.len() + 16
                    {
                        m.title = name.to_string();
                    }
                }
            }
        }
    }
    let image = root.join(format!("{}.jpg", key(&m.path)));
    if !image.exists() {
        if let Ok(mut cmd) = tool("ffmpeg") {
            let pos = (m.seconds / 5).min(180).to_string();
            if let Ok(data) = output(
                cmd.args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-ss",
                    &pos,
                    "-i",
                    &m.path,
                    "-an",
                    "-sn",
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=480:-2",
                    "-c:v",
                    "mjpeg",
                    "-f",
                    "image2pipe",
                    "pipe:1",
                ]),
                12,
            ) {
                if data.starts_with(&[255, 216]) {
                    let _ = fs::write(image, data);
                }
            }
        }
    }
}
fn walk(root: &Path, items: &mut Vec<Movie>, depth: u8) -> Res<()> {
    if depth > 32 || items.len() > 100_000 {
        return Err("Bitte einen kleineren Unterordner wählen.".into());
    }
    for item in fs::read_dir(root)
        .map_err(|_| "Ordner nicht erreichbar. Laufwerk verbinden und erneut versuchen.")?
    {
        let entry = item.map_err(|_| "Ordner nicht vollständig lesbar.")?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let ty = entry.file_type().map_err(|_| "Dateityp nicht lesbar.")?;
        if ty.is_dir() {
            walk(&path, items, depth + 1)?;
        } else if ty.is_file() {
            if let Some(s) = path.to_str().filter(|s| video(s)) {
                let size = entry
                    .metadata()
                    .map_err(|_| "Dateigröße nicht lesbar.")?
                    .len();
                if size > 0 {
                    items.push(identify(s, String::new(), size));
                }
            }
        }
    }
    Ok(())
}
fn valid_id(v: &str) -> bool {
    (6..=32).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn mega_list(s: &str, folder: &str) -> Vec<Movie> {
    s.lines()
        .filter_map(|line| {
            let (path, id) = line.strip_suffix('>')?.rsplit_once(" <H:")?;
            (valid_id(id) && video(path) && Path::new(path).starts_with(folder))
                .then(|| identify(path, id.to_owned(), 0))
        })
        .collect()
}
fn mega_sizes(list: &str) -> HashMap<&str, u64> {
    list.lines()
        .filter_map(|row| {
            let mut cols = row.split_whitespace();
            if !cols.next()?.starts_with('-') {
                return None;
            }
            let size = cols.nth(1)?.parse().ok()?;
            let handle = cols.nth(2)?.strip_prefix("H:")?;
            valid_id(handle).then_some((handle, size))
        })
        .collect()
}

fn drive_path(root: &str) -> Res<()> {
    let (remote, path) = root
        .split_once(':')
        .ok_or("Bitte einen Google-Drive-Ordner wählen.")?;
    if remote.is_empty()
        || remote.starts_with('-')
        || !remote
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_- ".contains(&c))
        || path.contains(':')
        || path.split('/').any(|c| c == "..")
    {
        return Err("Ungültiger Drive-Pfad.".into());
    }
    let data = output(tool("rclone")?.args(["listremotes", "--long"]), 10)?;
    if !String::from_utf8_lossy(&data).lines().any(|s| {
        s.split_once(':')
            .is_some_and(|(n, k)| n == remote && k.trim() == "drive")
    }) {
        return Err("Kein passender Google-Drive-Zugang in rclone. Alternativ den Ordner über den Finder wählen.".into());
    }
    Ok(())
}
fn scan(source: &Source) -> Res<Vec<Movie>> {
    let mut all = vec![];
    match source {
        Source::Folder(folder) => {
            if !folder.is_absolute() || folder.parent().is_none() {
                return Err("Bitte einen Filmordner auswählen.".into());
            }
            walk(folder, &mut all, 0)?;
        }
        Source::Mega(folder) => {
            if !folder.starts_with('/')
                || folder.contains(['*', '?', '\n'])
                || folder.split('/').any(|v| v == "..")
            {
                return Err("Bitte einen absoluten MEGA-Ordner angeben.".into());
            }
            let raw = output(
                tool("mega-find")?.args([folder, "--type=f", "--show-handles"]),
                180,
            )?;
            all = mega_list(
                std::str::from_utf8(&raw).map_err(|_| "MEGA-Antwort nicht lesbar.")?,
                folder,
            );
            if let Ok(info) = output(
                tool("mega-ls")?.args(["-lR", "--show-handles", folder]),
                180,
            ) {
                let listing = String::from_utf8_lossy(&info);
                let sizes = mega_sizes(&listing);
                for item in &mut all {
                    item.bytes = sizes.get(item.id.as_str()).copied().unwrap_or(0);
                }
            }
        }
        Source::Drive(folder) => {
            drive_path(folder)?;
            let data = output(
                tool("rclone")?.args([
                    "lsjson",
                    "--files-only",
                    "--recursive",
                    "--fast-list",
                    "--drive-skip-shortcuts",
                    "--include",
                    "*.{mp4,mkv,avi,m4v,mov,ts,webm,ogv,wmv,mpg,mpeg,m2ts}",
                    "--ignore-case",
                    folder,
                ]),
                600,
            )?;
            #[derive(Deserialize)]
            struct Entry {
                #[serde(rename = "Path")]
                path: String,
                #[serde(rename = "Size")]
                size: i64,
            }
            for f in serde_json::from_slice::<Vec<Entry>>(&data)
                .map_err(|_| "Drive-Liste nicht lesbar.")?
            {
                if video(&f.path) && !f.path.starts_with('/') && !f.path.contains(':') && f.size > 0
                {
                    let path = if folder.ends_with(':') {
                        format!("{folder}{}", f.path)
                    } else {
                        format!("{}/{}", folder.trim_end_matches('/'), f.path)
                    };
                    all.push(identify(&path, String::new(), f.size as u64));
                }
            }
        }
    }
    all.sort_by_cached_key(|m| (m.title.to_lowercase(), m.year.clone(), m.path.clone()));
    all.dedup_by(|a, b| a.path == b.path);
    Ok(all)
}

fn storage() -> PathBuf {
    catalog::storage_dir().join("Personal")
}
fn prepare(root: &Path) -> Res<()> {
    let mut opts = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        opts.mode(0o700);
    }
    opts.recursive(true)
        .create(root)
        .map_err(|_| "Privater Ordner nicht verfügbar.".to_owned())
}
impl Library {
    fn read(root: &Path) -> Res<Self> {
        match fs::read(root.join("index.json")) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|_| "Der Index ist nicht lesbar. Er wurde nicht überschrieben.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err("Kein Zugriff auf den privaten Index.".into()),
        }
    }
    fn write(&self, root: &Path) -> Res<()> {
        prepare(root)?;
        let bytes = serde_json::to_vec(self).map_err(|_| "Fehler beim Speichern.")?;
        let tmp = root.join(format!("{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&tmp, bytes)
            .and_then(|_| fs::rename(tmp, root.join("index.json")))
            .map_err(|_| "Index konnte nicht gespeichert werden.".into())
    }
    fn rescan(&mut self, source: Source, root: &Path) -> Res<usize> {
        let mut movies = scan(&source)?;
        prepare(root)?;
        let old = self.sources.iter_mut().find(|(s, _)| s == &source);
        if movies.is_empty() {
            return Err("Keine Videos gefunden. Vorhandene Einträge bleiben erhalten.".into());
        }
        if let Source::Folder(_) = source {
            let previous: HashMap<_, _> = old
                .as_ref()
                .into_iter()
                .flat_map(|(_, v)| v.iter())
                .map(|m| (m.path.as_str(), m))
                .collect();
            for m in &mut movies {
                if let Some(prev) = previous
                    .get(m.path.as_str())
                    .filter(|v| v.bytes == m.bytes && v.seconds > 0)
                {
                    *m = (*prev).clone()
                } else {
                    probe(m, root);
                }
            }
        }
        let count = movies.len();
        if let Some((_, entries)) = old {
            *entries = movies;
        } else {
            self.sources.push((source, movies));
        }
        self.write(root)?;
        Ok(count)
    }
}
pub fn index(kind: &str, path: &str) -> Res<usize> {
    let s = match kind {
        "local" => Source::Folder(path.into()),
        "mega" => Source::Mega(path.into()),
        "drive" => Source::Drive(path.into()),
        _ => return Err("Unbekannte Quelle".into()),
    };
    let root = storage();
    Library::read(&root)?.rescan(s, &root)
}

fn check_space(free: u64, bytes: u64) -> Res<()> {
    if bytes == 0 {
        return Err("Dateigröße unbekannt. Bitte die Quelle neu einlesen.".into());
    }
    if free.saturating_sub(2 * 1024 * 1024 * 1024) < bytes {
        return Err(format!(
            "Zu wenig Platz. Für diese Datei ({}) müssen zusätzlich 2 GB auf dem Mac frei bleiben.",
            crate::downloads::format_bytes(bytes)
        ));
    }
    Ok(())
}
fn local_file(source: &Source, m: &Movie) -> Res<PathBuf> {
    if let Source::Folder(root) = source {
        let path = PathBuf::from(&m.path);
        if !video(&m.path)
            || !path.starts_with(root)
            || !path.is_file()
            || path.is_symlink()
            || !path
                .canonicalize()
                .is_ok_and(|file| root.canonicalize().is_ok_and(|base| file.starts_with(base)))
        {
            return Err("Datei nicht verfügbar. Bitte Laufwerk verbinden.".into());
        }
        return Ok(path);
    }
    if !video(&m.path) {
        return Err("Kein Video.".into());
    }
    let id = key(&format!("{}:{}", m.path, m.id));
    let folder = catalog::home().join("Movies/MyMediathek").join(&id[..16]);
    prepare(&folder)?;
    let leaf = Path::new(&m.path).file_name().ok_or("Dateiname fehlt.")?;
    let file = folder.join(leaf);
    if !file.is_file() {
        let disk = output(
            Command::new("/bin/df")
                .arg("-Pk")
                .arg(&folder)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
            8,
        )?;
        let blocks = String::from_utf8_lossy(&disk)
            .lines()
            .nth(1)
            .and_then(|line| line.split_whitespace().nth(3))
            .and_then(|n| n.parse::<u64>().ok())
            .ok_or("Freier Speicher konnte nicht ermittelt werden.")?;
        check_space(blocks.saturating_mul(1024), m.bytes)?;
        let staging = folder.join(uuid::Uuid::new_v4().to_string());
        prepare(&staging)?;
        match source {
            Source::Mega(_) if valid_id(&m.id) => {
                output(
                    tool("mega-get")?.arg(format!("H:{}", m.id)).arg(&staging),
                    7200,
                )?;
            }
            Source::Drive(root) if m.path.starts_with(root) => {
                drive_path(root)?;
                output(
                    tool("rclone")?
                        .args(["copyto", "--retries", "1", &m.path])
                        .arg(staging.join(leaf)),
                    7200,
                )?;
            }
            _ => return Err("Quelle nicht verfügbar.".into()),
        }
        let tmp = staging.join(leaf);
        if !tmp.is_file()
            || tmp.is_symlink()
            || !tmp.metadata().is_ok_and(|info| info.len() == m.bytes)
        {
            return Err("Die Übertragung ist unvollständig.".into());
        }
        fs::rename(tmp, &file).map_err(|_| "Lokale Kopie konnte nicht gespeichert werden.")?;
    }
    if file.is_symlink() || !file.is_file() {
        return Err("Datei nicht verfügbar.".into());
    }
    Ok(file)
}
enum Update {
    Queue(queue::Queue, String),
    Index(Library, String),
    Ready(PathBuf, Movie, bool),
    Candidates(String, Vec<filmdata::Info>),
    Matched(filmdata::Database, String),
    Research(String, filmdata::Info),
    Cancel,
}
#[derive(Default)]
pub struct State {
    queue: queue::Queue,
    library: Library,
    matches: matching::Matches,
    loaded: bool,
    worker: Option<mpsc::Receiver<Res<Update>>>,
    message: String,
    search: String,
    source: Option<usize>,
    group: String,
    chosen: Option<(usize, usize)>,
    flat: bool,
    folder: Option<(String, String)>,
    outer_limit: usize,
    manage: bool,
    mega: String,
    drive: String,
    limit: usize,
    images: HashMap<String, egui::TextureHandle>,
    newest: bool,
}
impl State {
    fn start(
        &mut self,
        ctx: &egui::Context,
        what: &str,
        job: impl FnOnce() -> Res<Update> + Send + 'static,
    ) {
        if self.worker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.message = what.into();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }
    fn scan(&mut self, ctx: &egui::Context, source: Option<Source>) {
        self.start(ctx, "Filme werden erfasst …", move || {
            let s = if let Some(s) = source {
                s
            } else {
                let Some(p) = crate::ui::settings::pick_movie_folder() else {
                    return Ok(Update::Cancel);
                };
                Source::Folder(p.into())
            };
            let root = storage();
            let mut lib = Library::read(&root)?;
            let count = lib.rescan(s, &root)?;
            Ok(Update::Index(
                lib,
                format!("{count} Videos in dieser Quelle erfasst."),
            ))
        })
    }
    fn demo(&mut self) {
        self.loaded = true;
        self.limit = 48;
        let films = [
            "Fernweh (2025) 1080p.mp4",
            "Zeit.am.Meer.2021.mkv",
            "Unterwegs.S01E02.2023.720p.mp4",
            "Berglicht_1989.avi",
            "Im Norden (2020).mov",
            "Inseln.2019.mp4",
        ];
        for (i, s) in [
            Source::Folder("/Volumes/Karte/Movies".into()),
            Source::Mega("/Movies".into()),
            Source::Drive("drive:Filme".into()),
        ]
        .into_iter()
        .enumerate()
        {
            self.library.sources.push((
                s,
                films[i * 2..i * 2 + 2]
                    .iter()
                    .map(|x| identify(x, String::new(), 0))
                    .collect(),
            ));
        }
    }
}
impl App {
    pub fn personal_update(&mut self, ctx: &egui::Context) {
        let state = &mut self.personal;
        let Some(rx) = state.worker.as_ref() else {
            return;
        };
        let change = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(400));
                return;
            }
            Err(_) => Err("Vorgang unterbrochen.".into()),
            Ok(change) => change,
        };
        state.worker = None;
        state.matches.progress = None;
        state.message.clear();
        match change {
            Ok(Update::Cancel) => {}
            Ok(Update::Queue(q, msg)) => {
                state.queue = q;
                state.message = msg;
                state.matches.current.clear();
            }
            Ok(Update::Research(id, info)) => {
                if state.matches.current == id {
                    state.matches.draft = Some((id, info));
                }
                state.message = "AI-Vorschlag bereit. Öffne den Film zur Prüfung.".into();
            }
            Ok(Update::Candidates(id, items)) => {
                if id == state.matches.current {
                    state.matches.notice = if items.is_empty() {
                        "Keine Treffer. Versuche den Originaltitel oder ändere den Suchbegriff."
                            .into()
                    } else {
                        String::new()
                    };
                    state.matches.hits = items;
                }
            }
            Ok(Update::Matched(db, msg)) => {
                state.message = msg;
                state.matches.preview = None;
                state.matches.hits.clear();
                state.matches.notice.clear();
                state.matches.edit = false;
                state.queue.applied(&db);
                state.apply_data(db);
            }
            Err(e) => state.message = e,
            Ok(Update::Index(lib, msg)) => {
                state.library = lib;
                state.matches.preview = None;
                state.load_data();
                state.message = msg;
                state.chosen = None;
                state.folder = None;
                state.source = None;
                state.images.clear();
                state.group.clear();
                state.search.clear();
                state.limit = 48;
            }
            Ok(Update::Ready(f, m, external)) => {
                if self.page != Page::Personal || self.playing_film().is_some() {
                    self.personal.message = "Datei ist lokal verfügbar.".into();
                    return;
                }
                if external {
                    #[cfg(target_os = "macos")]
                    {
                        let mut cmd = Command::new("/usr/bin/open");
                        if Path::new("/Applications/VLC.app").exists() {
                            cmd.args(["-a", "VLC"]);
                        }
                        if !cmd.arg(&f).status().is_ok_and(|s| s.success()) {
                            self.personal.message = "Kein passender Player gefunden.".into();
                        }
                    }
                } else {
                    let mut film = Film {
                        title: m.title,
                        topic: m.group.into(),
                        channel: "Eigene Filme".into(),
                        url: f.to_string_lossy().into_owned(),
                        seconds: m.seconds,
                        date: m.year,
                        ..Film::default()
                    };
                    film.prepare();
                    self.play(&film);
                }
            }
        }
    }
    pub fn personal_page(&mut self, ui: &mut Ui, p: &Palette) {
        let st = &mut self.personal;
        if !st.loaded {
            st.loaded = true;
            st.limit = 48;
            st.mega = "/Movies".into();
            st.drive = "gdrive:Filme".into();
            if self.shot.is_some() {
                st.demo();
                if let Ok(mode) = std::env::var("MYMEDIATHEK_SHOT_GROUPS") {
                    let series = std::env::var("MYMEDIATHEK_SHOT_SERIES")
                        .unwrap_or_else(|_| "Die Reise".into());
                    for n in 1..=8 {
                        st.library.sources[1].1.push(identify(
                            &format!("/Movies/Beispiel/{series} S01E{n:02}.mp4"),
                            String::new(),
                            0,
                        ));
                    }
                    if std::env::var_os("MYMEDIATHEK_SHOT_SERIES").is_some() {
                        if let Ok(dir) = std::env::var("MYMEDIATHEK_SHOT_COLLECTION") {
                            for n in 1..=2 {
                                st.library.sources[1].1.push(identify(
                                    &format!("{dir}/Teil {n}.mp4"),
                                    String::new(),
                                    0,
                                ));
                            }
                        }
                        st.load_data();
                    }
                    if mode == "queue" {
                        st.begin_queue(false);
                        st.queue.demo_selection();
                    }
                    if mode == "ai" {
                        st.chosen = Some((0, 0));
                        st.library.sources[0].1[0] = identify("Beispiel.mp4", String::new(), 0);
                    }
                    if mode == "open" {
                        st.folder = Some((format!("1:serie:{}", series.to_lowercase()), series));
                    }
                }
                if std::env::var_os("MYMEDIATHEK_SHOT_MATCHES").is_some() {
                    st.demo_matches();
                }
                st.manage = std::env::var_os("MYMEDIATHEK_SHOT_SOURCES").is_some();
            } else {
                match Library::read(&storage()) {
                    Ok(lib) => {
                        st.library = lib;
                        st.load_data();
                    }
                    Err(e) => st.message = e,
                }
            }
        }
        let ctx = ui.ctx().clone();
        let idle = st.worker.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.label(text("Eigene Filme", 28., p.text).family(art::heading()));
            if st.chosen.is_none()
                && !st.library.sources.is_empty()
                && ui
                    .add_enabled_ui(idle, |ui| {
                        action(ui, p, "AI-Abgleich", st.queue.open).clicked()
                    })
                    .inner
            {
                if st.queue.open {
                    st.queue.open = false
                } else {
                    st.begin_queue(false)
                }
            }
            if st.chosen.is_none()
                && !st.library.sources.is_empty()
                && ui
                    .add_enabled_ui(idle, |ui| {
                        action(ui, p, "Filmdaten", st.matches.preview.is_some()).clicked()
                    })
                    .inner
            {
                st.manage = false;
                st.queue.open = false;
                st.toggle_batch();
            }
            if ui
                .add_enabled_ui(idle, |ui| action(ui, p, "Quellen", st.manage).clicked())
                .inner
            {
                st.queue.open = false;
                st.matches.preview = None;
                st.manage = !st.manage;
                st.chosen = None;
            }
            if !idle {
                ui.spinner();
            }
        });
        st.progress_ui(ui, p);
        if !st.message.is_empty() {
            ui.label(text(&st.message, 13., p.muted));
        }
        ui.add_space(8.);
        egui::ScrollArea::vertical().id_salt(("personal",st.queue.open,st.queue.tab,st.chosen,st.manage,st.matches.preview.is_some(),st.folder.clone(),st.flat)).show(ui,|ui|{
            if st.queue.open { st.queue_ui(ui,p);return; }
            if st.matches.preview.is_some() {
                st.preview_ui(ui,p);
                return;
            }
            if st.manage || st.library.sources.is_empty() {
                p.panel_frame(14).show(ui,|ui|{
                    ui.set_min_width(ui.available_width());
                    ui.label(text("Filmordner hinzufügen",18.,p.text).strong());
                    ui.label(text("Wähle einen Ordner auf dem Mac, einer SD-Karte, einem Laufwerk oder in Google Drive im Finder. Deine Dateien bleiben an ihrem Ort.",14.,p.muted));
                    ui.add_enabled_ui(idle,|ui|{
                        if action(ui,p,"Ordner wählen …",true).clicked(){st.scan(&ctx,None);}
                        ui.separator();
                        ui.label(text("Cloud-Zugänge auf diesem Mac",15.,p.text).strong());
                        ui.label(text("MEGA nutzt MEGAcmd, Google Drive eine vorhandene rclone-Verbindung. Nur Ordnerpfade eingeben. Keine Passwörter oder Freigabelinks.",13.,p.muted));
                        ui.horizontal_wrapped(|ui|{
                            ui.add(egui::TextEdit::singleline(&mut st.mega).desired_width(190.));
                            if action(ui,p,"MEGA hinzufügen",false).clicked(){st.scan(&ctx,Some(Source::Mega(st.mega.trim().to_owned())));}
                        });
                        ui.horizontal_wrapped(|ui|{
                            ui.add(egui::TextEdit::singleline(&mut st.drive).desired_width(190.));
                            if action(ui,p,"Drive hinzufügen",false).clicked(){st.scan(&ctx,Some(Source::Drive(st.drive.trim().to_owned())));}
                        });
                        for i in 0..st.library.sources.len(){
                            let src=st.library.sources[i].0.clone();
                            ui.separator();
                            ui.label(text(format!("{} · {} Videos",src.label(),st.library.sources[i].1.len()),14.,p.text));
                            ui.horizontal_wrapped(|ui|{
                                if action(ui,p,"Neu einlesen",false).clicked(){st.scan(&ctx,Some(src.clone()));}
                                if action(ui,p,"Aus Index nehmen",false).on_hover_text("Originaldateien bleiben erhalten").clicked(){
                                    st.start(&ctx,"Index wird gespeichert …",move||{
                                        let root=storage();let mut lib=Library::read(&root)?;
                                        lib.sources.retain(|(s,_)|s!=&src);lib.write(&root)?;
                                        Ok(Update::Index(lib,"Quelle aus dem Index entfernt.".into()))
                                    });
                                }
                            });
                        }
                    });
                });
                if st.library.sources.is_empty(){return;}
                ui.add_space(12.);
            }
            if let Some((i,j))=st.chosen{
                let src=st.library.sources[i].0.clone();
                let movie=st.library.sources[i].1[j].clone();
                if action(ui,p,if st.folder.is_some(){"‹  Zur Sammlung"}else{"‹  Alle eigenen Filme"},false).clicked(){st.chosen=None;}
                ui.add_space(10.);
                p.panel_frame(16).show(ui,|ui|{
                    ui.set_min_width(ui.available_width());
                    st.movie_header(ui,p,&movie);
                    ui.label(text(movie.info(),14.,p.muted));
                    ui.label(text(src.label(),14.,p.text));
                    if !movie.summary.is_empty() && movie.info.as_ref().is_none_or(|v|v.plot.is_empty()){ui.label(text(&movie.summary,14.,p.muted));}
                    let remote=!matches!(src,Source::Folder(_));
                    if remote{ui.label(text("Beim ersten Abspielen wird eine Kopie im Ordner „Filme/MyMediathek“ gespeichert. Das benötigt Speicherplatz und kann Übertragungsvolumen verbrauchen.",13.,p.muted));}
                    ui.add_enabled_ui(idle,|ui|{
                        ui.horizontal_wrapped(|ui|{
                            let native=matches!(movie.format.as_str(),"MP4"|"M4V"|"MOV");
                            let internal=native&&action(ui,p,if remote{"Laden & abspielen"}else{"Abspielen"},true).clicked();
                            let external=action(ui,p,if remote{"Laden & extern öffnen"}else{"Extern öffnen"},!native).clicked();
                            if internal||external{
                                let m=movie.clone();let s=src.clone();
                                st.start(&ctx,if remote{"Lokale Kopie wird vorbereitet …"}else{"Öffnen …"},move||{
                                    Ok(Update::Ready(local_file(&s,&m)?,m,external))
                                });
                            }
                        });
                    });
                    ui.collapsing("Dateiname und Pfad",|ui|{ui.label(&movie.path);});
                });
                ui.add_space(12.);
                st.match_ui(ui,p,&movie);
                return;
            }
            ui.horizontal_wrapped(|ui|{
                let w=(ui.available_width()-236.).max(145.);
                if action(ui,p,if st.flat{"Einzeln"}else{"Gruppiert"},!st.flat).on_hover_text("Zwischen Sammlungen und Einzelkacheln wechseln").clicked(){
                    st.flat=!st.flat;st.folder=None;st.limit=48;
                }
                if ui.add(egui::TextEdit::singleline(&mut st.search).hint_text("Titel, Jahr, Serie oder Dateiname").desired_width(w)).changed(){st.limit=48;}
                if action(ui,p,if st.newest{"Jahr ↓"}else{"Titel A–Z"},false).clicked(){st.newest=!st.newest;}
            });
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui|{
                if chip(ui,p,"Alle Quellen",st.source.is_none()).clicked(){st.source=None;st.limit=48;}
                for (i,(src,_)) in st.library.sources.iter().enumerate(){
                    if chip(ui,p,&src.label(),st.source==Some(i)).clicked(){st.source=Some(i);st.limit=48;}
                }
            });
            ui.add_space(5.);
            ui.horizontal_wrapped(|ui|for g in ["","Filme","Serien","Dokus","Krimis","Extras"]{
                if chip(ui,p,if g.is_empty(){"Alle"}else{g},st.group==g).clicked(){st.group=g.to_owned();st.limit=48;}
            });
            ui.horizontal_wrapped(|ui|{
                for (k,label) in ["Alle Einträge","Mit Filmdaten","Ohne Filmdaten"].iter().enumerate() {
                    if chip(ui,p,label,st.matches.mode==k).clicked(){st.matches.mode=k;st.limit=48;}
                }
            });
            if let Some((folder_id,name))=st.folder.clone(){
                ui.horizontal_wrapped(|ui|{
                    if action(ui,p,"‹  Alle",false).clicked(){st.folder=None;st.limit=st.outer_limit.max(48);}
                    ui.label(text(name,20.,p.text).family(art::heading()));
                });
                if st.folder.is_some(){st.collection_header(ui,p,&folder_id);}
            }
            let q=st.search.to_lowercase();
            let mut list=vec![];
            for(i,(src,movies))in st.library.sources.iter().enumerate(){
                if st.source.is_some_and(|v|v!=i){continue;}
                for (j,m) in movies.iter().enumerate(){
                    if !st.matches_filter(m,&q){continue;}
                    let group=if st.flat {None} else {groups::folder(i,src,m)};
                    if let Some((id,_))=&st.folder {
                        if group.as_ref().is_none_or(|g|&g.0!=id){continue}
                    }
                    list.push((i,j,src,m,group));
                }
            }
            let total=list.len();
            let mut counts:HashMap<String,usize>=HashMap::new();
            if st.folder.is_none(){
                list.retain(|(_,_,_,_,group)|{
                    let Some((id,_))=group else{return true};
                    let count=counts.entry(id.clone()).or_default();
                    *count+=1;
                    *count==1
                });
            }
            let folder_info=|group:&Option<(String,String)>|group.as_ref().and_then(|(id,title)|counts.get(id).filter(|&&n|n>1).map(|&n|(title.clone(),n)));
            list.sort_by_cached_key(|(_,_,_,m,g)|(std::cmp::Reverse(if st.newest && st.folder.is_none(){m.year.as_str()}else{""}),groups::order(&folder_info(g).map_or_else(||m.title.clone(),|v|v.0))));
            ui.add_space(5.);
            let collections=counts.values().filter(|&&n|n>1).count();
            ui.label(text(match collections {0 if total==1=>"1 Video".into(),0=>format!("{total} Videos"),1=>format!("{total} Videos · 1 Sammlung"),_=>format!("{total} Videos · {collections} Sammlungen")},13.,p.muted));
            let gap=ui.spacing().item_spacing.x;
            let cols=((ui.available_width()+gap)/(180.+gap)).floor().max(1.) as usize;
            let width=((ui.available_width()-(cols-1)as f32*gap-2.)/cols as f32).floor();
            for row in list[..list.len().min(st.limit)].chunks(cols){
                ui.horizontal_top(|ui|for &(i,j,src,m,ref group) in row{
                    let (rect,response)=ui.allocate_exact_size(Vec2::new(width,width*0.56+73.),egui::Sense::click());
                    if let Some((name,n))=folder_info(group){
                        if response.clone().on_hover_text(format!("{name} öffnen")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){
                            st.folder=group.clone();st.outer_limit=st.limit;st.limit=48;st.manage=false;
                        }
                        let paint=ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                        paint.rect_filled(rect,7,p.panel);
                        let top=egui::Rect::from_min_size(rect.min,Vec2::new(width,width*0.56));
                        let info=group.as_ref().and_then(|g|st.matches.data.0.get(&queue::stable(src,&g.0)));
                        if let Some(tex)=info.and_then(|v|matching::texture(&mut st.images,&ctx,v)){
                            matching::paint_cover(&paint,top,&tex);
                            let badge=egui::Rect::from_min_size(top.min+Vec2::splat(6.),Vec2::new(60.,22.));
                            paint.rect_filled(badge,5,egui::Color32::from_black_alpha(200));
                            paint.text(badge.center(),egui::Align2::CENTER_CENTER,format!("{n} Teile"),egui::FontId::proportional(12.),egui::Color32::WHITE);
                        }else{
                            paint.rect_filled(top,6,p.accent_tint);
                        let c=top.center();
                        paint.rect_filled(egui::Rect::from_min_size(c-Vec2::new(32.,24.),Vec2::new(29.,14.)),4,p.accent_dark);
                        paint.rect_filled(egui::Rect::from_center_size(c,Vec2::new(64.,37.)),5,p.accent_dark);
                        paint.rect_filled(egui::Rect::from_center_size(c+Vec2::new(0.,5.),Vec2::new(68.,34.)),5,p.accent);
                        paint.text(c+Vec2::new(0.,5.),egui::Align2::CENTER_CENTER,n.to_string(),egui::FontId::proportional(17.),p.on_accent);
                        }
                        let mut caption=ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(top.left_bottom()+Vec2::new(9.,6.),rect.max-Vec2::splat(6.))).layout(egui::Layout::top_down(egui::Align::Min)));
                        program_text(&mut caption,&name,15.,p.text,2,art::heading());
                        program_text(&mut caption,&format!("{} · {n} Videos",src.badge()),12.,p.muted,1,egui::FontFamily::Proportional);
                        paint.rect_stroke(rect,7,egui::Stroke::new(1.,if response.hovered(){p.accent}else{p.line}),egui::StrokeKind::Inside);
                        continue;
                    }
                    if response.clone().on_hover_text(&m.title).on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){st.chosen=Some((i,j));st.manage=false;}
                    if !ui.is_rect_visible(rect){continue;}
                    let paint=ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    paint.rect_filled(rect,7,p.panel);
                    let image=egui::Rect::from_min_size(rect.min,Vec2::new(width,width*0.56));
                    if matches!(src,Source::Folder(_))&&!st.images.contains_key(&m.path)&&self.shot.is_none(){
                        if let Ok(raw)=fs::read(storage().join(format!("{}.jpg",key(&m.path)))){
                            if let Ok(img)=image::load_from_memory(&raw){
                                let buf=img.to_rgba8();
                                let c=egui::ColorImage::from_rgba_unmultiplied([buf.width()as usize,buf.height()as usize],&buf);
                                st.images.insert(m.path.clone(),ctx.load_texture(key(&m.path),c,egui::TextureOptions::LINEAR));
                            }
                        }
                    }
                    let cover=m.info.as_ref().and_then(|v|matching::texture(&mut st.images,&ctx,v));
                    if let Some(tex)=cover{
                        matching::paint_cover(&paint,image,&tex);
                    }else if let Some(tex)=st.images.get(&m.path){crate::preview::paint(&paint,image,tex);}
                    else{art::channel_cover(&paint,image,&m.title,&m.group);}
                    let badge=egui::Rect::from_min_size(image.min+Vec2::splat(7.),Vec2::new(60.,20.));
                    paint.rect_filled(badge,4,egui::Color32::from_black_alpha(175));
                    paint.text(badge.center(),egui::Align2::CENTER_CENTER,src.badge(),egui::FontId::proportional(12.),egui::Color32::WHITE);
                    if let Some(rating)=m.info.as_ref().and_then(|v|v.rating){
                        let r=egui::Rect::from_min_size(image.right_top()+Vec2::new(-70.,7.),Vec2::new(63.,20.));
                        paint.rect_filled(r,4,egui::Color32::from_black_alpha(218));
                        paint.text(r.center(),egui::Align2::CENTER_CENTER,matching::rating_text(rating),egui::FontId::proportional(12.),egui::Color32::from_rgb(255,218,115));
                    }
                    let mut caption=ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(image.left_bottom()+Vec2::new(9.,6.),rect.max-Vec2::splat(6.))).layout(egui::Layout::top_down(egui::Align::Min)));
                    {
                        let ui=&mut caption;
                        ui.set_clip_rect(ui.clip_rect().intersect(rect));
                        program_text(ui,&m.title,15.,p.text,2,art::heading());
                        program_text(ui,&m.compact(),12.,p.muted,1,egui::FontFamily::Proportional);
                    }
                    paint.rect_stroke(rect,7,egui::Stroke::new(1.,if response.hovered()||response.has_focus(){p.accent}else{p.line}),egui::StrokeKind::Inside);
                });
            }
            if st.limit<list.len() && action(ui,p,"Mehr anzeigen",false).clicked(){st.limit+=48;}
        });
    }
}
impl Movie {
    fn compact(&self) -> String {
        let mut parts = vec![];
        if !self.year.is_empty() {
            parts.push(self.year.clone());
        }
        if self.seconds > 0 {
            parts.push(format!("{} Min.", self.seconds.div_ceil(60)));
        }
        parts.push(self.format.clone());
        if self.height > 0 {
            parts.push(format!("{}p", self.height));
        }
        parts.join(" · ")
    }
    fn info(&self) -> String {
        let mut s = self.compact();
        if self.bytes > 0 {
            s.push_str(&format!(
                " · {}",
                crate::downloads::format_bytes(self.bytes)
            ));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_names_and_skip_hidden_files() {
        assert!(video("/Volumes/Karte/Movies/Film.MKV"));
        for s in [
            "/Movies/._Film.avi",
            "/.hidden/test.mp4",
            "/Movies/../anderes.mp4",
            "/Movies/film.txt",
        ] {
            assert!(!video(s));
        }
        let m = identify(
            "/Movies/Sonnenweg.2019.1080p.WEB-DL.mkv",
            String::new(),
            1234,
        );
        assert_eq!((&*m.title, &*m.year, m.height), ("Sonnenweg", "2019", 1080));
        let m = identify("/Movies/Beispiel.S02E03.MP4", String::new(), 1);
        assert_eq!((&*m.group, &*m.episode), ("Serien", "S02E03"));
    }

    #[test]
    fn mega_only_accepts_valid_files_in_the_selected_folder() {
        let rows="/Movies/Fernweh.mp4 <H:valid_12>\n/Movies2/Doku.mp4 <H:more123>\n/Movies/._Film.MOV <H:abcd12>\n/Movies/Film.avi <H:bad/path>\n";
        let files = mega_list(rows, "/Movies");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].id, "valid_12");
    }

    #[test]
    fn sizes_are_matched_by_handle_and_large_transfers_are_blocked() {
        let sizes=mega_sizes("---- 1 420002 09Dec2026 22:11:03 H:aBCz-d12 A movie.mkv\nd--- - - 09Dec2026 21:00:00 H:abc12345 Folder");
        assert_eq!(sizes.len(), 1);
        assert_eq!(sizes["aBCz-d12"], 420002);
        assert!(check_space(3_000_000_000, 420002).is_ok());
        assert!(check_space(3_000_000_000, 1_000_000_000).is_err());
        assert!(check_space(3_000_000_000, 0).is_err());
    }

    #[test]
    fn disconnected_sources_preserve_saved_index() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let source = Source::Folder(root.join("disconnected"));
        let m = identify("Test.mp4", String::new(), 42);
        let mut library = Library {
            sources: vec![(source.clone(), vec![m])],
        };
        library.write(&root).unwrap();
        assert!(library.rescan(source, &root).is_err());
        assert_eq!(Library::read(&root).unwrap().sources[0].1[0].title, "Test");
        fs::remove_file(root.join("index.json")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

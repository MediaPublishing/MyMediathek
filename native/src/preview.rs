//! Thumbnail previews with persistent disk cache, bounded LIFO worker pool, and SSRF protection.

use crate::{catalog::Film, net};
use egui::{pos2, Color32, ColorImage, Context, Painter, Rect, TextureHandle, TextureOptions};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

const WORKER_COUNT: usize = 4;
const MAX_QUEUED_JOBS: usize = 24;
const MAX_TEXTURE_CACHE: usize = 400;
const MAX_DISK_CACHE_BYTES: u64 = 150 * 1024 * 1024;
const RETRY_AFTER: Duration = Duration::from_secs(90);

struct WorkQueue {
    jobs: VecDeque<Job>,
    shutdown: bool,
}

pub struct Previews {
    ffmpeg: Option<PathBuf>,
    cache_dir: Option<PathBuf>,
    demo: HashMap<usize, TextureHandle>,
    pending: HashSet<String>,
    images: HashMap<String, TextureHandle>,
    /// When a picture could not be loaded; it is tried again after a while.
    failed: HashMap<String, Instant>,
    order: VecDeque<String>,
    queue: Arc<(Mutex<WorkQueue>, Condvar)>,
    receiver: mpsc::Receiver<(String, Option<ColorImage>)>,
}

impl Drop for Previews {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.shutdown = true;
            q.jobs.clear();
        }
        cvar.notify_all();
    }
}

impl Previews {
    pub fn new(enabled: bool, storage: &Path) -> Self {
        let (sender, receiver) = mpsc::channel();
        let ffmpeg = if enabled {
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
        } else {
            None
        };
        let cache_dir = if enabled && !storage.as_os_str().is_empty() {
            let dir = storage.join("previews");
            if fs::create_dir_all(&dir).is_ok() {
                let prune_dir = dir.clone();
                thread::spawn(move || prune_disk_cache(&prune_dir, MAX_DISK_CACHE_BYTES));
                Some(dir)
            } else {
                None
            }
        } else {
            None
        };
        let queue = Arc::new((
            Mutex::new(WorkQueue {
                jobs: VecDeque::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        if enabled {
            for _ in 0..WORKER_COUNT {
                let queue = Arc::clone(&queue);
                let sender = sender.clone();
                thread::spawn(move || loop {
                    let job = {
                        let (lock, cvar) = &*queue;
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        while guard.jobs.is_empty() && !guard.shutdown {
                            guard = match cvar.wait(guard) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                        if guard.shutdown {
                            return;
                        }
                        // LIFO: most recently visible tiles on screen load first.
                        guard.jobs.pop_back()
                    };
                    if let Some(job) = job {
                        let key = job.key.clone();
                        let ctx = job.ctx.clone();
                        let picture = job.run();
                        let _ = sender.send((key, picture));
                        ctx.request_repaint();
                    }
                });
            }
        }

        Self {
            ffmpeg,
            cache_dir,
            demo: HashMap::new(),
            pending: HashSet::new(),
            images: HashMap::new(),
            failed: HashMap::new(),
            order: VecDeque::new(),
            queue,
            receiver,
        }
    }

    /// Whether still frames can be taken from videos (ffmpeg found).
    pub fn available(&self) -> bool {
        self.ffmpeg.is_some()
    }

    pub fn receive(&mut self, ctx: &Context) {
        while let Ok((url, image)) = self.receiver.try_recv() {
            self.pending.remove(&url);
            let Some(image) = image else {
                self.failed.insert(url, Instant::now());
                continue;
            };
            self.failed.remove(&url);
            let texture = ctx.load_texture("Sendungsvorschau", image, TextureOptions::LINEAR);
            self.order.push_back(url.clone());
            self.images.insert(url, texture);
            if self.order.len() > MAX_TEXTURE_CACHE {
                if let Some(oldest) = self.order.pop_front() {
                    self.images.remove(&oldest);
                }
            }
        }
    }

    pub fn get(&mut self, ctx: &Context, film: &Film) -> Option<&TextureHandle> {
        if let Some(index) = film
            .url
            .strip_prefix("demo:")
            .and_then(|id| id.parse::<usize>().ok())
        {
            if index < 12 && !self.demo.contains_key(&index) {
                let group_start = index / 6 * 6;
                let bytes: &[u8] = if group_start == 0 {
                    include_bytes!("../assets/demo-featured.png")
                } else {
                    include_bytes!("../assets/demo-more.png")
                };
                let atlas = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                    .ok()?
                    .into_rgba8();
                let (width, height) = (atlas.width() / 3, atlas.height() / 2);
                for tile in 0..6 {
                    let (x, y) = (tile as u32 % 3 * width, tile as u32 / 3 * height);
                    let crop = image::imageops::crop_imm(&atlas, x, y, width, height).to_image();
                    let picture = ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize],
                        crop.as_raw(),
                    );
                    self.demo.insert(
                        group_start + tile,
                        ctx.load_texture("Beispielmotiv", picture, TextureOptions::LINEAR),
                    );
                }
            }
            return self.demo.get(&index);
        }
        if film.url.starts_with("demo-yt:") {
            return None;
        }
        if let Some(id) = crate::youtube::video_id(&film.url) {
            let thumb = crate::youtube::thumb_url(id);
            let key = film.url.clone();
            return self.get_image_url(ctx, &key, &thumb);
        }
        if let Some(id) = film.url.strip_prefix("ia:") {
            let thumb = format!("https://archive.org/services/img/{id}");
            let key = film.url.clone();
            return self.get_image_url(ctx, &key, &thumb);
        }
        if self.images.contains_key(&film.url) {
            return self.images.get(&film.url);
        }
        if self
            .failed
            .get(&film.url)
            .is_some_and(|when| when.elapsed() < RETRY_AFTER)
        {
            return None;
        }
        if !self.pending.insert(film.url.clone()) {
            return None;
        }

        // Deduplicate candidate video URLs (quality(2) falls back to film.url when low is empty).
        let mut videos = Vec::with_capacity(2);
        let low = film.quality(2);
        if net::is_web(low) {
            videos.push(low.to_owned());
        }
        if net::is_web(&film.url) && videos.first().map(String::as_str) != Some(film.url.as_str()) {
            videos.push(film.url.clone());
        }

        let job = Job {
            key: film.url.clone(),
            ctx: ctx.clone(),
            cache_file: self
                .cache_dir
                .as_ref()
                .map(|dir| cache_path(dir, &film.url)),
            ffmpeg: self.ffmpeg.clone(),
            website: film.website.clone(),
            direct_image: None,
            videos,
            live: film.live(),
            seconds: film.seconds,
        };

        self.enqueue(job);
        None
    }

    /// Loads a direct remote thumbnail URL (e.g. from Internet Archive) through the same
    /// SSRF-safe worker pool and persistent disk cache.
    pub fn get_image_url(
        &mut self,
        ctx: &Context,
        key: &str,
        image_url: &str,
    ) -> Option<&TextureHandle> {
        if self.images.contains_key(key) {
            return self.images.get(key);
        }
        if !net::is_web(image_url) {
            return None;
        }
        if self
            .failed
            .get(key)
            .is_some_and(|when| when.elapsed() < RETRY_AFTER)
        {
            return None;
        }
        if !self.pending.insert(key.to_owned()) {
            return None;
        }
        let job = Job {
            key: key.to_owned(),
            ctx: ctx.clone(),
            cache_file: self.cache_dir.as_ref().map(|dir| cache_path(dir, key)),
            ffmpeg: None,
            website: String::new(),
            direct_image: Some(image_url.to_owned()),
            videos: Vec::new(),
            live: false,
            seconds: 0,
        };
        self.enqueue(job);
        None
    }

    fn enqueue(&mut self, job: Job) {
        let (lock, cvar) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            // Drop oldest off-screen queued jobs when scrolling rapidly.
            while q.jobs.len() >= MAX_QUEUED_JOBS {
                if let Some(dropped) = q.jobs.pop_front() {
                    self.pending.remove(&dropped.key);
                }
            }
            q.jobs.push_back(job);
            cvar.notify_one();
        }
    }
}

fn cache_path(dir: &Path, key: &str) -> PathBuf {
    let digest = Sha256::digest(key.as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{hex}.jpg"))
}

struct Job {
    key: String,
    ctx: Context,
    cache_file: Option<PathBuf>,
    ffmpeg: Option<PathBuf>,
    website: String,
    direct_image: Option<String>,
    videos: Vec<String>,
    live: bool,
    seconds: u32,
}

impl Job {
    fn run(self) -> Option<ColorImage> {
        // 0. Instant load from local disk cache.
        if let Some(path) = &self.cache_file {
            if let Ok(bytes) = fs::read(path) {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let rgba = img.into_rgba8();
                    return Some(ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        rgba.as_raw(),
                    ));
                }
            }
        }

        // 1. Direct thumbnail URL (e.g. Internet Archive), or broadcaster's page picture / frame.
        let image = if let Some(url) = &self.direct_image {
            self.picture(url)?
        } else {
            page_picture(&self.website)
                .and_then(|url| self.picture(&url))
                .or_else(|| self.video_frame())?
        };

        // Persist resized 512x288 JPEG to disk cache for instant reload across restarts.
        if let Some(path) = &self.cache_file {
            save_jpeg_cache(path, &image);
        }

        Some(ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ))
    }

    fn video_frame(&self) -> Option<image::RgbaImage> {
        let ffmpeg = self.ffmpeg.clone()?;
        if self.live {
            return None;
        }
        let timestamp = if self.seconds > 5 {
            (self.seconds / 8).clamp(1, 45)
        } else {
            0
        };
        for (attempt, video) in self.videos.iter().enumerate() {
            if net::validate_public_url(video, false).is_err() {
                continue;
            }
            let at = if attempt == 0 {
                timestamp
            } else {
                timestamp.min(5)
            };
            if let Some(frame) = extract(ffmpeg.clone(), video, Some(at)) {
                return Some(frame);
            }
        }
        None
    }

    fn picture(&self, url: &str) -> Option<image::RgbaImage> {
        let bytes =
            net::fetch_public_bytes(url, 4_000_000, Duration::from_secs(8), "MyMediathek/0.1")
                .ok()?;
        // Skip archive.org's generic "notfound.png" temple placeholder so cards show the styled cover instead.
        if bytes.len() == 2212 && url.contains("archive.org/") {
            let digest = Sha256::digest(&bytes);
            const ARCHIVE_NOTFOUND_SHA256: [u8; 32] = [
                0xb5, 0xef, 0x1d, 0x4b, 0xff, 0x2d, 0x0f, 0x05, 0x7b, 0x6b, 0x82, 0x39, 0xc0, 0x3c,
                0x08, 0xbf, 0xe4, 0x42, 0x06, 0xc7, 0xf5, 0xae, 0x92, 0xfe, 0x05, 0x86, 0x4f, 0x22,
                0xad, 0x3e, 0xb7, 0xb9,
            ];
            if digest.as_slice() == ARCHIVE_NOTFOUND_SHA256 {
                return None;
            }
        }
        if let Ok(img) = image::load_from_memory(&bytes) {
            return Some(cover(img.into_rgba8()));
        }
        let ffmpeg = self.ffmpeg.clone()?;
        net::validate_public_url(url, false).ok()?;
        extract(ffmpeg, url, None)
    }
}

fn save_jpeg_cache(path: &Path, rgba: &image::RgbaImage) {
    let rgb = image::DynamicImage::ImageRgba8(rgba.clone()).into_rgb8();
    let tmp = path.with_extension("jpg.tmp");
    if rgb.save_with_format(&tmp, image::ImageFormat::Jpeg).is_ok() {
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

/// Removes stray `.tmp` files and evicts oldest cached preview JPEGs once total size exceeds `max_bytes`.
fn prune_disk_cache(dir: &Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if path.extension().is_some_and(|ext| ext == "tmp") {
            let _ = fs::remove_file(&path);
            continue;
        }
        let len = meta.len();
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        total = total.saturating_add(len);
        files.push((modified, len, path));
    }
    if total <= max_bytes {
        return;
    }
    // Oldest files first.
    files.sort_unstable_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

/// Fit a picture to 512×288 (16:9), cropping the overflow.
fn cover(image: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = (image.width().max(1), image.height().max(1));
    let scale = (512. / w as f32).max(288. / h as f32);
    let (sw, sh) = (
        ((w as f32) * scale).ceil() as u32,
        ((h as f32) * scale).ceil() as u32,
    );
    let resized = image::imageops::resize(
        &image,
        sw.max(512),
        sh.max(288),
        image::imageops::FilterType::Triangle,
    );
    let (x, y) = ((resized.width() - 512) / 2, (resized.height() - 288) / 2);
    image::imageops::crop_imm(&resized, x, y, 512, 288).to_image()
}

/// The og:image (or twitter:image) address from a programme page (SSRF-safe).
fn page_picture(website: &str) -> Option<String> {
    if !net::is_web(website) {
        return None;
    }
    let html = net::fetch_public_bytes(
        website,
        3_000_000,
        Duration::from_secs(8),
        "Mozilla/5.0 (Macintosh) MyMediathek",
    )
    .ok()?;
    let html = String::from_utf8_lossy(&html);
    static PATTERNS: std::sync::OnceLock<[regex::Regex; 2]> = std::sync::OnceLock::new();
    let [before, after] = PATTERNS.get_or_init(|| {
        [
            regex::Regex::new(r#"(?is)<meta[^>]+(?:property|name)\s*=\s*["'](?:og:image|twitter:image)(?::url)?["'][^>]*content\s*=\s*["']([^"']+)["']"#).unwrap(),
            regex::Regex::new(r#"(?is)<meta[^>]+content\s*=\s*["']([^"']+)["'][^>]*(?:property|name)\s*=\s*["'](?:og:image|twitter:image)(?::url)?["']"#).unwrap(),
        ]
    });
    let found = before
        .captures(&html)
        .or_else(|| after.captures(&html))?
        .get(1)?
        .as_str()
        .replace("&amp;", "&");
    let found = if found.starts_with("//") {
        format!("https:{found}")
    } else {
        found
    };
    net::is_web(&found).then_some(found)
}

fn extract(ffmpeg: PathBuf, url: &str, timestamp: Option<u32>) -> Option<image::RgbaImage> {
    let mut command = Command::new(ffmpeg);
    command
        .args(["-nostdin", "-loglevel", "error", "-rw_timeout", "8000000"])
        .args(["-protocol_whitelist", "http,https,tcp,tls,crypto,httpproxy"]);
    if let Some(timestamp) = timestamp {
        command.args(["-ss", &timestamp.to_string()]);
    }
    let mut child = command
        .args(["-i", url])
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=512:288:force_original_aspect_ratio=increase,crop=512:288,setsar=1",
            "-c:v",
            "png",
            "-threads",
            "1",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(1024 * 1024).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let bytes = reader.join().ok()??;
    if !success {
        return None;
    }
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .ok()
        .map(|img| img.into_rgba8())
}

/// Computes cover-mode UV coordinates for drawing an image of `source_aspect` into a box of
/// `target_aspect`. `align_y` controls vertical framing when height is cropped: `0.0` aligns
/// to the top edge (preserving heads/faces), `0.5` centers vertically.
pub fn cover_uv(source_aspect: f32, target_aspect: f32, align_y: f32) -> Rect {
    let uv_width = (target_aspect / source_aspect).min(1.);
    let uv_height = (source_aspect / target_aspect).min(1.);
    let x0 = (1. - uv_width) * 0.5;
    let y0 = (1. - uv_height) * align_y.clamp(0., 1.);
    Rect::from_min_size(pos2(x0, y0), egui::vec2(uv_width, uv_height))
}

pub fn paint(painter: &Painter, rect: Rect, image: &TextureHandle) {
    // Top-biased cover crop so heads and faces near the top of video stills are not cut off.
    paint_aligned(painter, rect, image, 0.16);
}

pub fn paint_aligned(painter: &Painter, rect: Rect, image: &TextureHandle, align_y: f32) {
    let uv = cover_uv(image.aspect_ratio(), rect.aspect_ratio(), align_y);
    painter.image(image.id(), rect, uv, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_uv_top_alignment_preserves_top_of_frame() {
        // 16:9 still inside a wide 2.4:1 hero slot: crops height, keeping the top near y=0.
        let uv = cover_uv(16. / 9., 2.4, 0.10);
        assert!(uv.top() < 0.04, "top of frame should remain visible: {uv:?}");
        assert!(uv.bottom() < 0.85, "excess crop should come from the bottom: {uv:?}");
        assert!((uv.width() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn disk_cache_prunes_oldest_and_tmp_files() {
        let dir = std::env::temp_dir().join(format!(
            "mymediathek-preview-cache-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("stray.jpg.tmp"), vec![0u8; 100]).unwrap();
        fs::write(dir.join("a.jpg"), vec![1u8; 60]).unwrap();
        thread::sleep(Duration::from_millis(15));
        fs::write(dir.join("b.jpg"), vec![2u8; 60]).unwrap();
        thread::sleep(Duration::from_millis(15));
        fs::write(dir.join("c.jpg"), vec![3u8; 60]).unwrap();

        prune_disk_cache(&dir, 120);
        assert!(!dir.join("stray.jpg.tmp").exists());
        assert!(!dir.join("a.jpg").exists());
        assert!(dir.join("b.jpg").exists());
        assert!(dir.join("c.jpg").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}

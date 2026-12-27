use crate::net;
use serde::{
    de::{MapAccess, Visitor},
    Deserialize, Serialize,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const CATALOG_URL: &str = "https://liste.mediathekview.de/Filmliste-akt.xz";

/// Precomputed boolean attributes for O(1), zero-allocation filtering over 700k+ films.
#[derive(Clone, Copy, Default)]
pub struct FilmFlags(u8);

impl FilmFlags {
    const HD: u8 = 1 << 0;
    const SUBTITLES: u8 = 1 << 1;
    const LIVE: u8 = 1 << 2;
    const TRAILER: u8 = 1 << 3;
    const AUDIO_DESC: u8 = 1 << 4;
    const SIGN_LANG: u8 = 1 << 5;
    const HAS_GEO: u8 = 1 << 6;

    #[inline]
    fn has(self, bit: u8) -> bool {
        (self.0 & bit) != 0
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Film {
    pub channel: Arc<str>,
    pub topic: Arc<str>,
    pub title: String,
    pub date: String,
    pub time: String,
    pub seconds: u32,
    pub description: String,
    pub url: String,
    pub low: String,
    pub hd: String,
    pub website: String,
    pub subtitle: String,
    pub timestamp: i64,
    pub geo: String,
    pub size: String,
    #[serde(skip)]
    pub index: String,
    #[serde(skip)]
    pub(crate) topic_span: (u32, u32),
    #[serde(skip)]
    pub(crate) title_span: (u32, u32),
    #[serde(skip)]
    pub flags: FilmFlags,
}

impl Film {
    /// Returns a display-ready copy for archived bookmarks that lack title/channel metadata
    /// (for example URL-only entries imported from older MediathekView `bookmarks.json` files).
    pub fn archived_display(&self) -> Self {
        let mut out = self.clone();
        if out.channel.trim().is_empty() {
            out.channel = Arc::from(infer_channel_from_url(&out.url));
        }
        if out.title.trim().is_empty() {
            out.title = infer_title_from_url(&out.url);
        }
        out
    }

    pub fn prepare(&mut self) {
        let ch = self.channel.to_lowercase();
        let tp = self.topic.to_lowercase();
        let ti = self.title.to_lowercase();
        let desc = self.description.to_lowercase();

        self.index.clear();
        self.index
            .reserve(ch.len() + tp.len() + ti.len() + desc.len() + 3);
        self.index.push_str(&ch);
        self.index.push(' ');
        let tp_start = self.index.len() as u32;
        self.index.push_str(&tp);
        let tp_end = self.index.len() as u32;
        self.index.push(' ');
        let ti_start = self.index.len() as u32;
        self.index.push_str(&ti);
        let ti_end = self.index.len() as u32;
        self.index.push(' ');
        self.index.push_str(&desc);
        self.topic_span = (tp_start, tp_end);
        self.title_span = (ti_start, ti_end);

        let mut bits = 0u8;
        if !self.hd.is_empty() {
            bits |= FilmFlags::HD;
        }
        if !self.subtitle.is_empty() || self.title.contains("(mit Untertitel)") {
            bits |= FilmFlags::SUBTITLES;
        }
        if self.topic.as_ref() == "Livestream" {
            bits |= FilmFlags::LIVE;
        }
        if ["trailer", "teaser", "vorschau"]
            .iter()
            .any(|word| ti.contains(word) || tp.contains(word))
        {
            bits |= FilmFlags::TRAILER;
        }
        if [
            "Hörfassung",
            "Audiodeskription",
            "AD |",
            "Hörspiel",
            "Hörfilm",
            "mit gesprochenen Untertiteln",
        ]
        .iter()
        .any(|word| self.title.contains(word))
            || self.title.ends_with("(AD)")
        {
            bits |= FilmFlags::AUDIO_DESC;
        }
        if self.title.contains("Gebärden") {
            bits |= FilmFlags::SIGN_LANG;
        }
        if self.geo.is_empty() {
            if let Some(inferred) = infer_geo_from_url(&self.url) {
                self.geo = inferred.to_owned();
            }
        }
        if !self.geo.is_empty() {
            bits |= FilmFlags::HAS_GEO;
        }
        self.flags = FilmFlags(bits);
    }

    pub fn quality(&self, quality: usize) -> &str {
        match quality {
            1 if !self.hd.is_empty() => &self.hd,
            2 if !self.low.is_empty() => &self.low,
            _ => &self.url,
        }
    }

    #[inline]
    pub fn has_hd(&self) -> bool {
        self.flags.has(FilmFlags::HD)
    }

    #[inline]
    pub fn trailer(&self) -> bool {
        self.flags.has(FilmFlags::TRAILER)
    }

    #[inline]
    pub fn audio_description(&self) -> bool {
        self.flags.has(FilmFlags::AUDIO_DESC)
    }

    #[inline]
    pub fn sign_language(&self) -> bool {
        self.flags.has(FilmFlags::SIGN_LANG)
    }

    #[inline]
    pub fn live(&self) -> bool {
        self.flags.has(FilmFlags::LIVE)
    }

    #[inline]
    pub fn has_subtitles(&self) -> bool {
        self.flags.has(FilmFlags::SUBTITLES)
    }

    #[inline]
    pub fn has_geo(&self) -> bool {
        self.flags.has(FilmFlags::HAS_GEO)
    }

    /// True when the programme is playable from ISO-3166-1 alpha-2 `country` (e.g. "DE", "AT", "CH", "US").
    /// MediathekView encodes `geo` as hyphen-separated allowed regions (`DE`, `DE-AT-CH`, `DE-AT-CH-EU`, etc.).
    /// Empty `geo` means playable worldwide.
    pub fn available_in(&self, country: &str) -> bool {
        if self.geo.is_empty() || country.is_empty() {
            return true;
        }
        self.geo
            .split(['-', ',', ' ', '/'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .any(|allowed| {
                allowed.eq_ignore_ascii_case(country)
                    || (allowed.eq_ignore_ascii_case("EU") && is_eu_country(country))
            })
    }

    /// Zero-allocation slice of the lowercased topic inside `self.index`.
    #[inline]
    pub fn topic_lower(&self) -> &str {
        let (s, e) = (self.topic_span.0 as usize, self.topic_span.1 as usize);
        self.index.get(s..e).unwrap_or("")
    }

    /// Zero-allocation slice of the lowercased title inside `self.index`.
    #[inline]
    pub fn title_lower(&self) -> &str {
        let (s, e) = (self.title_span.0 as usize, self.title_span.1 as usize);
        self.index.get(s..e).unwrap_or("")
    }

    /// Zero-allocation subscription check against pre-lowercased topic needles.
    #[inline]
    pub fn matches_subscription_lower(&self, channel: &str, topic_lower: &str) -> bool {
        (channel.is_empty() || channel == self.channel.as_ref())
            && (self.topic_lower().contains(topic_lower)
                || self.title_lower().contains(topic_lower))
    }

    pub fn matches_subscription(&self, channel: &str, topic: &str) -> bool {
        self.matches_subscription_lower(channel, &topic.to_lowercase())
    }
}

pub fn is_web(s: &str) -> bool {
    net::is_web(s)
}

/// Returns true for ISO-3166-1 alpha-2 codes of the 27 EU member states.
pub fn is_eu_country(code: &str) -> bool {
    matches!(
        code.to_ascii_uppercase().as_str(),
        "AT" | "BE"
            | "BG"
            | "HR"
            | "CY"
            | "CZ"
            | "DK"
            | "EE"
            | "FI"
            | "FR"
            | "DE"
            | "GR"
            | "HU"
            | "IE"
            | "IT"
            | "LV"
            | "LT"
            | "LU"
            | "MT"
            | "NL"
            | "PL"
            | "PT"
            | "RO"
            | "SK"
            | "SI"
            | "ES"
            | "SE"
    )
}

/// Infers broadcaster geo-restrictions from well-known CDN URL path markers when
/// MediathekView's `geo` column is empty (covering 50k+ SR/SRF/ZDF/SWR/BR/KiKA/WDR/RBB streams).
fn infer_geo_from_url(url: &str) -> Option<&'static str> {
    if url.is_empty() {
        return None;
    }
    let low = url.to_ascii_lowercase();
    if low.contains("/world/")
        || low.contains("/none/")
        || low.contains("/int/")
        || low.contains("/weltweit/")
    {
        return None;
    }
    if low.contains("srf-vod-amd.akamaized.net/ch/")
        || low.contains("srf-vod-amd.akamaized.net/de-ch/")
    {
        return Some("CH");
    }
    if low.contains("/geode/")
        || low.contains("wdrmedien-a.akamaihd.net/medp/ondemand/de/")
        || low.contains("rbbmediapmdp-a.akamaihd.net/content/de/")
        || low.contains("akamaihd.net/de/")
        || low.contains("zdf.de/de/")
        || low.contains("daserste.de/de/")
    {
        return Some("DE");
    }
    if low.contains("akamaihd.net/dach/")
        || low.contains("zdf.de/dach/")
        || low.contains("/de-at-ch/")
    {
        return Some("DE-AT-CH");
    }
    if low.contains("akamaihd.net/eu/") || low.contains("zdf.de/eu/") {
        return Some("EU");
    }
    // Exact "/geo/" segment on German public broadcaster CDNs (avoids false hits like "/geo-tour").
    if low.contains("/geo/")
        && (low.contains("akamaihd.net")
            || low.contains("ard-mcdn.de")
            || low.contains("cdn-storage.br.de"))
    {
        return Some("DE");
    }
    None
}

fn infer_channel_from_url(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    for (needle, name) in [
        ("/3sat/", "3sat"),
        ("arte", "ARTE"),
        ("phoenix", "PHOENIX"),
        ("kika", "KiKA"),
        ("swr", "SWR"),
        ("wdr", "WDR"),
        ("ndr", "NDR"),
        ("mdr", "MDR"),
        ("rbb", "rbb"),
        ("br-online", "BR"),
        ("br.de", "BR"),
        ("/br/", "BR"),
        ("hr-online", "HR"),
        ("/hr/", "HR"),
        ("srf", "SRF"),
        ("orf", "ORF"),
        ("daserste", "ARD"),
        ("ard", "ARD"),
        ("zdf", "ZDF"),
    ] {
        if lower.contains(needle) {
            return name;
        }
    }
    "Archiv"
}

fn infer_title_from_url(raw: &str) -> String {
    let clean_url = raw.split(['?', '#']).next().unwrap_or(raw);
    let segments: Vec<&str> = clean_url
        .split('/')
        .filter(|s| !s.is_empty() && !s.ends_with(':'))
        .collect();
    if segments.len() <= 1 {
        return raw.to_owned();
    }
    let last = *segments.last().unwrap_or(&"");
    let stem = last.rsplit_once('.').map(|(head, _)| head).unwrap_or(last);
    let candidate = clean_url_segment(stem);
    if is_meaningful_title(&candidate) {
        return candidate;
    }
    // Fall back to the nearest meaningful parent directory segment (e.g. ".../grossstadtrevier/1633229.l.mp4").
    for seg in segments.iter().rev().skip(1) {
        let cleaned = clean_url_segment(seg);
        if is_meaningful_title(&cleaned)
            && !matches!(
                cleaned.to_ascii_lowercase().as_str(),
                "dach"
                    | "none"
                    | "int"
                    | "de"
                    | "zdf"
                    | "3sat"
                    | "swrfernsehen"
                    | "video"
                    | "videos"
            )
        {
            return cleaned;
        }
    }
    if candidate.is_empty() {
        last.to_owned()
    } else {
        candidate
    }
}

fn clean_url_segment(seg: &str) -> String {
    let mut s = seg.trim();
    // Strip trailing single-letter quality markers like ".l", ".xl", ".xxl".
    while let Some((head, tail)) = s.rsplit_once('.') {
        if matches!(
            tail.to_ascii_lowercase().as_str(),
            "l" | "m" | "s" | "xl" | "xxl" | "hd" | "mp4" | "m3u8"
        ) {
            s = head;
        } else {
            break;
        }
    }
    let raw_parts: Vec<&str> = s.split(['_', '-']).filter(|p| !p.is_empty()).collect();
    let mut words: Vec<String> = Vec::new();
    for (idx, part) in raw_parts.iter().enumerate() {
        let lower = part.to_ascii_lowercase();
        // Skip leading 6- or 8-digit date stamps like "210512" or "20250402".
        if idx == 0
            && (part.len() == 6 || part.len() == 8)
            && part.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        // Stop or skip technical bitrate/resolution/profile suffixes.
        if lower == "sendeton"
            || lower == "job"
            || lower.ends_with("kbit")
            || (lower.ends_with('k')
                && lower[..lower.len() - 1].chars().all(|c| c.is_ascii_digit()))
            || (lower.starts_with('p')
                && lower.contains('v')
                && lower[1..].chars().all(|c| c.is_ascii_digit() || c == 'v'))
            || (lower.contains('x')
                && lower.split_once('x').is_some_and(|(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.chars().all(|c| c.is_ascii_digit())
                        && b.chars().all(|c| c.is_ascii_digit())
                }))
            || (lower.ends_with('p')
                && lower.len() <= 4
                && lower[..lower.len() - 1].chars().all(|c| c.is_ascii_digit()))
            || (lower.starts_with('a')
                && lower.len() <= 5
                && lower[1..].chars().all(|c| c.is_ascii_digit() || c == 'a'))
        {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            let mut word = String::new();
            for c in first.to_uppercase() {
                word.push(c);
            }
            word.push_str(chars.as_str());
            words.push(word);
        }
    }
    words.join(" ")
}

fn is_meaningful_title(text: &str) -> bool {
    let alpha = text.chars().filter(|c| c.is_alphabetic()).count();
    alpha >= 3
}

fn film_seconds(value: &str) -> u32 {
    let mut parts = value.split(':');
    let mut next = || parts.next()?.parse::<i32>().ok();
    let (Some(hours), Some(minutes), Some(seconds)) = (next(), next(), next()) else {
        return 0;
    };
    hours
        .wrapping_mul(3600)
        .wrapping_add(minutes.wrapping_mul(60))
        .wrapping_add(seconds)
        .try_into()
        .unwrap_or(0)
}

fn expand(base: &str, value: &str) -> String {
    let Some((count, tail)) = value.split_once('|') else {
        return value.to_owned();
    };
    let Ok(count) = count.parse::<usize>() else {
        return String::new();
    };
    if base.is_ascii() {
        return base
            .get(..count)
            .map(|prefix| [prefix, tail].concat())
            .unwrap_or_default();
    }
    let base: Vec<u16> = base.encode_utf16().collect();
    let Some(prefix) = base.get(..count) else {
        return String::new();
    };
    let Ok(mut url) = String::from_utf16(prefix) else {
        return String::new();
    };
    url.push_str(tail);
    url
}

struct CatalogVisitor;

impl<'de> Visitor<'de> for CatalogVisitor {
    type Value = Vec<Film>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("eine MediathekView-Filmliste")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut channel_interner: HashMap<String, Arc<str>> = HashMap::new();
        let mut current_channel: Arc<str> = Arc::from("");
        let mut current_topic: Arc<str> = Arc::from("");
        let mut films = Vec::new();
        // The original format repeats the object key X for every programme.
        while let Some(key) = map.next_key::<String>()? {
            if key != "X" {
                map.next_value::<serde::de::IgnoredAny>()?;
                continue;
            }
            let row: Vec<String> = map.next_value()?;
            let get = |i: usize| row.get(i).map(String::as_str).unwrap_or("");
            let ch_raw = get(0);
            if !ch_raw.is_empty() {
                let normalized = if ch_raw.eq_ignore_ascii_case("rbtv") {
                    "Radio Bremen TV"
                } else {
                    ch_raw
                };
                current_channel = if let Some(interned) = channel_interner.get(normalized) {
                    Arc::clone(interned)
                } else {
                    let arc: Arc<str> = Arc::from(normalized);
                    channel_interner.insert(normalized.to_owned(), Arc::clone(&arc));
                    arc
                };
            }
            let topic_raw = get(1);
            if !topic_raw.is_empty() && topic_raw != current_topic.as_ref() {
                current_topic = Arc::from(topic_raw);
            }
            let url = get(8).to_owned();
            if !is_web(&url) || get(2).is_empty() {
                continue;
            }
            let mut film = Film {
                channel: Arc::clone(&current_channel),
                topic: Arc::clone(&current_topic),
                title: get(2).into(),
                date: get(3).into(),
                time: get(4).into(),
                seconds: film_seconds(get(5)),
                size: get(6).into(),
                description: get(7).into(),
                low: expand(&url, get(12)),
                hd: expand(&url, get(14)),
                website: get(9).into(),
                subtitle: get(10).into(),
                timestamp: get(16).parse().unwrap_or(0),
                geo: get(18).into(),
                url,
                index: String::new(),
                topic_span: (0, 0),
                title_span: (0, 0),
                flags: FilmFlags::default(),
            };
            film.prepare();
            films.push(film);
        }
        films.sort_unstable_by_key(|film| std::cmp::Reverse(film.timestamp));
        Ok(films)
    }
}

pub fn parse(reader: impl Read) -> Result<Vec<Film>, String> {
    use serde::Deserializer;
    let mut de =
        serde_json::Deserializer::from_reader(BufReader::with_capacity(256 * 1024, reader));
    let films = de
        .deserialize_map(CatalogVisitor)
        .map_err(|e| e.to_string())?;
    de.end().map_err(|e| e.to_string())?;
    if films.is_empty() {
        return Err("Die Filmliste enthält keine abspielbaren Einträge.".into());
    }
    Ok(films)
}

/// Loads a `.json` or `.xz` MediathekView film list using built-in pure-Rust XZ decompression.
pub fn load(path: &Path) -> Result<Vec<Film>, String> {
    let file =
        fs::File::open(path).map_err(|e| format!("Datei konnte nicht geöffnet werden: {e}"))?;
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xz"))
    {
        let reader = lzma_rust2::XzReader::new(BufReader::with_capacity(256 * 1024, file), true);
        parse(reader)
            .map_err(|e| format!("Die komprimierte Filmliste konnte nicht gelesen werden: {e}"))
    } else {
        parse(file)
    }
}

/// Downloads the latest official MediathekView film list over HTTPS and validates it before replacing the cache.
pub fn refresh(storage: &Path) -> Result<Vec<Film>, String> {
    fs::create_dir_all(storage).map_err(|e| e.to_string())?;
    let incoming = storage.join("incoming.xz");
    let dest = storage.join("catalog.xz");
    let result = (|| {
        net::download_to_file(
            CATALOG_URL,
            &incoming,
            true,
            Duration::from_secs(180),
            Some(("MV-Client", "MyMediathek/0.1")),
            None,
            |_, _| {},
        )
        .map_err(|_| "Der Katalogserver ist gerade nicht erreichbar.".to_owned())?;
        let films = load(&incoming)?;
        net::finalize_file(&incoming, &dest).map_err(|e| e.to_string())?;
        Ok(films)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&incoming);
    }
    result
}

/// Aggregated metadata derived once when a catalog is loaded.
pub struct CatalogData {
    pub films: Arc<Vec<Film>>,
    pub channels: Vec<String>,
    pub known_urls: HashSet<String>,
    pub unfinished: Vec<Film>,
    pub topics: Vec<(String, String, usize)>,
    pub highlights: Vec<usize>,
}

impl CatalogData {
    pub fn build(
        films: Vec<Film>,
        started: &HashSet<String>,
        active_country: Option<&str>,
    ) -> Self {
        let mut channels = HashSet::new();
        let mut known_urls = HashSet::with_capacity(films.len());
        let mut unfinished = Vec::new();
        let mut topic_counts: HashMap<&str, usize> = HashMap::new();
        for film in &films {
            if is_mediathek(film) {
                channels.insert(film.channel.as_ref());
            }
            if !film.topic.is_empty() {
                *topic_counts.entry(film.topic.as_ref()).or_default() += 1;
            }
            if known_urls.insert(film.url.clone()) && started.contains(&film.url) {
                unfinished.push(film.clone());
            }
        }
        let mut channels: Vec<_> = channels.into_iter().map(str::to_owned).collect();
        channels.sort_unstable();
        let mut topics: Vec<_> = topic_counts
            .into_iter()
            .map(|(topic, count)| (topic.to_owned(), topic.to_lowercase(), count))
            .collect();
        topics.sort_unstable_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        let highlights = crate::home::pick_highlights(&films, active_country, &[], &HashSet::new());
        Self {
            topics,
            highlights,
            films: Arc::new(films),
            channels,
            known_urls,
            unfinished,
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Filter {
    pub query: String,
    pub regex: bool,
    /// Legacy single-channel field kept only for seamless deserialization of old profiles.
    #[serde(skip_serializing)]
    pub channel: String,
    pub channels: Vec<String>,
    pub topic: String,
    pub min: u32,
    pub max: u32,
    pub saved: bool,
    pub unseen: bool,
    pub hd: bool,
    pub subtitles: bool,
    pub live: bool,
    pub hide_trailers: bool,
    pub hide_audio: bool,
    pub hide_sign: bool,
    pub only_audio: bool,
    pub only_sign: bool,
    pub hide_geo: bool,
    pub dedup: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            query: String::new(),
            regex: false,
            channel: String::new(),
            channels: Vec::new(),
            topic: String::new(),
            min: 0,
            max: 0,
            saved: false,
            unseen: false,
            hd: false,
            subtitles: false,
            live: false,
            hide_trailers: false,
            hide_audio: true,
            hide_sign: true,
            only_audio: false,
            only_sign: false,
            hide_geo: false,
            dedup: true,
        }
    }
}

impl Filter {
    /// Migrates legacy `channel` into `channels` so `channels` is the sole source of truth.
    pub fn normalize(&mut self) {
        if !self.channel.is_empty() {
            let legacy = std::mem::take(&mut self.channel);
            if !self.channels.iter().any(|c| c == &legacy) {
                self.channels.push(legacy);
            }
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ArchivePreset {
    pub name: String,
    pub query: String,
    pub browse_channel: Option<usize>,
    pub folder_id: String,
    pub folder_title: String,
    pub decade: String,
    pub year_from: String,
    pub year_to: String,
    pub language: String,
    pub subject: String,
    pub length: String,
    pub sort: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedDownload {
    pub title: String,
    pub channel: String,
    pub topic: String,
    pub date: String,
    pub seconds: u32,
    pub description: String,
    pub website: String,
    pub file: String,
    pub url: String,
    pub film_url: String,
    pub size_bytes: u64,
    pub added_unix: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Profile {
    pub bookmarks_imported: bool,
    pub appearance: Appearance,
    pub accent: Accent,
    pub playback_positions: HashMap<String, f64>,
    pub saved: HashMap<String, Film>,
    pub seen: HashSet<String>,
    pub old_hashes: HashSet<String>,
    pub seen_hashes: HashSet<String>,
    pub favorites: HashSet<String>,
    pub presets: Vec<(String, Filter)>,
    pub current: Filter,
    pub tile_width: Option<f32>,
    pub folder: String,
    pub quality: usize,
    pub catalog_path: String,
    pub follows: Vec<(String, String)>,
    pub auto_record: bool,
    pub recorded: HashSet<String>,
    pub blacklist: Vec<(String, String, String)>,
    pub use_blacklist: bool,
    /// Order of the tabs on the start page ("fresh", "saved", "history", "follows").
    pub home_tabs: Vec<String>,
    pub home_tab: String,
    /// Start page sections the person folded away.
    pub collapsed: HashSet<String>,
    /// Programmes the person removed from the overviews (by video address).
    pub hidden: HashSet<String>,
    /// Automatically hide geo-blocked programmes that cannot play in the detected/selected country.
    #[serde(default = "default_true")]
    pub hide_unplayable_geo: bool,
    /// Empty = autodetect country; otherwise ISO code like "DE", "AT", "CH" or "ALL".
    #[serde(default)]
    pub region_override: String,
    /// Check GitHub Releases for newer versions automatically on startup.
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    pub last_news_version: String,
    /// One-time migration marker for standard filter defaults (hide_audio, hide_sign, dedup).
    #[serde(default)]
    pub filter_defaults_v2: bool,
    /// One-time sync marker so existing preferred channels become the initial default channel filter.
    #[serde(default)]
    pub favorites_filter_v1: bool,
    /// Automatically play the next episode of the series (or a similar programme) when playback finishes.
    #[serde(default = "default_true")]
    pub autoplay: bool,
    /// Saved search presets for the Internet Archive section.
    #[serde(default)]
    pub archive_presets: Vec<ArchivePreset>,
    /// Persisted completed downloads with context metadata for offline playback.
    #[serde(default)]
    pub downloads_history: Vec<SavedDownload>,
    /// Which sources are shown (Mediathek, Internet Archive, YouTube).
    #[serde(default)]
    pub sources: crate::youtube::SourceToggles,
    #[serde(default)]
    pub youtube_sources: Vec<crate::youtube::YoutubeSource>,
    #[serde(default)]
    pub youtube_seeded: bool,
    /// Browser whose YouTube login yt-dlp may use; empty means never.
    #[serde(default)]
    pub youtube_browser: String,
    #[serde(default)]
    pub my_channels: Vec<crate::channels::MyChannel>,
    /// App-only proxy, e.g. socks5://user:pass@de.example.net:1080 (only this app uses it).
    #[serde(default)]
    pub proxy_url: String,
    /// "off", "auto" (only blocked programmes) or "always".
    #[serde(default)]
    pub proxy_mode: String,
    /// Country the proxy exits in, from the last test.
    #[serde(default)]
    pub proxy_country: String,
    /// Order of the navigation sections (person can drag them).
    #[serde(default)]
    pub nav_order: Vec<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            bookmarks_imported: false,
            appearance: Appearance::default(),
            accent: Accent::default(),
            playback_positions: HashMap::new(),
            saved: HashMap::new(),
            seen: HashSet::new(),
            old_hashes: HashSet::new(),
            seen_hashes: HashSet::new(),
            favorites: HashSet::new(),
            presets: Vec::new(),
            current: Filter::default(),
            tile_width: None,
            folder: String::new(),
            quality: 0,
            catalog_path: String::new(),
            follows: Vec::new(),
            auto_record: false,
            recorded: HashSet::new(),
            blacklist: Vec::new(),
            use_blacklist: false,
            home_tabs: Vec::new(),
            home_tab: String::new(),
            collapsed: HashSet::new(),
            hidden: HashSet::new(),
            hide_unplayable_geo: true,
            region_override: String::new(),
            auto_check_updates: true,
            last_news_version: String::new(),
            filter_defaults_v2: true,
            favorites_filter_v1: true,
            autoplay: true,
            archive_presets: Vec::new(),
            downloads_history: Vec::new(),
            sources: crate::youtube::SourceToggles::default(),
            youtube_sources: Vec::new(),
            youtube_seeded: false,
            youtube_browser: String::new(),
            my_channels: Vec::new(),
            proxy_url: String::new(),
            proxy_mode: "auto".into(),
            proxy_country: String::new(),
            nav_order: Vec::new(),
        }
    }
}

impl Profile {
    pub fn normalize(&mut self) {
        self.current.normalize();
        if !self.filter_defaults_v2 {
            if !self.current.only_audio {
                self.current.hide_audio = true;
            }
            if !self.current.only_sign {
                self.current.hide_sign = true;
            }
            self.current.dedup = true;
            self.filter_defaults_v2 = true;
        }
        if !self.favorites_filter_v1 {
            if !self.favorites.is_empty() && self.current.channels.is_empty() {
                let mut chs: Vec<String> = self.favorites.iter().cloned().collect();
                chs.sort();
                self.current.channels = chs;
            }
            self.favorites_filter_v1 = true;
        }
        for (_, preset) in &mut self.presets {
            preset.normalize();
        }
        for film in self.saved.values_mut() {
            film.prepare();
        }
    }

    /// Merges freshly imported MediathekView data into the live profile without overwriting
    /// concurrent user changes made while the import thread was running.
    pub fn merge_import(&mut self, bundle: ImportBundle) {
        if let Some(current) = bundle.current {
            self.current = current;
            self.current.normalize();
        }
        for (name, mut filter) in bundle.presets {
            filter.normalize();
            if let Some(existing) = self.presets.iter_mut().find(|(n, _)| n == &name) {
                existing.1 = filter;
            } else {
                self.presets.push((name, filter));
            }
        }
        if let Some(use_bl) = bundle.use_blacklist {
            self.use_blacklist = use_bl;
        }
        if let Some(folder) = bundle.folder {
            self.folder = folder;
        }
        for rule in bundle.blacklist {
            if !self.blacklist.contains(&rule) {
                self.blacklist.push(rule);
            }
        }
        for follow in bundle.follows {
            if !self.follows.contains(&follow) {
                self.follows.push(follow);
            }
        }
        for (url, mut film) in bundle.saved {
            film.prepare();
            self.saved.entry(url).or_insert(film);
        }
        self.seen.extend(bundle.seen);
        self.old_hashes.extend(bundle.old_hashes);
        self.seen_hashes.extend(bundle.seen_hashes);
        if bundle.bookmarks_imported {
            self.bookmarks_imported = true;
        }
    }
}

#[derive(Default)]
pub struct ImportBundle {
    pub current: Option<Filter>,
    pub presets: Vec<(String, Filter)>,
    pub use_blacklist: Option<bool>,
    pub folder: Option<String>,
    pub blacklist: Vec<(String, String, String)>,
    pub follows: Vec<(String, String)>,
    pub saved: HashMap<String, Film>,
    pub seen: HashSet<String>,
    pub old_hashes: HashSet<String>,
    pub seen_hashes: HashSet<String>,
    pub bookmarks_imported: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Appearance {
    System,
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Accent {
    #[default]
    Coral,
    Turquoise,
    Violet,
    Blue,
    Graphite,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

pub fn storage_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/MyMediathek")
    } else {
        home().join(".my-mediathek")
    }
}

/// Shared catalog path resolution used by both the desktop app and the embedded MCP server.
pub fn find_catalog(profile: &Profile, storage: &Path) -> Option<PathBuf> {
    let source = home().join(".mediathek3");
    [
        PathBuf::from(&profile.catalog_path),
        storage.join("catalog.xz"),
        source.join("filme.json"),
        source.join("filme.json.xz"),
    ]
    .into_iter()
    .find(|path| !path.as_os_str().is_empty() && path.is_file())
}

pub enum LoadOutcome {
    Fresh,
    Loaded(Profile),
    RecoveredFromBackup(Profile, String),
    Corrupted {
        quarantine_path: PathBuf,
        error: String,
    },
}

fn read_profile(path: &Path) -> Result<Profile, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut profile: Profile =
        serde_json::from_reader(BufReader::new(file)).map_err(|e| e.to_string())?;
    profile.normalize();
    Ok(profile)
}

/// Loads `profile.json` safely: never silently discards a corrupted profile.
/// If parsing fails, quarantines the corrupt file and attempts recovery from `profile.json.bak`.
pub fn load_profile_safe(storage: &Path) -> LoadOutcome {
    let main = storage.join("profile.json");
    let backup = storage.join("profile.json.bak");
    if !main.exists() {
        if backup.is_file() {
            if let Ok(recovered) = read_profile(&backup) {
                return LoadOutcome::RecoveredFromBackup(
                    recovered,
                    "Profil wurde aus der Sicherung wiederhergestellt.".into(),
                );
            }
        }
        return LoadOutcome::Fresh;
    }
    match read_profile(&main) {
        Ok(profile) => LoadOutcome::Loaded(profile),
        Err(err) => {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let quarantine = storage.join(format!("profile.corrupt-{stamp}.json"));
            let _ = fs::copy(&main, &quarantine);
            if backup.is_file() {
                if let Ok(recovered) = read_profile(&backup) {
                    return LoadOutcome::RecoveredFromBackup(
                        recovered,
                        format!(
                            "Profil war beschädigt und wurde aus der Sicherung wiederhergestellt (Kopie: {}).",
                            quarantine.display()
                        ),
                    );
                }
            }
            LoadOutcome::Corrupted {
                quarantine_path: quarantine,
                error: err,
            }
        }
    }
}

/// Writes `profile.json` atomically with `sync_all()` and rotates the last known-good file to `.bak`.
pub fn save(profile: &Profile, storage: &Path) -> io::Result<()> {
    let target = storage.join("profile.json");
    let backup = storage.join("profile.json.bak");
    let tmp = storage.join("profile.tmp");
    {
        let file = fs::File::create(&tmp)?;
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, profile).map_err(io::Error::other)?;
        writer.flush()?;
        writer.into_inner()?.sync_all()?;
    }
    if target.is_file() {
        let _ = fs::copy(&target, &backup);
    }
    fs::rename(tmp, target)
}

fn xml_values(path: &Path) -> Result<Vec<(String, String)>, String> {
    let mut reader = quick_xml::Reader::from_file(path).map_err(|e| e.to_string())?;
    let mut subscription = 0;
    let (mut buf, mut stack, mut values, mut pending) =
        (Vec::new(), Vec::new(), Vec::new(), String::new());
    use quick_xml::events::Event;
    loop {
        match reader
            .read_event_into(&mut buf)
            .map_err(|e| e.to_string())?
        {
            Event::Start(e) => {
                let name = e.name();
                if name.as_ref() == "Abonnement" {
                    subscription += 1;
                    stack.push(format!("Abonnement[{subscription}]"));
                } else {
                    stack.push(name.as_ref().to_owned());
                }
                pending.clear();
            }
            Event::Text(t) => pending.push_str(&t.xml10_content()),
            Event::GeneralRef(r) => {
                let name = r.xml10_content();
                if let Some(value) = r.resolve_char_ref().map_err(|e| e.to_string())? {
                    pending.push(value);
                } else if let Some(value) = quick_xml::escape::resolve_predefined_entity(&name) {
                    pending.push_str(value);
                }
            }
            Event::End(_) => {
                if !pending.trim().is_empty() {
                    values.push((stack.join("/"), pending.trim().to_owned()));
                }
                pending.clear();
                stack.pop();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(values)
}

pub fn import_from_dir(dir: &Path) -> Result<(ImportBundle, String), String> {
    let mut bundle = ImportBundle::default();
    let mut messages = Vec::new();

    let settings = dir.join("settings.xml");
    if settings.is_file() {
        let values = xml_values(&settings)?;
        let lookup = |p: &str| {
            values
                .iter()
                .find(|(key, _)| key == p)
                .map(|(_, value)| value.as_str())
                .unwrap_or("")
        };
        let active = lookup("settings/filter/current/filter");
        for (key, title) in values
            .iter()
            .filter(|(key, _)| key.starts_with("settings/filter/available/filters/filter_"))
        {
            let id = key.rsplit('/').next().unwrap_or("");
            let get = |suffix: &str| lookup(&format!("settings/filter/{id}/{suffix}"));
            let on = |s: &str| get(s) == "true";
            let filter = Filter {
                channels: serde_json::from_str(get("checked_channels")).unwrap_or_default(),
                min: get("film_length/min").parse::<f32>().unwrap_or(0.0) as u32,
                max: get("film_length/max").parse::<f32>().unwrap_or(0.0) as u32,
                saved: on("show/book_marked_only"),
                unseen: on("show/unseen_only"),
                hide_trailers: on("dont_show/trailers"),
                hide_audio: on("dont_show/audio_versions"),
                hide_sign: on("dont_show/sign_language"),
                hide_geo: on("dont_show/geoblocked"),
                dedup: on("dont_show_duplicates"),
                ..Filter::default()
            };
            if id == active {
                bundle.current = Some(filter.clone());
            }
            bundle.presets.push((title.clone(), filter));
        }
        bundle.use_blacklist = Some(lookup("settings/blacklist/is_on") == "true");
        messages.push(format!("{} Filterprofile", bundle.presets.len()));
    }

    let legacy = dir.join("mediathek.xml");
    if legacy.is_file() {
        let values = xml_values(&legacy)?;
        if let Some((_, folder)) = values
            .iter()
            .find(|(key, value)| key.ends_with("/Zielpfad") && Path::new(value).is_absolute())
        {
            bundle.folder = Some(folder.clone());
            messages.push("Downloadordner".into());
        }
        for (_, value) in values
            .iter()
            .filter(|(key, _)| key.ends_with("/Blacklist/black-titel"))
        {
            let rule = (String::new(), String::new(), value.clone());
            if !bundle.blacklist.contains(&rule) {
                bundle.blacklist.push(rule);
            }
        }
        if !bundle.blacklist.is_empty() {
            messages.push(format!("{} Sperrregeln", bundle.blacklist.len()));
        }
        let mut subscriptions: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
        for (key, value) in &values {
            if let Some(path) = key.strip_prefix("Mediathek/Abonnement[") {
                if let Some((id, field)) = path.split_once("]/") {
                    subscriptions.entry(id).or_default().insert(field, value);
                }
            }
        }
        for fields in subscriptions.values() {
            if fields.get("aktiv") == Some(&"false") {
                continue;
            }
            let channel = fields.get("Sender").copied().unwrap_or_default().to_owned();
            if let Some(topic) = fields
                .get("Thema")
                .or(fields.get("Thema-Titel"))
                .or(fields.get("Titel"))
            {
                let rule = (channel, (*topic).to_owned());
                if !bundle.follows.contains(&rule) {
                    bundle.follows.push(rule);
                }
            }
        }
        if !bundle.follows.is_empty() {
            messages.push(format!("{} Abos", bundle.follows.len()));
        }
    }

    if dir.join("bookmarks.json").is_file() {
        let (bm_bundle, count) = import_bookmarks_from_dir(dir)?;
        bundle.saved.extend(bm_bundle.saved);
        bundle.seen.extend(bm_bundle.seen);
        bundle.old_hashes.extend(bm_bundle.old_hashes);
        bundle.seen_hashes.extend(bm_bundle.seen_hashes);
        bundle.bookmarks_imported = true;
        messages.push(format!("{count} Merklisteinträge"));
    }

    let db = dir.join("history.db");
    if db.is_file() {
        match Command::new("sqlite3")
            .arg("-readonly")
            .arg(db)
            .arg("SELECT url FROM seen_history")
            .output()
        {
            Ok(output) if output.status.success() => {
                let before = bundle.seen.len();
                bundle.seen.extend(
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .filter(|url| is_web(url))
                        .map(str::to_owned),
                );
                messages.push(format!(
                    "{} gesehene Links",
                    bundle
                        .seen
                        .len()
                        .saturating_sub(before)
                        .max(bundle.seen.len())
                ));
            }
            _ => messages.push("Verlauf konnte nicht gelesen werden".into()),
        }
    }

    if messages.is_empty() {
        Err("In diesem Ordner wurden keine MediathekView-Einstellungen gefunden.".into())
    } else {
        Ok((bundle, messages.join(" · ")))
    }
}

pub fn import_bookmarks_from_dir(dir: &Path) -> Result<(ImportBundle, usize), String> {
    let bookmarks = dir.join("bookmarks.json");
    let root: serde_json::Value = serde_json::from_reader(BufReader::new(
        fs::File::open(bookmarks)
            .map_err(|e| format!("Merkliste konnte nicht geöffnet werden · {e}"))?,
    ))
    .map_err(|e| e.to_string())?;
    let entries = root
        .get("bookmarks")
        .and_then(|value| value.as_array())
        .ok_or("Ungültige Merkliste.")?;
    let mut bundle = ImportBundle {
        bookmarks_imported: true,
        ..ImportBundle::default()
    };
    for entry in entries {
        let get = |k: &str| entry.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let url = get("url");
        let seen = entry.get("seen").and_then(|v| v.as_bool()).unwrap_or(false);
        if is_web(url) {
            let mut film = Film {
                title: get("originalTitle").into(),
                channel: Arc::from(get("originalSender")),
                topic: Arc::from(get("originalThema")),
                url: url.into(),
                ..Film::default()
            };
            film.prepare();
            bundle.saved.entry(url.into()).or_insert(film);
            if seen {
                bundle.seen.insert(url.into());
            }
        } else if let Some(hash) = entry.get("filmHashCode") {
            let hash = hash
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| hash.to_string());
            if seen {
                bundle.seen_hashes.insert(hash.clone());
            }
            bundle.old_hashes.insert(hash);
        }
    }
    Ok((bundle, entries.len()))
}

pub fn match_hashed_bookmarks(films: &[Film], mut hashes: HashSet<String>) -> Vec<(String, Film)> {
    use sha2::{Digest, Sha256};
    let mut matches = Vec::new();
    let mut data = Vec::new();
    for film in films {
        data.clear();
        for value in [
            film.channel.as_ref(),
            film.topic.as_ref(),
            film.url.as_str(),
            film.website.as_str(),
        ] {
            data.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
        }
        let hash = format!("{:x}", Sha256::digest(&data));
        if hashes.remove(&hash) {
            matches.push((hash, film.clone()));
            if hashes.is_empty() {
                break;
            }
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_rows_and_quality_fallback() {
        let document = br#"{"Filmliste":["header"],"X":["ARTE","Thema","Erste","01.12.2026","12:00","00:42:05","","Beschreibung","https://example.org/one","","","","20|low","","20|hd"],"X":["","","Zweite","","","00:03:00","","","https://example.org/two","","","","bad|low","","999|hd"]}"#;
        let films = parse(&document[..]).unwrap();
        assert_eq!(films.len(), 2);
        let first = films.iter().find(|f| f.title == "Erste").unwrap();
        let second = films.iter().find(|f| f.title == "Zweite").unwrap();
        assert_eq!(first.seconds, 2525);
        assert_eq!(film_seconds("01:02:03:04"), 3723);
        assert_eq!(film_seconds("42:05"), 0);
        let mut subtitled = Film {
            title: "Sendung (mit Untertitel)".into(),
            ..Film::default()
        };
        subtitled.prepare();
        assert!(subtitled.has_subtitles());
        assert_eq!(first.quality(1), "https://example.org/hd");
        assert_eq!(second.quality(1), "https://example.org/two");
        assert_eq!(second.quality(2), "https://example.org/two");
        assert_eq!(expand("a😀b", "3|c"), "a😀c");
        assert_eq!(expand("a😀b", "2|c"), "");
        assert_eq!(second.channel.as_ref(), "ARTE");
        assert_eq!(second.topic.as_ref(), "Thema");
        // Interned Arcs share the exact same allocation.
        assert!(Arc::ptr_eq(&first.channel, &second.channel));

        // UTF-8 byte spans stay exact even with German umlauts & Eszett.
        let mut umlaut = Film {
            channel: Arc::from("ZDF"),
            topic: Arc::from("Große Städte"),
            title: "Über die Brücke".into(),
            description: "Äpfel & Öl".into(),
            ..Film::default()
        };
        umlaut.prepare();
        assert_eq!(umlaut.topic_lower(), "große städte");
        assert_eq!(umlaut.title_lower(), "über die brücke");
    }

    #[test]
    fn geo_availability_matches_country_and_eu() {
        let make = |geo: &str| Film {
            geo: geo.into(),
            ..Film::default()
        };
        assert!(make("").available_in("US"));
        assert!(make("DE").available_in("DE"));
        assert!(!make("DE").available_in("US"));
        assert!(!make("DE").available_in("CH"));
        assert!(make("DE-AT-CH").available_in("CH"));
        assert!(!make("DE-AT-CH").available_in("US"));
        assert!(make("DE-AT-CH-EU").available_in("FR"));
        assert!(make("DE-AT-CH-EU").available_in("CH"));
        assert!(!make("DE-AT-CH-EU").available_in("US"));
        assert!(!make("AT").available_in("DE"));
    }

    #[test]
    fn corrupt_profile_recovers_from_backup_and_quarantines() {
        let dir =
            std::env::temp_dir().join(format!("mymediathek-profile-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let mut profile = Profile::default();
        profile.favorites.insert("ARTE".into());
        save(&profile, &dir).unwrap();
        // Save a second time so .bak is populated.
        profile.favorites.insert("ZDF".into());
        save(&profile, &dir).unwrap();
        assert!(dir.join("profile.json.bak").is_file());

        // Corrupt main profile.
        fs::write(dir.join("profile.json"), "{kaputt").unwrap();
        match load_profile_safe(&dir) {
            LoadOutcome::RecoveredFromBackup(recovered, _) => {
                assert!(recovered.favorites.contains("ARTE"));
            }
            _ => panic!("expected recovery from backup"),
        }

        // Corrupt both -> must report Corrupted rather than silently wiping.
        fs::write(dir.join("profile.json.bak"), "{kaputt").unwrap();
        match load_profile_safe(&dir) {
            LoadOutcome::Corrupted {
                quarantine_path, ..
            } => {
                assert!(quarantine_path.is_file());
            }
            _ => panic!("expected Corrupted outcome"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_import_preserves_live_user_edits() {
        let mut live = Profile::default();
        live.favorites.insert("ARTE".into());
        live.hidden.insert("https://example.org/hidden".into());
        live.home_tabs = vec!["saved".into(), "fresh".into()];

        let mut bundle = ImportBundle::default();
        bundle.follows.push(("ZDF".into(), "Terra X".into()));
        bundle.seen.insert("https://example.org/seen".into());
        live.merge_import(bundle);

        assert!(live.favorites.contains("ARTE"));
        assert!(live.hidden.contains("https://example.org/hidden"));
        assert_eq!(live.home_tabs, vec!["saved", "fresh"]);
        assert_eq!(live.follows, vec![("ZDF".into(), "Terra X".into())]);
        assert!(live.seen.contains("https://example.org/seen"));
    }

    #[test]
    fn infers_missing_geo_from_broadcaster_cdn_urls() {
        let mut sr = Film {
            url: "https://srstorage01-a.akamaihd.net/Video/GeoDE/KAB-241112-071515_P.mp4".into(),
            ..Film::default()
        };
        sr.prepare();
        assert_eq!(sr.geo, "DE");
        assert!(!sr.available_in("US"));
        assert!(sr.available_in("DE"));

        let mut srf = Film {
            url: "https://srf-vod-amd.akamaized.net/ch/hls/1234/master.m3u8".into(),
            ..Film::default()
        };
        srf.prepare();
        assert_eq!(srf.geo, "CH");
        assert!(!srf.available_in("DE"));
        assert!(srf.available_in("CH"));

        let mut zdf_dach = Film {
            url: "https://nrodlzdf-a.akamaihd.net/dach/phoenix/25/01/test.mp4".into(),
            ..Film::default()
        };
        zdf_dach.prepare();
        assert_eq!(zdf_dach.geo, "DE-AT-CH");
        assert!(zdf_dach.available_in("AT"));
        assert!(!zdf_dach.available_in("US"));

        let mut world = Film {
            url: "https://srf-vod-amd.akamaized.net/world/hls/1234/master.m3u8".into(),
            ..Film::default()
        };
        world.prepare();
        assert!(world.geo.is_empty());
        assert!(world.available_in("US"));

        let mut geo_tour = Film {
            url: "https://odplanetschule-a.akamaihd.net/schulfernsehen/geo-tour/test.mp4".into(),
            ..Film::default()
        };
        geo_tour.prepare();
        assert!(geo_tour.geo.is_empty());
    }

    #[test]
    fn archived_display_infers_readable_title_and_channel() {
        let f1 = Film {
            url: "https://rodlzdf-a.akamaihd.net/dach/3sat/21/05/210512_helvetica_2_fernsehfilm/2/210512_helvetica_2_fernsehfilm_2360k_p35v15.mp4".into(),
            ..Film::default()
        }
        .archived_display();
        assert_eq!(&*f1.channel, "3sat");
        assert_eq!(f1.title, "Helvetica 2 Fernsehfilm");

        let f2 = Film {
            url: "https://pdodswr-a.akamaihd.net/swrfernsehen/grossstadtrevier/1633229.l.mp4"
                .into(),
            ..Film::default()
        }
        .archived_display();
        assert_eq!(&*f2.channel, "SWR");
        assert_eq!(f2.title, "Grossstadtrevier");
    }

    #[test]
    fn default_filter_hides_accessibility_and_duplicates_and_migrates_once() {
        let def = Filter::default();
        assert!(def.hide_audio);
        assert!(def.hide_sign);
        assert!(def.dedup);

        let mut legacy: Profile = serde_json::from_str(
            r#"{"current":{"hide_audio":false,"hide_sign":false,"dedup":false}}"#,
        )
        .unwrap();
        assert!(!legacy.filter_defaults_v2);
        legacy.normalize();
        assert!(legacy.filter_defaults_v2);
        assert!(legacy.current.hide_audio);
        assert!(legacy.current.hide_sign);
        assert!(legacy.current.dedup);

        // Subsequent user overrides must stick across normalize().
        legacy.current.hide_audio = false;
        legacy.current.dedup = false;
        legacy.normalize();
        assert!(!legacy.current.hide_audio);
        assert!(!legacy.current.dedup);
    }

    #[test]
    fn favorites_prepopulate_channel_filter_and_highlights() {
        let mut legacy: Profile =
            serde_json::from_str(r#"{"favorites":["ZDF","ARD"]}"#).unwrap();
        assert!(!legacy.favorites_filter_v1);
        legacy.normalize();
        assert!(legacy.favorites_filter_v1);
        assert_eq!(legacy.current.channels, vec!["ARD".to_owned(), "ZDF".to_owned()]);

        let films = crate::demo::films();
        let picks = crate::home::pick_highlights(&films, None, &["ZDF".to_owned()], &HashSet::new());
        assert!(!picks.is_empty());
        assert!(picks.iter().all(|&i| films[i].channel.as_ref() == "ZDF"));
    }

    #[test]
    #[ignore = "requires the existing local installation; imports only into memory"]
    fn imports_existing_installation() {
        let mut profile = Profile::default();
        let (bundle, _) = import_from_dir(&home().join(".mediathek3")).unwrap();
        profile.merge_import(bundle);
        assert!(profile.presets.len() >= 5);
        assert!(profile
            .presets
            .iter()
            .any(|(_, filter)| filter.channels.len() > 5
                && filter.channels.iter().all(|c| !c.contains('"'))));
        assert!(!profile.seen.is_empty());
        assert!(!profile.saved.is_empty());
        assert!(!profile.old_hashes.is_empty());
    }
}

/// Which of the three separate sources a programme comes from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    Mediathek,
    YouTube,
    Archive,
}

pub fn source_of(f: &Film) -> Source {
    if f.channel.as_ref() == crate::youtube::CHANNEL || crate::youtube::is_youtube(&f.url) {
        Source::YouTube
    } else if f.url.starts_with("ia:")
        || f.url.contains("archive.org/")
        || f.channel.as_ref() == "Internet Archive"
    {
        Source::Archive
    } else {
        Source::Mediathek
    }
}

pub fn is_mediathek(f: &Film) -> bool {
    source_of(f) == Source::Mediathek
}

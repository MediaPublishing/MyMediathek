//! „Meine Kanäle“: Die Person nennt ein Thema („Grateful Dead“, „aktuelle AI News“) und die App
//! stellt daraus einen eigenen Kanal aus allen eingeschalteten Quellen zusammen: Mediathek,
//! Internet Archive, YouTube und, nur wenn ausdrücklich eingeschaltet, die Abos des eingeloggten
//! YouTube-Profils. Die Kanäle erscheinen im selben Programm-Raster wie der TV-Guide des Internet
//! Archive und laufen Beitrag für Beitrag weiter.
//!
//! Relevanz: Das Thema muss als zusammenhängender Begriff im Titel (oder im Thema bzw.
//! Kanalnamen) vorkommen. Bloße Erwähnungen in Beschreibungen zählen nur, wenn es sonst
//! zu wenig gibt. News-Kanäle nehmen nur Beiträge der letzten Tage.

use crate::{
    archive, art,
    catalog::Film,
    preview,
    tv_guide::{self, CableGridAction, CableRow, CableSlot},
    ui::theme::{text, Palette},
    ui::widgets::{action, chip, collapse_whitespace},
    youtube, App, Event, Page,
};
use egui::{Context, Frame, Margin, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::Arc,
    thread,
};

const REBUILD_AFTER_SECS: i64 = 6 * 3600;
const NEWS_REBUILD_AFTER_SECS: i64 = 2 * 3600;
const NEWS_MAX_AGE_SECS: i64 = 14 * 86_400;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MyChannel {
    pub name: String,
    pub query: String,
    /// Neueste Beiträge zuerst statt der passendsten/beliebtesten.
    pub newest: bool,
    pub mediathek: bool,
    pub archive: bool,
    pub youtube: bool,
    /// Neue Videos aus den eigenen YouTube-Abos (braucht die Browser-Anmeldung in den Einstellungen).
    pub subscriptions: bool,
    /// Von Hand hinzugefügte Beiträge (laufen zuerst).
    pub pinned: Vec<Film>,
    /// Von Hand entfernte Beiträge (Adresse).
    pub removed: Vec<String>,
}

impl Default for MyChannel {
    fn default() -> Self {
        Self {
            name: String::new(),
            query: String::new(),
            newest: false,
            mediathek: true,
            archive: true,
            youtube: true,
            subscriptions: false,
            pinned: Vec::new(),
            removed: Vec::new(),
        }
    }
}

/// Programme length in the guide: at least 5 minutes, at most 4 hours (some archive entries
/// report whole-year compilations, which would block a channel for days).
pub fn slot_secs(f: &Film) -> u32 {
    f.seconds.clamp(300, 4 * 3600)
}

/// Raised whenever the way channels are put together changes, so older results are rebuilt.
pub const BUILD_VERSION: u32 = 3;

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct BuiltChannel {
    #[serde(default)]
    pub version: u32,
    pub built_unix: i64,
    pub films: Vec<Film>,
    pub notes: Vec<String>,
    /// Source label per film url, e.g. "Mediathek", "Internet Archive", "YouTube".
    pub origin: HashMap<String, String>,
}

pub struct ChannelsState {
    pub current: usize,
    pub built: HashMap<String, BuiltChannel>,
    pub building: HashSet<String>,
    pub editor_open: bool,
    pub draft: MyChannel,
    /// Running channel: its name and the films to step through.
    pub queue: Option<(String, Vec<Film>)>,
    /// Channel that gets new programmes (search or link panel).
    pub adding: Option<usize>,
    pub add_query: String,
    pub add_link: String,
    pub add_busy: bool,
    pub add_note: Option<String>,
    pub add_results: Vec<(Film, String)>,
    /// Recently deleted channel (position, channel, when) for „Rückgängig“.
    pub undo: Option<(usize, MyChannel, std::time::Instant)>,
}

impl Default for ChannelsState {
    fn default() -> Self {
        Self {
            current: 0,
            built: HashMap::new(),
            building: HashSet::new(),
            editor_open: false,
            draft: MyChannel::default(),
            queue: None,
            adding: None,
            add_query: String::new(),
            add_link: String::new(),
            add_busy: false,
            add_note: None,
            add_results: Vec::new(),
            undo: None,
        }
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

const STOP: &[&str] = &[
    "aktuelle", "aktuell", "aktuellen", "neue", "neueste", "neuste", "news", "nachrichten", "latest",
    "new", "the", "der", "die", "das", "und", "and", "von", "of", "mit", "with", "channel", "kanal",
    "videos", "video", "über", "about",
];

/// Words that must appear; filler words like „aktuelle“ only steer sorting.
pub fn key_words(query: &str) -> Vec<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let strong: Vec<String> = words
        .iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .cloned()
        .collect();
    if strong.is_empty() {
        words
    } else {
        strong
    }
}

pub fn wants_newest(query: &str) -> bool {
    let q = query.to_lowercase();
    ["aktuell", "neueste", "news", "nachrichten", "latest", "heute", "today", "diese woche"]
        .iter()
        .any(|w| q.contains(w))
}

/// The core term of a query plus well-known synonyms (German and English).
pub fn terms(query: &str) -> Vec<String> {
    let core = key_words(query).join(" ");
    if core.is_empty() {
        return Vec::new();
    }
    const GROUPS: &[&[&str]] = &[
        &["ai", "ki", "künstliche intelligenz", "artificial intelligence"],
        &["klimawandel", "klimakrise", "climate change"],
        &["raumfahrt", "space exploration", "nasa"],
    ];
    for group in GROUPS {
        if group.contains(&core.as_str()) {
            return group.iter().map(|s| (*s).to_owned()).collect();
        }
    }
    vec![core]
}

/// True when `term` occurs in `hay` as whole word(s).
pub fn has_term(hay: &str, term: &str) -> bool {
    if term.is_empty() {
        return false;
    }
    let hay = hay.to_lowercase();
    let mut from = 0;
    while let Some(pos) = hay[from..].find(term) {
        let start = from + pos;
        let end = start + term.len();
        let before_ok = hay[..start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after_ok = hay[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        from = start + term.len().max(1);
        while !hay.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

/// Very short German abbreviations are ordinary words elsewhere („ki“ in Hindi titles),
/// so they only count in German-looking text.
fn term_counts(text: &str, term: &str) -> bool {
    if !has_term(text, term) {
        return false;
    }
    if term.chars().count() > 2 || term == "ai" {
        return true;
    }
    let lower = format!(" {} ", text.to_lowercase());
    [
        "ä", "ö", "ü", "ß", " der ", " die ", " das ", " und ", " mit ", " von ", " für ", " ist ",
        " wie ", " was ", " neue ", " jetzt ", " im ", " zum ", " nachrichten", "deutsch", " auf ",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

/// 3 = term in title, 2 = in topic or channel name, 1 = only in the description, 0 = not at all.
pub fn score(film: &Film, terms: &[String]) -> u8 {
    let any = |s: &str| terms.iter().any(|t| term_counts(s, t));
    if any(&film.title) {
        3
    } else if any(&film.topic) {
        2
    } else if any(&film.description) {
        1
    } else {
        0
    }
}

/// Mixes the sources so the channel alternates (concert, doc, interview …).
pub fn interleave(groups: Vec<Vec<Film>>) -> Vec<Film> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let longest = groups.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for g in &groups {
            if let Some(f) = g.get(i) {
                if seen.insert(format!("t:{}", f.title.to_lowercase())) && seen.insert(format!("u:{}", f.url)) {
                    out.push(f.clone());
                }
            }
        }
    }
    out
}

/// Orders all candidates: strongest matches first, sources mixed; news strictly by date.
pub fn rank(groups: Vec<Vec<Film>>, terms: &[String], news: bool, limit: usize) -> Vec<Film> {
    if news {
        let mut all: Vec<Film> = groups.into_iter().flatten().collect();
        all.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        let mut seen = HashSet::new();
        all.retain(|f| seen.insert(format!("t:{}", f.title.to_lowercase())) && seen.insert(format!("u:{}", f.url)));
        all.truncate(limit);
        return all;
    }
    let mut out = Vec::new();
    for tier in [3u8, 2] {
        let tiered: Vec<Vec<Film>> = groups
            .iter()
            .map(|g| g.iter().filter(|f| score(f, terms) == tier).cloned().collect())
            .collect();
        out.extend(interleave(tiered));
    }
    let mut seen = HashSet::new();
    out.retain(|f| seen.insert(format!("t:{}", f.title.to_lowercase())) && seen.insert(format!("u:{}", f.url)));
    out.truncate(limit);
    out
}

/// What one collection run finds, before ranking.
struct Found {
    groups: Vec<Vec<Film>>,
    notes: Vec<String>,
    origin: HashMap<String, String>,
}

struct Sources {
    films: Option<Arc<Vec<Film>>>,
    archive: bool,
    youtube: bool,
    browser: String,
    tool: Option<std::path::PathBuf>,
}

fn collect(query: &str, news: bool, src: &Sources) -> Found {
    let terms = terms(query);
    let now = now_unix();
    let mut groups: Vec<Vec<Film>> = Vec::new();
    let mut notes = Vec::new();
    let mut origin = HashMap::new();
    let mut tag = |list: &[Film], label: &str| {
        for f in list {
            origin.insert(f.url.clone(), label.to_owned());
        }
    };
    if terms.is_empty() {
        return Found { groups, notes, origin };
    }

    // Mediathek: the term must be in the title or topic; descriptions only as a fallback.
    if let Some(films) = &src.films {
        let candidates = films
            .iter()
            .filter(|f| f.channel.as_ref() != youtube::CHANNEL && !f.live() && !f.trailer())
            .filter(|f| !news || f.timestamp >= now - NEWS_MAX_AGE_SECS);
        let mut strong: Vec<(u8, &Film)> = Vec::new();
        let mut weak: Vec<(u8, &Film)> = Vec::new();
        for f in candidates {
            match score(f, &terms) {
                0 => {}
                1 => weak.push((1, f)),
                s => strong.push((s, f)),
            }
        }
        // Mentions only in the description („… spielte mit Grateful Dead …“) are not enough.
        drop(weak);
        if news {
            strong.sort_by(|a, b| b.1.timestamp.cmp(&a.1.timestamp));
        } else {
            strong.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then(b.1.seconds.min(7200).cmp(&a.1.seconds.min(7200)))
                    .then(b.1.timestamp.cmp(&a.1.timestamp))
            });
        }
        let mut list: Vec<Film> = strong.into_iter().map(|(_, f)| f.clone()).collect();
        list.truncate(20);
        notes.push(format!("Mediathek: {}", list.len()));
        tag(&list, "Mediathek");
        groups.push(list);
    }

    let mut workers = Vec::new();
    // YouTube: exact phrase searches; news only from the last week.
    if let (true, Some(tool)) = (src.youtube, src.tool.clone()) {
        let targets: Vec<String> = if news {
            // One English and one German search (the second synonym is usually the German word).
            terms
                .iter()
                .take(2)
                .enumerate()
                .map(|(i, t)| {
                    let q = if i == 0 { format!("{t} news") } else { format!("{t} Nachrichten deutsch") };
                    youtube::recent_search_url(&q)
                })
                .collect()
        } else {
            let t = &terms[0];
            vec![
                format!("ytsearch20:\"{t}\""),
                format!("ytsearch12:\"{t}\" documentary"),
                format!("ytsearch12:\"{t}\" doku"),
                format!("ytsearch12:\"{t}\" interview"),
            ]
        };
        for target in targets {
            let tool = tool.clone();
            workers.push(thread::spawn(move || {
                (
                    "YouTube",
                    youtube::search_target(&tool, &target, if news { 2 } else { 3 })
                        .map(|items| items.into_iter().map(|i| (i.film, i.views)).collect::<Vec<_>>()),
                )
            }));
        }
    }
    if let (false, Some(tool)) = (src.browser.is_empty(), src.tool.clone()) {
        let browser = src.browser.clone();
        workers.push(thread::spawn(move || {
            (
                "Meine Abos",
                youtube::subscriptions(&tool, &browser, 80)
                    .map(|items| items.into_iter().map(|i| (i.film, i.views)).collect::<Vec<_>>()),
            )
        }));
    }
    // Internet Archive: historical material, so not for news.
    let archive_job = (src.archive && !news).then(|| {
        let clauses: Vec<String> = terms
            .iter()
            .map(|t| format!("title:(\"{t}\") OR subject:(\"{t}\") OR creator:(\"{t}\")"))
            .collect();
        let lucene = format!("({}) AND mediatype:(movies)", clauses.join(" OR "));
        thread::spawn(move || archive::fetch_search(&lucene, 0, "Internet Archive", 20))
    });
    if src.archive && news {
        notes.push("Internet Archive: bei News ausgelassen".into());
    }

    let mut youtube_lists: Vec<Vec<(Film, u64)>> = Vec::new();
    let mut abos: Vec<(Film, u64)> = Vec::new();
    for w in workers {
        match w.join() {
            Ok(("YouTube", Ok(list))) => youtube_lists.push(list),
            Ok(("Meine Abos", Ok(list))) => abos = list,
            Ok((label, Err(e))) => notes.push(format!("{label}: {e}")),
            _ => {}
        }
    }
    if src.youtube && src.tool.is_none() {
        notes.push("YouTube: yt-dlp fehlt (brew install yt-dlp)".into());
    }

    if !abos.is_empty() || !src.browser.is_empty() {
        let mut list: Vec<Film> = abos
            .into_iter()
            .map(|(f, _)| f)
            .filter(|f| score(f, &terms) >= 2)
            .take(20)
            .collect();
        for (rank, f) in list.iter_mut().enumerate() {
            f.timestamp = now - rank as i64 * 1200;
        }
        notes.push(format!("Meine YouTube-Abos: {}", list.len()));
        tag(&list, "Meine Abos");
        groups.insert(0, list);
    }

    if src.youtube {
        let mut merged: Vec<(Film, u64, usize)> = Vec::new();
        let mut seen = HashSet::new();
        // Interleave the result lists by rank so each search contributes its best hits.
        let longest = youtube_lists.iter().map(Vec::len).max().unwrap_or(0);
        for rank in 0..longest {
            for list in &youtube_lists {
                if let Some((f, views)) = list.get(rank) {
                    if seen.insert(f.url.clone()) {
                        merged.push((f.clone(), *views, merged.len()));
                    }
                }
            }
        }
        let mut list: Vec<(Film, u64, usize)> = merged
            .into_iter()
            .filter(|(f, _, _)| score(f, &terms) >= 2)
            .collect();
        if news {
            list.sort_by_key(|(_, _, pos)| *pos);
        } else {
            // Relevance first, then substantial pieces (concerts, docs, interviews), then popularity.
            list.sort_by(|a, b| {
                score(&b.0, &terms)
                    .cmp(&score(&a.0, &terms))
                    .then((b.0.seconds >= 600).cmp(&(a.0.seconds >= 600)))
                    .then(b.1.cmp(&a.1))
            });
        }
        let mut films: Vec<Film> = list.into_iter().map(|(f, _, _)| f).take(30).collect();
        if news {
            for (rank, f) in films.iter_mut().enumerate() {
                f.timestamp = now - 600 - rank as i64 * 1800;
            }
        }
        notes.push(format!("YouTube: {}", films.len()));
        tag(&films, "YouTube");
        groups.push(films);
    }

    if let Some(job) = archive_job {
        match job.join() {
            Ok(Ok(items)) => {
                // Keep only entries that really carry the term in title or description.
                let list: Vec<Film> = items
                    .iter()
                    .map(|i| i.to_card_film())
                    .filter(|f| {
                        // Title hit, or the description is clearly about it (mentioned at least twice).
                        let desc = f.description.to_lowercase();
                        score(f, &terms) >= 3
                            || terms.iter().any(|t| desc.matches(t.as_str()).count() >= 2)
                    })
                    .take(15)
                    .collect();
                notes.push(format!("Internet Archive: {}", list.len()));
                tag(&list, "Internet Archive");
                groups.push(list);
            }
            Ok(Err(e)) => notes.push(format!("Internet Archive: {e}")),
            Err(_) => {}
        }
    }
    Found { groups, notes, origin }
}

fn load_built(storage: &Path) -> HashMap<String, BuiltChannel> {
    fs::read(storage.join("channels.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<HashMap<String, BuiltChannel>>(&b).ok())
        .map(|mut map| {
            for built in map.values_mut() {
                for f in &mut built.films {
                    f.prepare();
                }
            }
            map
        })
        .unwrap_or_default()
}

fn save_built(storage: &Path, built: &HashMap<String, BuiltChannel>) {
    if storage.as_os_str().is_empty() {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(built) {
        let tmp = storage.join("channels.json.tmp");
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(tmp, storage.join("channels.json"));
        }
    }
}

fn origin_label(film: &Film, built: Option<&BuiltChannel>) -> String {
    built
        .and_then(|b| b.origin.get(&film.url).cloned())
        .unwrap_or_else(|| {
            if film.url.starts_with("ia:") {
                "Internet Archive".into()
            } else if youtube::is_youtube(&film.url) {
                "YouTube".into()
            } else {
                "Hinzugefügt".into()
            }
        })
}

/// Today's programme of a channel: films loop from the moment the channel was put together.
struct Schedule {
    films: Vec<Film>,
    live: usize,
    elapsed: u32,
}

impl App {
    pub fn channels_init(&mut self) {
        self.mychannels.built = load_built(&self.storage);
    }

    pub fn current_channel(&self) -> Option<&MyChannel> {
        self.profile.my_channels.get(self.mychannels.current)
    }

    /// Programmes of a channel in running order: hand-added first, removed ones left out.
    pub fn channel_films(&self, idx: usize) -> Vec<Film> {
        let Some(ch) = self.profile.my_channels.get(idx) else {
            return Vec::new();
        };
        let removed: HashSet<&str> = ch.removed.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        ch.pinned
            .iter()
            .chain(self.mychannels.built.get(&ch.name).map(|b| b.films.iter()).into_iter().flatten())
            .filter(|f| !removed.contains(f.url.as_str()) && !self.profile.hidden.contains(&f.url))
            .filter(|f| seen.insert(f.url.clone()))
            .cloned()
            .collect()
    }

    fn schedule(&self, idx: usize) -> Option<Schedule> {
        let films = self.channel_films(idx);
        if films.is_empty() {
            return None;
        }
        let ch = self.profile.my_channels.get(idx)?;
        let epoch = self.mychannels.built.get(&ch.name).map_or(0, |b| b.built_unix);
        let durations: Vec<i64> = films.iter().map(|f| i64::from(slot_secs(f))).collect();
        let total: i64 = durations.iter().sum();
        let mut offset = (now_unix() - epoch).rem_euclid(total.max(1));
        let mut live = 0;
        for (i, d) in durations.iter().enumerate() {
            if offset < *d {
                live = i;
                break;
            }
            offset -= d;
        }
        Some(Schedule {
            films,
            live,
            elapsed: offset as u32,
        })
    }

    pub fn open_channel(&mut self, ctx: &Context, idx: usize) {
        self.mychannels.current = idx;
        self.mychannels.editor_open = false;
        self.close_playback();
        self.go(Page::Channels);
        self.refresh_stale_channels(ctx);
    }

    /// Rebuilds channels whose content is old (news channels more often).
    pub fn refresh_stale_channels(&mut self, ctx: &Context) {
        let stale: Vec<MyChannel> = self
            .profile
            .my_channels
            .iter()
            .filter(|ch| {
                let limit = if ch.newest || wants_newest(&ch.query) {
                    NEWS_REBUILD_AFTER_SECS
                } else {
                    REBUILD_AFTER_SECS
                };
                self.mychannels
                    .built
                    .get(&ch.name)
                    .is_none_or(|b| {
                        b.version < BUILD_VERSION
                            || now_unix() - b.built_unix > limit
                            || b.films.is_empty()
                    })
            })
            .cloned()
            .collect();
        for ch in stale {
            self.build_channel(ctx, ch);
        }
    }

    fn sources_for(&self, ch: &MyChannel) -> Sources {
        Sources {
            films: (self.profile.sources.mediathek && ch.mediathek && !self.demo)
                .then(|| Arc::clone(&self.films)),
            archive: self.profile.sources.archive && ch.archive,
            youtube: self.profile.sources.youtube && ch.youtube,
            browser: if ch.subscriptions {
                self.profile.youtube_browser.clone()
            } else {
                String::new()
            },
            tool: self.youtube.tool.clone(),
        }
    }

    pub fn build_channel(&mut self, ctx: &Context, ch: MyChannel) {
        if self.mychannels.building.contains(&ch.name) || self.shot.is_some() {
            return;
        }
        self.mychannels.building.insert(ch.name.clone());
        self.status = format!("Kanal „{}“ wird zusammengestellt …", ch.name);
        let src = self.sources_for(&ch);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let news = ch.newest || wants_newest(&ch.query);
            let found = collect(&ch.query, news, &src);
            let films = rank(found.groups, &terms(&ch.query), news, 60);
            let built = BuiltChannel {
                version: BUILD_VERSION,
                built_unix: now_unix(),
                films,
                notes: found.notes,
                origin: found.origin,
            };
            let _ = tx.send(Event::ChannelBuilt(ch.name, built));
            ctx.request_repaint();
        });
    }

    pub fn channel_built(&mut self, name: String, built: BuiltChannel) {
        self.mychannels.building.remove(&name);
        self.status = format!("Kanal „{name}“: {} Beiträge", built.films.len());
        self.mychannels.built.insert(name, built);
        save_built(&self.storage, &self.mychannels.built);
    }

    /// Plays channel `idx` from programme `item` (optionally from `offset` seconds in)
    /// and keeps going from item to item.
    pub fn play_channel_at(&mut self, idx: usize, item: usize, offset: Option<f64>) {
        let films = self.channel_films(idx);
        let Some(name) = self.profile.my_channels.get(idx).map(|c| c.name.clone()) else {
            return;
        };
        let Some(first) = films.get(item).cloned() else {
            return;
        };
        let mut ordered = films[item..].to_vec();
        ordered.extend_from_slice(&films[..item]);
        self.mychannels.current = idx;
        self.mychannels.queue = Some((name, ordered));
        self.selected = Some(first.clone());
        self.selected_row = None;
        match offset {
            Some(secs) if !first.url.starts_with("ia:") => self.play_at(&first, Some(secs), None),
            _ => self.play(&first),
        }
    }

    pub fn play_channel(&mut self, name: &str, start: usize) {
        if let Some(idx) = self.profile.my_channels.iter().position(|c| c.name == name) {
            self.play_channel_at(idx, start, None);
        }
    }

    /// The film after `current_key` in the running channel.
    pub fn channel_next(&self, current_key: &str) -> Option<Film> {
        let (_, films) = self.mychannels.queue.as_ref()?;
        let pos = films.iter().position(|f| f.url == current_key)?;
        films.get(pos + 1).cloned()
    }

    fn remove_from_channel(&mut self, idx: usize, film: &Film) {
        if let Some(ch) = self.profile.my_channels.get_mut(idx) {
            ch.pinned.retain(|f| f.url != film.url);
            if !ch.removed.contains(&film.url) {
                ch.removed.push(film.url.clone());
            }
            self.status = format!("„{}“ aus „{}“ entfernt", film.title, ch.name);
            self.save();
        }
    }

    fn add_to_channel(&mut self, idx: usize, film: Film) {
        if let Some(ch) = self.profile.my_channels.get_mut(idx) {
            ch.removed.retain(|u| *u != film.url);
            if !ch.pinned.iter().any(|f| f.url == film.url) {
                self.status = format!("„{}“ zu „{}“ hinzugefügt", film.title, ch.name);
                ch.pinned.push(film);
                self.save();
            }
        }
    }

    pub fn channel_search_done(&mut self, results: Vec<(Film, String)>) {
        self.mychannels.add_busy = false;
        self.mychannels.add_note = results.is_empty().then(|| "Nichts Passendes gefunden.".to_owned());
        self.mychannels.add_results = results;
    }

    pub fn channel_link_done(&mut self, idx: usize, result: Result<Film, String>) {
        self.mychannels.add_busy = false;
        match result {
            Ok(film) => {
                self.mychannels.add_note = Some(format!("Hinzugefügt: {}", film.title));
                self.mychannels.add_link.clear();
                self.add_to_channel(idx, film);
            }
            Err(e) => self.mychannels.add_note = Some(e),
        }
    }

    fn start_add_search(&mut self, ctx: &Context, idx: usize) {
        let query = self.mychannels.add_query.trim().to_owned();
        if query.is_empty() || self.mychannels.add_busy {
            return;
        }
        let ch = self.profile.my_channels.get(idx).cloned().unwrap_or_default();
        let src = self.sources_for(&MyChannel {
            subscriptions: false,
            ..ch
        });
        self.mychannels.add_busy = true;
        self.mychannels.add_note = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let news = wants_newest(&query);
            let found = collect(&query, news, &src);
            let origin = found.origin.clone();
            let films = rank(found.groups, &terms(&query), news, 40);
            let results = films
                .into_iter()
                .map(|f| {
                    let label = origin.get(&f.url).cloned().unwrap_or_default();
                    (f, label)
                })
                .collect();
            let _ = tx.send(Event::ChannelSearchDone(results));
            ctx.request_repaint();
        });
    }

    fn start_add_link(&mut self, ctx: &Context, idx: usize) {
        let link = self.mychannels.add_link.trim().to_owned();
        if link.is_empty() || self.mychannels.add_busy {
            return;
        }
        let tool = self.youtube.tool.clone();
        self.mychannels.add_busy = true;
        self.mychannels.add_note = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let result = film_from_link(&link, tool.as_deref());
            let _ = tx.send(Event::ChannelLinkDone(idx, result));
            ctx.request_repaint();
        });
    }

    /// Deletes a channel; it can be brought back for a few seconds.
    pub fn delete_channel(&mut self, idx: usize) {
        if idx >= self.profile.my_channels.len() {
            return;
        }
        let ch = self.profile.my_channels.remove(idx);
        self.status = format!("Kanal „{}“ gelöscht", ch.name);
        self.mychannels.undo = Some((idx, ch, std::time::Instant::now()));
        self.mychannels.current = self.mychannels.current.min(self.profile.my_channels.len().saturating_sub(1));
        self.mychannels.adding = None;
        self.save();
    }

    fn undo_banner(&mut self, ui: &mut Ui, p: &Palette) {
        let Some((idx, ch, when)) = self.mychannels.undo.clone() else {
            return;
        };
        if when.elapsed().as_secs() >= 10 {
            self.mychannels.undo = None;
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        Frame::new()
            .fill(p.accent_tint)
            .corner_radius(8)
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(text(format!("Kanal „{}“ gelöscht", ch.name), 13., p.text));
                    if ui.link(text("Rückgängig", 13., p.accent).strong()).clicked() {
                        let at = idx.min(self.profile.my_channels.len());
                        self.profile.my_channels.insert(at, ch.clone());
                        self.mychannels.current = at;
                        self.mychannels.undo = None;
                        self.save();
                    }
                });
            });
        ui.add_space(6.);
    }

    pub fn channels_page(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let deterministic = self.shot.is_some();
        let (_, now_secs) = tv_guide::berlin_now(deterministic);
        self.undo_banner(ui, p);

        ui.horizontal(|ui| {
            ui.label(text("TV-Guide · Meine Kanäle", 29., p.text).family(art::heading()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(text(format!("{} Uhr", tv_guide::format_hhmm(now_secs)), 12., p.muted));
                if action(ui, p, "+ Neuer Kanal", true).clicked() {
                    self.mychannels.editor_open = !self.mychannels.editor_open;
                    self.mychannels.draft = MyChannel::default();
                }
            });
        });
        ui.add_space(8.);

        if self.mychannels.editor_open || self.profile.my_channels.is_empty() {
            self.channel_editor(ui, p);
            ui.add_space(10.);
            if self.profile.my_channels.is_empty() {
                return;
            }
        }
        if self.mychannels.current >= self.profile.my_channels.len() {
            self.mychannels.current = 0;
        }
        let current = self.mychannels.current;

        // 1. Now-playing panel of the selected channel (same layout as the Internet Archive guide).
        self.channel_now_panel(ui, p, current);
        ui.add_space(10.);

        if let Some(idx) = self.mychannels.adding {
            self.channel_add_panel(ui, p, idx);
            ui.add_space(10.);
        }

        // 2. Programme grid: every own channel is a row, swipe or use the slider to look ahead.
        ui.horizontal(|ui| {
            ui.label(text("Programm deiner Kanäle", 18., p.text).family(art::heading()));
            ui.label(text(
                "·  Klick auf Kanal wählt ihn · Klick auf Beitrag spielt ab hier · Rechtsklick: entfernen · + fügt hinzu",
                12.,
                p.muted,
            ));
        });
        ui.add_space(6.);
        let now = now_unix();
        let mut rows = Vec::new();
        for i in 0..self.profile.my_channels.len() {
            let name = self.profile.my_channels[i].name.clone();
            let built = self.mychannels.built.get(&name);
            let mut slots = Vec::new();
            if let Some(s) = self.schedule(i) {
                let n = s.films.len();
                let mut rel = -i64::from(s.elapsed);
                for k in 0..n.min(80) {
                    let idx = (s.live + k) % n;
                    let f = &s.films[idx];
                    let dur = slot_secs(f);
                    let start = (i64::from(now_secs) + rel).rem_euclid(86_400) as u32;
                    let end = (i64::from(now_secs) + rel + i64::from(dur)).rem_euclid(86_400) as u32;
                    let label = origin_label(f, built);
                    let fresh = if label == "YouTube" || label == "Meine Abos" || f.date.is_empty() {
                        label.clone()
                    } else {
                        format!("{label} · {}", f.date)
                    };
                    slots.push(CableSlot {
                        title: f.title.clone(),
                        subtitle: if f.topic.is_empty() { fresh } else { format!("{fresh} · {}", f.topic) },
                        description: collapse_whitespace(&f.description),
                        start_rel_secs: rel,
                        duration_secs: dur,
                        start_clock: tv_guide::format_hhmm(start),
                        end_clock: tv_guide::format_hhmm(end),
                        is_live: k == 0,
                        progress: if k == 0 { s.elapsed as f32 / dur as f32 } else { 0. },
                        remaining_mins: if k == 0 { (dur - s.elapsed.min(dur)).div_ceil(60) } else { 0 },
                        slot_index: idx,
                    });
                    rel += i64::from(dur);
                }
            }
            let _ = now;
            rows.push(CableRow {
                channel_idx: i,
                channel_number: i + 1,
                channel_name: if self.mychannels.building.contains(&name) {
                    format!("{name} …")
                } else {
                    name
                },
                slots,
                editable: true,
            });
        }
        match tv_guide::render_live_cable_grid(ui, p, "my_channels_grid", &rows, current, now_secs) {
            CableGridAction::TuneChannel(i) => {
                self.mychannels.current = i;
                if self.mychannels.adding.is_some() {
                    self.mychannels.adding = Some(i);
                }
            }
            CableGridAction::ExpandLive(i) => {
                if let Some(s) = self.schedule(i) {
                    self.play_channel_at(i, s.live, Some(f64::from(s.elapsed)));
                }
            }
            CableGridAction::OpenSlot { channel_idx, slot_index } => {
                self.play_channel_at(channel_idx, slot_index, None);
            }
            CableGridAction::DownloadSlot { channel_idx, slot_index } => {
                if let Some(f) = self.channel_films(channel_idx).get(slot_index).cloned() {
                    self.download(&ctx, &f);
                }
            }
            CableGridAction::RemoveSlot { channel_idx, slot_index } => {
                if let Some(f) = self.channel_films(channel_idx).get(slot_index).cloned() {
                    self.remove_from_channel(channel_idx, &f);
                }
            }
            CableGridAction::AddToChannel(i) => {
                self.mychannels.current = i;
                self.mychannels.adding = Some(i);
                self.mychannels.add_results.clear();
                self.mychannels.add_note = None;
            }
            CableGridAction::DeleteChannel(i) => self.delete_channel(i),
            CableGridAction::ChannelCommand(i, cmd) => match cmd {
                tv_guide::ChannelCommand::Rebuild => {
                    if let Some(ch) = self.profile.my_channels.get(i).cloned() {
                        self.build_channel(&ctx, ch);
                    }
                }
                tv_guide::ChannelCommand::Edit => {
                    if let Some(ch) = self.profile.my_channels.get(i).cloned() {
                        self.mychannels.draft = ch;
                        self.mychannels.editor_open = true;
                    }
                }
                tv_guide::ChannelCommand::MoveUp if i > 0 => {
                    self.profile.my_channels.swap(i, i - 1);
                    self.mychannels.current = i - 1;
                    self.save();
                }
                tv_guide::ChannelCommand::MoveDown if i + 1 < self.profile.my_channels.len() => {
                    self.profile.my_channels.swap(i, i + 1);
                    self.mychannels.current = i + 1;
                    self.save();
                }
                _ => {}
            },
            CableGridAction::None => {}
        }
    }

    fn channel_now_panel(&mut self, ui: &mut Ui, p: &Palette, idx: usize) {
        let ctx = ui.ctx().clone();
        let Some(ch) = self.profile.my_channels.get(idx).cloned() else {
            return;
        };
        let built = self.mychannels.built.get(&ch.name).cloned();
        let schedule = self.schedule(idx);
        let count = self.profile.my_channels.len();
        Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1., p.line))
            .corner_radius(10)
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    // Picture with play button.
                    let w = (ui.available_width() * 0.3).clamp(200., 330.);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, w * 9. / 16.), Sense::click());
                    let live_film = schedule.as_ref().map(|s| s.films[s.live].clone());
                    let painter = ui.painter().with_clip_rect(rect);
                    match live_film.as_ref().and_then(|f| self.previews.get(&ctx, f).cloned()) {
                        Some(tex) => preview::paint(&painter, rect, &tex),
                        None => art::channel_cover(
                            &painter,
                            rect,
                            &ch.name,
                            live_film.as_ref().map_or("", |f| f.topic.as_ref()),
                        ),
                    }
                    painter.circle_filled(
                        rect.center(),
                        22.,
                        if resp.hovered() { p.accent } else { p.accent.gamma_multiply(0.85) },
                    );
                    crate::ui::icons::Glyph::Play.paint(&painter, rect.center(), p.on_accent);
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.on_hover_text("Kanal live einschalten").clicked() {
                        if let Some(s) = &schedule {
                            self.play_channel_at(idx, s.live, Some(f64::from(s.elapsed)));
                        }
                    }
                    ui.add_space(16.);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            let badge = format!(
                                "● MEIN KANAL · CH {:02}{}",
                                idx + 1,
                                if ch.newest || wants_newest(&ch.query) { " · NEWS" } else { "" }
                            );
                            Frame::new()
                                .fill(p.accent_tint)
                                .stroke(Stroke::new(1., p.accent))
                                .corner_radius(6)
                                .inner_margin(Margin::symmetric(8, 3))
                                .show(ui, |ui| ui.label(text(badge, 11., p.accent).strong()));
                            ui.label(text(format!("{}  ·  Thema „{}“", ch.name, ch.query), 13., p.text));
                        });
                        match (&schedule, &live_film) {
                            (Some(s), Some(f)) => {
                                ui.label(text(&f.title, 22., p.text).family(art::heading()));
                                let dur = slot_secs(f);
                                let origin = origin_label(f, built.as_ref());
                                ui.label(text(
                                    format!(
                                        "{origin}{}  ·  {} Min.  ·  läuft seit {} Min. (noch {} Min.)",
                                        if f.topic.is_empty() { String::new() } else { format!(" · {}", f.topic) },
                                        dur / 60,
                                        s.elapsed / 60,
                                        (dur - s.elapsed.min(dur)).div_ceil(60)
                                    ),
                                    12.5,
                                    p.muted,
                                ));
                                if !f.description.is_empty() {
                                    let mut d: String = collapse_whitespace(&f.description).chars().take(220).collect();
                                    if f.description.chars().count() > 220 {
                                        d.push_str(" …");
                                    }
                                    ui.label(text(d, 13., p.text));
                                }
                                let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(480.), 4.), Sense::hover());
                                ui.painter().rect_filled(bar, 2, p.line);
                                ui.painter().rect_filled(
                                    Rect::from_min_size(bar.min, Vec2::new(bar.width() * s.elapsed as f32 / dur as f32, 4.)),
                                    2,
                                    p.accent,
                                );
                            }
                            _ => {
                                let busy = self.mychannels.building.contains(&ch.name);
                                ui.label(text(
                                    if busy { "Wird zusammengestellt …" } else { "Noch keine Beiträge. Thema allgemeiner fassen oder mit + hinzufügen." },
                                    16.,
                                    p.muted,
                                ));
                            }
                        }
                        ui.add_space(8.);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(s) = &schedule {
                                if action(ui, p, "▶  Live einschalten", true).clicked() {
                                    self.play_channel_at(idx, s.live, Some(f64::from(s.elapsed)));
                                }
                                if action(ui, p, "Von vorn", false).on_hover_text("Laufenden Beitrag von Anfang an").clicked() {
                                    self.play_channel_at(idx, s.live, None);
                                }
                            }
                            if count > 1 {
                                if action(ui, p, "‹ Kanal", false).clicked() {
                                    self.mychannels.current = (idx + count - 1) % count;
                                }
                                if action(ui, p, "Kanal ›", false).clicked() {
                                    self.mychannels.current = (idx + 1) % count;
                                }
                            }
                            if action(ui, p, "+ Beitrag", false).on_hover_text("Suchen oder Link einfügen").clicked() {
                                self.mychannels.adding = if self.mychannels.adding == Some(idx) { None } else { Some(idx) };
                                self.mychannels.add_results.clear();
                                self.mychannels.add_note = None;
                            }
                            let busy = self.mychannels.building.contains(&ch.name);
                            if action(ui, p, if busy { "Stellt zusammen …" } else { "Neu zusammenstellen" }, false).clicked() {
                                self.build_channel(&ctx, ch.clone());
                            }
                            if action(ui, p, "Bearbeiten", false).clicked() {
                                self.mychannels.draft = ch.clone();
                                self.mychannels.editor_open = true;
                            }
                            if action(ui, p, "Löschen", false).clicked() {
                                self.delete_channel(idx);
                            }
                        });
                        if let Some(b) = &built {
                            ui.label(text(b.notes.join(" · "), 11., p.muted));
                        }
                    });
                });
            });
        // „Als Nächstes“ line.
        if let Some(s) = &schedule {
            let n = s.films.len();
            if n > 1 {
                ui.add_space(8.);
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.line))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(text("Als Nächstes:", 12., p.muted));
                            let (_, now_secs) = tv_guide::berlin_now(self.shot.is_some());
                            let mut rel = i64::from(slot_secs(&s.films[s.live])) - i64::from(s.elapsed);
                            for k in 1..n.min(4) {
                                let i = (s.live + k) % n;
                                let f = &s.films[i];
                                let clock = tv_guide::format_hhmm((i64::from(now_secs) + rel).rem_euclid(86_400) as u32);
                                let short: String = f.title.chars().take(38).collect();
                                if ui
                                    .link(text(format!("{clock}  {short}"), 12., p.text))
                                    .on_hover_text("Ab hier abspielen")
                                    .clicked()
                                {
                                    self.play_channel_at(idx, i, None);
                                }
                                ui.label(text("·", 12., p.muted));
                                rel += i64::from(slot_secs(f));
                            }
                        });
                    });
            }
        }
    }

    fn channel_add_panel(&mut self, ui: &mut Ui, p: &Palette, idx: usize) {
        let ctx = ui.ctx().clone();
        let name = self.profile.my_channels.get(idx).map(|c| c.name.clone()).unwrap_or_default();
        p.panel_frame(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(text(format!("Beitrag zu „{name}“ hinzufügen"), 16., p.text).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::ui::widgets::glyph_button(ui, p, crate::ui::icons::Glyph::Close, "Ausblenden", false).clicked() {
                        self.mychannels.adding = None;
                    }
                });
            });
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.mychannels.add_query)
                        .hint_text("Suchen in Mediathek, YouTube, Internet Archive")
                        .desired_width(300.),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if action(ui, p, if self.mychannels.add_busy { "Sucht …" } else { "Suchen" }, true).clicked() || enter {
                    self.start_add_search(&ctx, idx);
                }
                ui.add_space(14.);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.mychannels.add_link)
                        .hint_text("oder Link: YouTube, archive.org, .mp4 …")
                        .desired_width(260.),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if action(ui, p, "Link hinzufügen", false).clicked() || enter {
                    self.start_add_link(&ctx, idx);
                }
            });
            if let Some(note) = &self.mychannels.add_note {
                ui.label(text(note, 12., p.muted));
            }
            if !self.mychannels.add_results.is_empty() {
                ui.add_space(6.);
                let mut add = None;
                ScrollArea::vertical().id_salt("ch_add_results").max_height(220.).show(ui, |ui| {
                    for (i, (f, origin)) in self.mychannels.add_results.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.small_button("+ Hinzufügen").clicked() {
                                add = Some(i);
                            }
                            ui.label(text(&f.title, 13., p.text).strong());
                            ui.label(text(
                                format!("{origin}{} · {} Min.", if f.topic.is_empty() { String::new() } else { format!(" · {}", f.topic) }, f.seconds / 60),
                                12.,
                                p.muted,
                            ));
                        });
                    }
                });
                if let Some(i) = add {
                    let (f, _) = self.mychannels.add_results.remove(i);
                    self.add_to_channel(idx, f);
                }
            }
        });
    }

    fn channel_editor(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        p.panel_frame(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Kanal erstellen oder bearbeiten", 17., p.text).strong());
            ui.label(text(
                "Beispiele: „Grateful Dead“ (Konzerte, Dokus, Interviews) oder „aktuelle AI News“ (nur Beiträge der letzten Tage, neueste zuerst).",
                12.,
                p.muted,
            ));
            ui.add_space(6.);
            let d = &mut self.mychannels.draft;
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut d.query).hint_text("Thema, Band, Person …").desired_width(260.));
                ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("Name (optional)").desired_width(180.));
            });
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                if chip(ui, p, "News: nur Aktuelles", d.newest).clicked() {
                    d.newest = !d.newest;
                }
                ui.add_space(10.);
                if chip(ui, p, "Mediathek", d.mediathek).clicked() {
                    d.mediathek = !d.mediathek;
                }
                if chip(ui, p, "Internet Archive", d.archive).clicked() {
                    d.archive = !d.archive;
                }
                if chip(ui, p, "YouTube", d.youtube).clicked() {
                    d.youtube = !d.youtube;
                }
                if chip(ui, p, "Meine YouTube-Abos", d.subscriptions).clicked() {
                    d.subscriptions = !d.subscriptions;
                }
            });
            if self.mychannels.draft.subscriptions && self.profile.youtube_browser.is_empty() {
                ui.label(text(
                    "Für die eigenen Abos in den Einstellungen unter „Quellen“ den Browser wählen, in dem du bei YouTube angemeldet bist.",
                    12.,
                    p.warning,
                ));
            }
            ui.add_space(6.);
            let query = self.mychannels.draft.query.trim().to_owned();
            ui.horizontal(|ui| {
                if action(ui, p, "Speichern und zusammenstellen", true).clicked() && !query.is_empty() {
                    let mut ch = self.mychannels.draft.clone();
                    ch.query = query.clone();
                    if ch.name.trim().is_empty() {
                        ch.name = query.clone();
                    }
                    let idx = match self.profile.my_channels.iter().position(|c| c.name == ch.name) {
                        Some(i) => {
                            self.profile.my_channels[i] = ch.clone();
                            i
                        }
                        None => {
                            self.profile.my_channels.push(ch.clone());
                            self.profile.my_channels.len() - 1
                        }
                    };
                    self.mychannels.built.remove(&ch.name);
                    self.mychannels.current = idx;
                    self.mychannels.editor_open = false;
                    self.save();
                    self.build_channel(&ctx, ch);
                }
                if !self.profile.my_channels.is_empty()
                    && crate::ui::widgets::glyph_button(ui, p, crate::ui::icons::Glyph::Close, "Ausblenden", false).clicked()
                {
                    self.mychannels.editor_open = false;
                }
            });
        });
    }

    /// Fictional sample channels for the screenshot check.
    pub fn channels_sample(&mut self) {
        let jazz = MyChannel {
            name: "Jazz-Abende".into(),
            query: "Jazz Konzert".into(),
            ..MyChannel::default()
        };
        let news = MyChannel {
            name: "AI News".into(),
            query: "aktuelle AI News".into(),
            newest: true,
            ..MyChannel::default()
        };
        let mut films: Vec<Film> = self.films.iter().take(4).cloned().collect();
        films.extend(self.youtube.items.iter().take(6).map(|i| i.film.clone()));
        let mut origin = HashMap::new();
        for (i, f) in films.iter().enumerate() {
            origin.insert(f.url.clone(), if i < 4 { "Mediathek".into() } else { "YouTube".into() });
        }
        let split = 4.min(films.len());
        let mixed = interleave(vec![films[..split].to_vec(), films[split..].to_vec()]);
        let now = now_unix();
        self.mychannels.built.insert(
            jazz.name.clone(),
            BuiltChannel {
                version: BUILD_VERSION,
                built_unix: now - 50 * 60,
                notes: vec!["Mediathek: 4".into(), "YouTube: 6".into(), "Beispiel".into()],
                films: mixed,
                origin: origin.clone(),
            },
        );
        let mut news_films: Vec<Film> = self.youtube.items.iter().skip(6).take(6).map(|i| i.film.clone()).collect();
        news_films.extend(self.films.iter().skip(4).take(3).cloned());
        self.mychannels.built.insert(
            news.name.clone(),
            BuiltChannel {
                version: BUILD_VERSION,
                built_unix: now - 20 * 60,
                notes: vec!["YouTube: 6".into(), "Mediathek: 3".into(), "Beispiel".into()],
                films: news_films,
                origin,
            },
        );
        self.profile.my_channels = vec![jazz, news];
    }
}

/// Turns a pasted link into a programme: YouTube video, archive.org item or a direct media file.
fn film_from_link(link: &str, tool: Option<&Path>) -> Result<Film, String> {
    let link = link.trim();
    if youtube::is_youtube(link) || link.contains("youtube.com/shorts/") {
        let tool = tool.ok_or("Für YouTube-Links wird yt-dlp benötigt (brew install yt-dlp).")?;
        return youtube::fetch_video(tool, link);
    }
    if let Some(rest) = link
        .strip_prefix("https://archive.org/details/")
        .or_else(|| link.strip_prefix("http://archive.org/details/"))
    {
        let id = rest.split(['/', '?', '#']).next().unwrap_or("");
        if id.is_empty() {
            return Err("archive.org-Link ohne Eintrag".into());
        }
        let mut f = Film {
            channel: Arc::from("Internet Archive"),
            topic: Arc::from("Internet Archive"),
            title: id.replace(['_', '-'], " "),
            url: format!("ia:{id}"),
            website: format!("https://archive.org/details/{id}"),
            seconds: 60 * 60,
            ..Film::default()
        };
        f.prepare();
        return Ok(f);
    }
    let path = link.split(['?', '#']).next().unwrap_or("").to_lowercase();
    if crate::net::is_web(link)
        && [".mp4", ".m3u8", ".m4v", ".mov", ".webm", ".mp3"].iter().any(|e| path.ends_with(e))
    {
        let name = path.rsplit('/').next().unwrap_or("Video").to_owned();
        let mut f = Film {
            channel: Arc::from("Link"),
            topic: Arc::from("Eigener Link"),
            title: name,
            url: link.to_owned(),
            website: link.to_owned(),
            seconds: 30 * 60,
            ..Film::default()
        };
        f.prepare();
        return Ok(f);
    }
    Err("Unterstützt: YouTube-Videos, archive.org/details/… oder direkte Videodateien (.mp4, .m3u8).".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(title: &str, topic: &str, desc: &str, ts: i64) -> Film {
        let mut f = Film {
            title: title.into(),
            topic: Arc::from(topic),
            description: desc.into(),
            url: format!("https://example.com/{title}"),
            timestamp: ts,
            ..Film::default()
        };
        f.prepare();
        f
    }

    #[test]
    fn terms_and_matching() {
        assert_eq!(key_words("aktuelle AI News"), vec!["ai"]);
        assert_eq!(terms("Grateful Dead"), vec!["grateful dead"]);
        assert!(terms("aktuelle AI News").contains(&"ki".to_owned()));
        assert!(wants_newest("aktuelle AI News"));
        assert!(!wants_newest("Grateful Dead"));
        assert!(has_term("Grateful Dead - Live at Winterland", "grateful dead"));
        assert!(!has_term("The Dead Weather (grateful for nothing)", "grateful dead"));
        assert!(!has_term("maintain the system", "ai"));
        assert!(has_term("Neue KI-Modelle von Google", "ki"));
    }

    #[test]
    fn title_hits_beat_description_mentions() {
        let t = terms("Grateful Dead");
        let a = film("Bob Dylan live", "Konzert", "mit Gästen von Grateful Dead", 0);
        let b = film("Grateful Dead: Long Strange Trip", "Doku", "", 0);
        assert_eq!(score(&a, &t), 1);
        assert_eq!(score(&b, &t), 3);
        let ranked = rank(vec![vec![a, b.clone()]], &t, false, 10);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].title, b.title);
    }

    #[test]
    fn news_sorted_by_date() {
        let t = terms("AI News");
        let old = film("KI im Alltag", "", "", 100);
        let new = film("Neue AI Modelle", "", "", 200);
        let ranked = rank(vec![vec![old], vec![new]], &t, true, 10);
        assert_eq!(ranked[0].title, "Neue AI Modelle");
    }

    #[test]
    fn interleave_alternates_sources() {
        let f = |t: &str| Film { title: t.into(), url: t.into(), ..Film::default() };
        let out = interleave(vec![vec![f("a1"), f("a2")], vec![f("b1")]]);
        let titles: Vec<_> = out.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, ["a1", "b1", "a2"]);
    }

    #[test]
    fn links_become_programmes() {
        let f = film_from_link("https://archive.org/details/night_of_the_living_dead", None).unwrap();
        assert_eq!(f.url, "ia:night_of_the_living_dead");
        let f = film_from_link("https://cdn.example.com/show/film.mp4", None).unwrap();
        assert_eq!(f.title, "film.mp4");
        assert!(film_from_link("https://example.com/page", None).is_err());
    }

    /// `cargo test -- --ignored channels_live --nocapture`
    #[test]
    #[ignore]
    fn channels_live() {
        for (query, news) in [("Grateful Dead", false), ("aktuelle AI News", true)] {
            let src = Sources {
                films: None,
                archive: true,
                youtube: true,
                browser: String::new(),
                tool: youtube::find_tool(),
            };
            let found = collect(query, news, &src);
            eprintln!("== {query}: {}", found.notes.join(" · "));
            let origin = found.origin.clone();
            let ranked = rank(found.groups, &terms(query), news, 60);
            for f in ranked.iter().take(14) {
                eprintln!(
                    "  [{}] {} · {} Min. · {}",
                    origin.get(&f.url).cloned().unwrap_or_default(),
                    f.title,
                    f.seconds / 60,
                    f.topic
                );
            }
            assert!(ranked.len() >= 8);
            assert!(ranked.iter().take(10).all(|f| score(f, &terms(query)) >= 2));
        }
    }
}

//! Mediathek TV-Guide:
//! 1. Chronological broadcast schedule ("Sendeplan") across channels by original broadcast date & time.
//! 2. Spelunkr-inspired 24/7 themed virtual channels ("24/7-Zappen") running on a live clock.

use crate::{
    art,
    catalog::{self, Film},
    preview,
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{chip, collapse_whitespace, icon_action, round_icon},
    },
    App,
};
use egui::{
    pos2, Align, Align2, Color32, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PX_PER_HOUR: f32 = 220.;
const CHANNEL_COL_WIDTH: f32 = 112.;
const ROW_HEIGHT: f32 = 64.;
const RULER_HEIGHT: f32 = 30.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuideMode {
    Schedule,
    Zap,
}

#[derive(Clone, Debug)]
pub struct DayInfo {
    pub date: String,
    pub day_num: i64,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct ScheduleSlot {
    pub film_index: usize,
    pub start_secs: u32,
    pub duration_secs: u32,
}

#[derive(Clone, Debug)]
pub struct ChannelScheduleRow {
    pub channel: String,
    pub slots: Vec<ScheduleSlot>,
}

#[derive(Clone, Debug)]
pub struct VirtualChannel {
    pub id: &'static str,
    pub number: usize,
    pub name: &'static str,
    pub tagline: &'static str,
    pub film_indices: Vec<usize>,
}

#[derive(Clone)]
pub struct LiveProgram {
    pub channel_idx: usize,
    pub channel_number: usize,
    pub channel_name: String,
    pub film: Film,
    pub elapsed_secs: u32,
    pub remaining_secs: u32,
    pub progress: f32,
    pub started_hhmm: String,
    pub ends_hhmm: String,
    pub up_next: Vec<(String, Film)>,
}

pub struct TvGuideState {
    pub mode: GuideMode,
    pub days: Vec<DayInfo>,
    pub selected_day: usize,
    pub day_rows: Vec<ChannelScheduleRow>,
    pub selected_film: Option<usize>,
    pub favorites_only: bool,
    pub schedule_query: String,
    pub scroll_to_hour: Option<f32>,
    pub virtual_channels: Vec<VirtualChannel>,
    pub active_channel: usize,
    pub zap_paused: bool,
    built_day: Option<String>,
    built_signature: (usize, usize, Option<String>, u64),
}

fn favorites_hash(favorites: &HashSet<String>) -> u64 {
    let mut sorted: Vec<&str> = favorites.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for s in sorted {
        for b in s.bytes() {
            h ^= u64::from(b.to_ascii_lowercase());
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl Default for TvGuideState {
    fn default() -> Self {
        Self {
            mode: GuideMode::Schedule,
            days: Vec::new(),
            selected_day: 0,
            day_rows: Vec::new(),
            selected_film: None,
            favorites_only: false,
            schedule_query: String::new(),
            scroll_to_hour: Some(19.75),
            virtual_channels: Vec::new(),
            active_channel: 0,
            zap_paused: false,
            built_day: None,
            built_signature: (0, 0, None, 0),
        }
    }
}

/// Converts a civil date (year, month 1..=12, day 1..=31) to days since Unix epoch (1970-01-01).
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of `days_from_civil`: returns `(year, month, day)`.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

/// Weekday index where 0 = Monday .. 6 = Sunday.
pub fn weekday_mon0(day_num: i64) -> usize {
    // 1970-01-01 was a Thursday (index 3).
    (day_num + 3).rem_euclid(7) as usize
}

pub fn weekday_short_de(day_num: i64) -> &'static str {
    const NAMES: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    NAMES[weekday_mon0(day_num)]
}

/// Parses `"DD.MM.YYYY"` into `(year, month, day)`.
pub fn parse_date_de(raw: &str) -> Option<(i32, u32, u32)> {
    let mut parts = raw.trim().split('.');
    let day: u32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let year: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if !(1990..=2100).contains(&year) {
        return None;
    }
    Some((year, month, day))
}

/// Parses `"HH:MM:SS"` or `"HH:MM"` into seconds since midnight (`0..86400`).
pub fn parse_time_secs(raw: &str) -> Option<u32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut parts = s.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let sec: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    if h >= 24 || m >= 60 || sec >= 60 {
        return None;
    }
    Some(h * 3600 + m * 60 + sec)
}

pub fn format_hhmm(secs: u32) -> String {
    let wrapped = secs % 86_400;
    format!("{:02}:{:02}", wrapped / 3600, (wrapped % 3600) / 60)
}

fn last_sunday_day(year: i32, month: u32, days_in_month: u32) -> i64 {
    let end = days_from_civil(year, month, days_in_month);
    let wd = weekday_mon0(end) as i64; // Mon=0 .. Sun=6
    let offset = (wd + 1) % 7; // Sun -> 0, Mon -> 1, ..., Sat -> 6
    end - offset
}

/// Returns the current Europe/Berlin (CET/CEST) `(day_num, secs_of_day)` in pure safe Rust.
pub fn berlin_now(deterministic: bool) -> (i64, u32) {
    if deterministic {
        return (days_from_civil(2026, 11, 30), 20 * 3600 + 28 * 60);
    }
    let utc = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    berlin_from_unix(utc)
}

pub fn berlin_from_unix(utc_secs: i64) -> (i64, u32) {
    let utc_days = utc_secs.div_euclid(86_400);
    let (year, _, _) = civil_from_days(utc_days);
    let dst_start = last_sunday_day(year, 3, 31) * 86_400 + 3600; // Last Sun March 01:00 UTC
    let dst_end = last_sunday_day(year, 10, 31) * 86_400 + 3600; // Last Sun Oct 01:00 UTC
    let offset = if utc_secs >= dst_start && utc_secs < dst_end {
        7200
    } else {
        3600
    };
    let local = utc_secs + offset;
    (local.div_euclid(86_400), local.rem_euclid(86_400) as u32)
}

fn channel_priority(channel: &str, favorites: &HashSet<String>) -> (usize, usize, String) {
    if favorites
        .iter()
        .any(|fav| fav.eq_ignore_ascii_case(channel))
    {
        return (0, 0, channel.to_lowercase());
    }
    const MAJOR: [&str; 18] = [
        "ARD",
        "ZDF",
        "ARTE.DE",
        "ARTE",
        "3Sat",
        "3sat",
        "BR",
        "NDR",
        "WDR",
        "SWR",
        "MDR",
        "HR",
        "RBB",
        "PHOENIX",
        "KiKA",
        "SRF",
        "ORF",
        "ARD-alpha",
    ];
    if let Some(pos) = MAJOR
        .iter()
        .position(|name| name.eq_ignore_ascii_case(channel))
    {
        return (1, pos, channel.to_lowercase());
    }
    (2, 0, channel.to_lowercase())
}

fn deterministic_rank(day_num: i64, channel_idx: usize, film_index: usize) -> u64 {
    let mut x = (day_num as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ ((channel_idx as u64).wrapping_add(1)).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (film_index as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

pub type LiveSlotIndices = (usize, u32, u32, Vec<(usize, u32)>);

/// Computes the exact currently airing item + upcoming schedule for any playlist on a live clock.
#[cfg(test)]
pub fn compute_live_slot_indices(
    durations: &[u32],
    secs_of_day: u32,
) -> Option<LiveSlotIndices> {
    compute_live_slot_indices_inner(durations, secs_of_day, None)
}

/// Same as `compute_live_slot_indices`, but keeps appending upcoming items (wrapping around the
/// playlist) until at least `horizon_secs` of future broadcast time is covered (up to 24 slots).
pub fn compute_live_slot_indices_for_window(
    durations: &[u32],
    secs_of_day: u32,
    horizon_secs: u32,
) -> Option<LiveSlotIndices> {
    compute_live_slot_indices_inner(durations, secs_of_day, Some(horizon_secs))
}

fn compute_live_slot_indices_inner(
    durations: &[u32],
    secs_of_day: u32,
    horizon_secs: Option<u32>,
) -> Option<LiveSlotIndices> {
    if durations.is_empty() {
        return None;
    }
    let slot_durs: Vec<u32> = durations.iter().map(|&s| s.max(300)).collect();
    let total: u64 = slot_durs.iter().map(|&d| u64::from(d)).sum();
    if total == 0 {
        return None;
    }
    let pos = (u64::from(secs_of_day) % total) as u32;
    let mut cursor = 0u32;
    let mut current_idx = 0usize;
    let mut elapsed = 0u32;
    let mut remaining = 0u32;
    for (idx, &dur) in slot_durs.iter().enumerate() {
        if pos < cursor + dur {
            current_idx = idx;
            elapsed = pos - cursor;
            remaining = dur - elapsed;
            break;
        }
        cursor += dur;
    }
    let mut up_next = Vec::new();
    let mut next_clock = secs_of_day.saturating_add(remaining);
    if let Some(horizon) = horizon_secs {
        let mut covered = u64::from(remaining);
        for step in 1..=24 {
            if step > 4 && covered >= u64::from(horizon) {
                break;
            }
            if step > slot_durs.len().saturating_sub(1) && covered >= u64::from(horizon) {
                break;
            }
            let idx = (current_idx + step) % slot_durs.len();
            up_next.push((idx, next_clock % 86_400));
            let d = slot_durs[idx];
            next_clock = next_clock.saturating_add(d);
            covered += u64::from(d);
        }
    } else {
        let max_next = slot_durs.len().saturating_sub(1).min(4);
        for step in 1..=max_next {
            let idx = (current_idx + step) % slot_durs.len();
            up_next.push((idx, next_clock % 86_400));
            next_clock = next_clock.saturating_add(slot_durs[idx]);
        }
    }
    Some((current_idx, elapsed, remaining, up_next))
}

impl TvGuideState {
    #[allow(clippy::too_many_arguments)]
    pub fn ensure_ready(
        &mut self,
        films: &[Film],
        active_country: Option<&str>,
        hidden: &HashSet<String>,
        favorites: &HashSet<String>,
        follows: &[(String, String)],
        saved: &HashMap<String, Film>,
        deterministic: bool,
    ) {
        let sig = (
            films.len(),
            hidden.len(),
            active_country.map(str::to_owned),
            favorites_hash(favorites),
        );
        if self.built_signature != sig {
            self.built_signature = sig;
            self.rebuild_index(
                films,
                active_country,
                hidden,
                favorites,
                follows,
                saved,
                deterministic,
            );
        }
        let wanted_day = self.days.get(self.selected_day).map(|d| d.date.clone());
        if self.built_day != wanted_day {
            self.built_day = wanted_day;
            self.rebuild_day_rows(films, active_country, hidden, favorites);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_index(
        &mut self,
        films: &[Film],
        active_country: Option<&str>,
        hidden: &HashSet<String>,
        favorites: &HashSet<String>,
        follows: &[(String, String)],
        saved: &HashMap<String, Film>,
        deterministic: bool,
    ) {
        let (today_day, _) = berlin_now(deterministic);
        let mut day_counts: HashMap<i64, (String, usize)> = HashMap::new();
        for film in films {
            if hidden.contains(&film.url)
                || film.trailer()
                || film.audio_description()
                || film.sign_language()
                || film.live()
            {
                continue;
            }
            if active_country.is_some_and(|c| !film.available_in(c)) {
                continue;
            }
            if parse_time_secs(&film.time).is_none() {
                continue;
            }
            let Some((y, m, d)) = parse_date_de(&film.date) else {
                continue;
            };
            let day_num = days_from_civil(y, m, d);
            // Ignore far-future schedule placeholders (> 1 day ahead).
            if !deterministic && day_num > today_day + 1 {
                continue;
            }
            let entry = day_counts
                .entry(day_num)
                .or_insert_with(|| (film.date.clone(), 0));
            entry.1 += 1;
        }
        let mut days: Vec<DayInfo> = day_counts
            .into_iter()
            .map(|(day_num, (date, count))| DayInfo {
                date,
                day_num,
                count,
            })
            .collect();
        let prev_day_num = self.days.get(self.selected_day).map(|d| d.day_num);
        days.sort_by_key(|d| std::cmp::Reverse(d.day_num));
        days.truncate(60);
        self.days = days;
        self.selected_day = prev_day_num
            .and_then(|dn| self.days.iter().position(|d| d.day_num == dn))
            .unwrap_or_else(|| self.days.iter().position(|d| d.count >= 6).unwrap_or(0));
        self.built_day = None;
        if let Some(sel) = self.selected_film {
            if films.get(sel).is_none_or(|f| hidden.contains(&f.url)) {
                self.selected_film = None;
            }
        }
        self.rebuild_virtual_channels(
            films,
            active_country,
            hidden,
            favorites,
            follows,
            saved,
            today_day,
        );
    }

    fn rebuild_day_rows(
        &mut self,
        films: &[Film],
        active_country: Option<&str>,
        hidden: &HashSet<String>,
        favorites: &HashSet<String>,
    ) {
        self.day_rows.clear();
        let Some(target_date) = self.days.get(self.selected_day).map(|d| d.date.as_str()) else {
            return;
        };
        let mut by_channel: HashMap<String, Vec<ScheduleSlot>> = HashMap::new();
        for (idx, film) in films.iter().enumerate() {
            if film.date != target_date {
                continue;
            }
            if hidden.contains(&film.url)
                || film.trailer()
                || film.audio_description()
                || film.sign_language()
                || film.live()
            {
                continue;
            }
            if active_country.is_some_and(|c| !film.available_in(c)) {
                continue;
            }
            let Some(start_secs) = parse_time_secs(&film.time) else {
                continue;
            };
            by_channel
                .entry(film.channel.to_string())
                .or_default()
                .push(ScheduleSlot {
                    film_index: idx,
                    start_secs,
                    duration_secs: film.seconds.max(15 * 60),
                });
        }
        let mut rows: Vec<ChannelScheduleRow> = by_channel
            .into_iter()
            .map(|(channel, mut slots)| {
                slots.sort_by_key(|s| (s.start_secs, std::cmp::Reverse(s.duration_secs)));
                // Deduplicate identical start times on the same channel (keep the longest primary show).
                let mut clean: Vec<ScheduleSlot> = Vec::with_capacity(slots.len());
                for slot in slots {
                    if let Some(prev) = clean.last() {
                        if slot.start_secs < prev.start_secs + 120 {
                            continue;
                        }
                    }
                    clean.push(slot);
                }
                ChannelScheduleRow {
                    channel,
                    slots: clean,
                }
            })
            .collect();
        rows.sort_by_key(|row| channel_priority(&row.channel, favorites));
        self.day_rows = rows;
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_virtual_channels(
        &mut self,
        films: &[Film],
        active_country: Option<&str>,
        hidden: &HashSet<String>,
        favorites: &HashSet<String>,
        follows: &[(String, String)],
        saved: &HashMap<String, Film>,
        day_num: i64,
    ) {
        struct ChannelSpec {
            id: &'static str,
            name: &'static str,
            tagline: &'static str,
            keywords: &'static [&'static str],
            min_secs: u32,
            max_secs: u32,
        }
        const SPECS: &[ChannelSpec] = &[
            ChannelSpec {
                id: "doku",
                name: "Doku 24/7",
                tagline: "Dokumentationen, Reportagen & Hintergründe",
                keywords: &[
                    "doku",
                    "dokumentation",
                    "reportage",
                    "terra x",
                    "story",
                    "37 grad",
                    "die nordstory",
                    "arte",
                ],
                min_secs: 20 * 60,
                max_secs: 180 * 60,
            },
            ChannelSpec {
                id: "krimi",
                name: "Krimi & Spannung",
                tagline: "Tatort, Thriller & Ermittlungen rund um die Uhr",
                keywords: &[
                    "krimi",
                    "tatort",
                    "polizeiruf",
                    "thriller",
                    "kommissar",
                    "ermittl",
                    "mord",
                    "wilsberg",
                    "barnaby",
                ],
                min_secs: 35 * 60,
                max_secs: 180 * 60,
            },
            ChannelSpec {
                id: "natur",
                name: "Natur & Reisen",
                tagline: "Wildnis, Alpen, Ozeane & Länderporträts",
                keywords: &[
                    "natur",
                    "reisen",
                    "wildnis",
                    "alpen",
                    "ozean",
                    "meer",
                    "tiere",
                    "erlebnis erde",
                    "wunderschön",
                    "fluss",
                ],
                min_secs: 20 * 60,
                max_secs: 150 * 60,
            },
            ChannelSpec {
                id: "wissen",
                name: "Wissen & Technik",
                tagline: "Wissenschaft, Klima, Kosmos & Zukunft",
                keywords: &[
                    "wissen",
                    "quarks",
                    "lesch",
                    "wissenschaft",
                    "technik",
                    "klima",
                    "weltraum",
                    "nano",
                    "zukunft",
                    "forschung",
                ],
                min_secs: 15 * 60,
                max_secs: 150 * 60,
            },
            ChannelSpec {
                id: "kultur",
                name: "Kultur & Musik",
                tagline: "Kunst, Konzerte, Kino & Bühnenkunst",
                keywords: &[
                    "kultur",
                    "musik",
                    "kunst",
                    "jazz",
                    "klassik",
                    "theater",
                    "kino",
                    "literatur",
                    "tracks",
                    "gemälde",
                ],
                min_secs: 20 * 60,
                max_secs: 180 * 60,
            },
            ChannelSpec {
                id: "geschichte",
                name: "Geschichte",
                tagline: "Zeitgeschichte, Epochen & historische Entdeckungen",
                keywords: &[
                    "geschichte",
                    "histor",
                    "jahrhundert",
                    "zeitgeschichte",
                    "entdeckung",
                    "antike",
                    "mittelalter",
                    "weltkrieg",
                ],
                min_secs: 20 * 60,
                max_secs: 180 * 60,
            },
            ChannelSpec {
                id: "reportage",
                name: "Reportage & Doku",
                tagline: "Tiefgehende Reportagen, Hintergründe & Gesellschaft",
                keywords: &[
                    "reportage",
                    "doku",
                    "37 grad",
                    "story",
                    "panorama",
                    "monitor",
                    "y-kollektiv",
                    "strg_f",
                    "die story",
                ],
                min_secs: 20 * 60,
                max_secs: 150 * 60,
            },
            ChannelSpec {
                id: "satire",
                name: "Satire & Kabarett",
                tagline: "Politische Satire, Kabarett & feiner Humor",
                keywords: &[
                    "satire",
                    "kabarett",
                    "extra 3",
                    "heute-show",
                    "anstalt",
                    "comedy",
                    "sketch",
                    "humor",
                    "quer",
                    "nuhr",
                ],
                min_secs: 15 * 60,
                max_secs: 120 * 60,
            },
            ChannelSpec {
                id: "sport",
                name: "Sport & Abenteuer",
                tagline: "Sportdokus, Bergwelt, Expeditionen & Bewegung",
                keywords: &[
                    "sport",
                    "fußball",
                    "olympia",
                    "berg",
                    "gipfel",
                    "expedition",
                    "abenteuer",
                    "radsport",
                    "ski",
                    "tennis",
                ],
                min_secs: 15 * 60,
                max_secs: 180 * 60,
            },
            ChannelSpec {
                id: "familie",
                name: "Familie & Kinder",
                tagline: "Märchen, Wissenssendungen & Familienprogramm",
                keywords: &[
                    "märchen",
                    "maus",
                    "löwenzahn",
                    "checker",
                    "kinder",
                    "familie",
                    "kika",
                    "wissen macht ah",
                    "sandmännchen",
                ],
                min_secs: 8 * 60,
                max_secs: 120 * 60,
            },
            ChannelSpec {
                id: "kurz",
                name: "Kurz & Gut",
                tagline: "Kompakte Beiträge bis 30 Minuten für zwischendurch",
                keywords: &[],
                min_secs: 6 * 60,
                max_secs: 30 * 60,
            },
            ChannelSpec {
                id: "spielfilm",
                name: "Spielfilm & Drama",
                tagline: "Lange Filme & Serien-Highlights ab 75 Minuten",
                keywords: &[],
                min_secs: 75 * 60,
                max_secs: 240 * 60,
            },
        ];

        let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); SPECS.len()];
        let mut topic_counts: Vec<HashMap<String, usize>> = vec![HashMap::new(); SPECS.len()];
        let mut personal: Vec<usize> = Vec::new();
        let mut personal_topics: HashMap<String, usize> = HashMap::new();
        let follow_topics: Vec<(String, String)> = follows
            .iter()
            .map(|(ch, tp)| (ch.clone(), tp.to_lowercase()))
            .collect();
        let saved_urls: HashSet<&str> = saved.keys().map(String::as_str).collect();
        let fav_lower: HashSet<String> = favorites.iter().map(|s| s.to_lowercase()).collect();

        // Scan up to 45,000 most recent broadcasts to build diverse 24/7 lineups in a few milliseconds.
        for (idx, film) in films.iter().enumerate().take(45_000) {
            if hidden.contains(&film.url)
                || film.trailer()
                || film.audio_description()
                || film.sign_language()
                || film.live()
                || film.seconds < 5 * 60
            {
                continue;
            }
            if active_country.is_some_and(|c| !film.available_in(c)) {
                continue;
            }
            if !catalog::is_web(film.quality(0)) && !film.url.starts_with("demo:") {
                continue;
            }

            // Personal channel: follows, saved bookmarks, or favorite channels.
            if personal.len() < 40 {
                let matches_personal = saved_urls.contains(film.url.as_str())
                    || follow_topics
                        .iter()
                        .any(|(ch, tp)| film.matches_subscription_lower(ch, tp))
                    || (!fav_lower.is_empty()
                        && fav_lower.contains(&film.channel.to_lowercase())
                        && film.seconds >= 20 * 60);
                if matches_personal {
                    let count = personal_topics
                        .entry(film.topic_lower().to_owned())
                        .or_insert(0);
                    if *count < 3 {
                        *count += 1;
                        personal.push(idx);
                    }
                }
            }

            let topic = film.topic_lower();
            let title = film.title_lower();
            let is_daily_news_or_mag = [
                "kaffee oder tee",
                "aktuell",
                "tagesschau",
                "tagesthemen",
                "heute journal",
                "heute in ",
                "heute -",
                "nachrichten",
                "wetter",
                "br24",
                "abendschau",
                "lokalzeit",
                "landesschau",
                "hessenschau",
                "nordmagazin",
                "sendung vom",
                "hier und heute",
                "wir in bayern",
                "mein nachmittag",
            ]
            .iter()
            .any(|bad| topic.contains(bad) || title.contains(bad));

            for (ch_i, spec) in SPECS.iter().enumerate() {
                if buckets[ch_i].len() >= 36 {
                    continue;
                }
                if film.seconds < spec.min_secs || film.seconds > spec.max_secs {
                    continue;
                }
                if is_daily_news_or_mag && spec.id != "kurz" {
                    continue;
                }
                // Match genre keywords strictly against topic + title (not incidental words in long descriptions).
                let kw_ok = spec.keywords.is_empty()
                    || spec
                        .keywords
                        .iter()
                        .any(|kw| topic.contains(kw) || title.contains(kw));
                if !kw_ok {
                    continue;
                }
                let count = topic_counts[ch_i]
                    .entry(film.topic_lower().to_owned())
                    .or_insert(0);
                if *count >= 2 {
                    continue;
                }
                *count += 1;
                buckets[ch_i].push(idx);
            }
            if buckets.iter().all(|b| b.len() >= 36) && personal.len() >= 40 {
                break;
            }
        }

        let mut channels = Vec::new();
        let mut number = 1usize;
        if !personal.is_empty() {
            personal.sort_by_key(|&i| deterministic_rank(day_num, 99, i));
            channels.push(VirtualChannel {
                id: "mein-kanal",
                number,
                name: "Mein Kanal",
                tagline: "Dein persönlicher Mix aus Abos, Merkliste & Lieblingssendern",
                film_indices: personal,
            });
            number += 1;
        }
        for (spec_idx, spec) in SPECS.iter().enumerate() {
            let mut list = std::mem::take(&mut buckets[spec_idx]);
            if list.is_empty() {
                continue;
            }
            list.sort_by_key(|&i| deterministic_rank(day_num, spec_idx, i));
            channels.push(VirtualChannel {
                id: spec.id,
                number,
                name: spec.name,
                tagline: spec.tagline,
                film_indices: list,
            });
            number += 1;
        }
        self.virtual_channels = channels;
        if self.active_channel >= self.virtual_channels.len() {
            self.active_channel = 0;
        }
    }

    pub fn live_program(
        &self,
        channel_idx: usize,
        films: &[Film],
        deterministic: bool,
    ) -> Option<LiveProgram> {
        let ch = self.virtual_channels.get(channel_idx)?;
        let durations: Vec<u32> = ch
            .film_indices
            .iter()
            .filter_map(|&i| films.get(i).map(|f| f.seconds.max(300)))
            .collect();
        let (_, secs_of_day) = berlin_now(deterministic);
        let (slot_pos, elapsed, remaining, next_slots) =
            compute_live_slot_indices_for_window(&durations, secs_of_day, 7_200)?;
        let film_idx = *ch.film_indices.get(slot_pos)?;
        let film = films.get(film_idx)?.clone();
        let total = elapsed + remaining;
        let progress = (elapsed as f32 / total.max(1) as f32).clamp(0., 1.);
        let started = (secs_of_day + 86_400 - (elapsed % 86_400)) % 86_400;
        let ends = (secs_of_day + remaining) % 86_400;
        let up_next = next_slots
            .into_iter()
            .filter_map(|(pos, clock_secs)| {
                let f = films.get(*ch.film_indices.get(pos)?)?.clone();
                Some((format_hhmm(clock_secs), f))
            })
            .collect();
        Some(LiveProgram {
            channel_idx,
            channel_number: ch.number,
            channel_name: ch.name.to_owned(),
            film,
            elapsed_secs: elapsed,
            remaining_secs: remaining,
            progress,
            started_hhmm: format_hhmm(started),
            ends_hhmm: format_hhmm(ends),
            up_next,
        })
    }
}

impl App {
    pub fn tv_guide_page(&mut self, ui: &mut Ui, p: &Palette, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        let deterministic = self.shot.is_some();
        let active_country = self.active_country().map(str::to_owned);
        self.tv_guide.ensure_ready(
            &self.films,
            active_country.as_deref(),
            &self.profile.hidden,
            &self.profile.favorites,
            &self.profile.follows,
            &self.profile.saved,
            deterministic,
        );

        // Refresh live progress every few seconds when in 24/7 Zappen mode.
        if self.tv_guide.mode == GuideMode::Zap && !deterministic {
            ctx.request_repaint_after(Duration::from_secs(5));
        }

        let (_, now_secs) = berlin_now(deterministic);

        // Row 1: Unified top bar — Title + Mode Switch on the left; Filter, Favorites & Clock on the right.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10., 6.);
            ui.label(text("TV-Guide", 24., p.text).family(art::heading()));
            segmented_group(ui, p, |ui| {
                for (mode, label) in [
                    (GuideMode::Schedule, "Sendeplan"),
                    (GuideMode::Zap, "24/7-Zappen"),
                ] {
                    if segment_button(ui, p, label, self.tv_guide.mode == mode, true).clicked() {
                        self.tv_guide.mode = mode;
                    }
                }
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                ui.label(text(format!("{} Uhr", format_hhmm(now_secs)), 12., p.muted));

                if self.tv_guide.mode == GuideMode::Schedule && !self.tv_guide.days.is_empty() {
                    // Compact inline search pill using the right-hand space cleanly.
                    Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(1., p.line))
                        .corner_radius(17)
                        .inner_margin(Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                ui.add_sized(
                                    Vec2::new(165., 26.),
                                    egui::TextEdit::singleline(&mut self.tv_guide.schedule_query)
                                        .frame(Frame::NONE)
                                        .hint_text("Im Tag filtern …"),
                                );
                                if !self.tv_guide.schedule_query.is_empty()
                                    && segment_button(ui, p, "×", false, true)
                                        .on_hover_text("Filter leeren")
                                        .clicked()
                                {
                                    self.tv_guide.schedule_query.clear();
                                }
                            });
                        });

                    if !self.profile.favorites.is_empty()
                        && chip(ui, p, "★ Bevorzugte", self.tv_guide.favorites_only)
                            .on_hover_text("Nur bevorzugte Sender aus den Einstellungen im Sendeplan zeigen")
                            .clicked()
                    {
                        self.tv_guide.favorites_only = !self.tv_guide.favorites_only;
                    }
                }
            });
        });
        ui.add_space(6.);

        match self.tv_guide.mode {
            GuideMode::Schedule => self.tv_guide_schedule(ui, p, deterministic),
            GuideMode::Zap => self.tv_guide_zap(ui, p, frame, deterministic),
        }
    }

    fn tv_guide_schedule(&mut self, ui: &mut Ui, p: &Palette, deterministic: bool) {
        if self.tv_guide.days.is_empty() {
            ui.add_space(16.);
            ui.label(text(
                "Für den Sendeplan werden Sendungen mit Datum und Uhrzeit benötigt. Lade zuerst eine Filmliste.",
                14.,
                p.muted,
            ));
            return;
        }

        let (today_day, now_secs) = berlin_now(deterministic);

        // Row 2: Single full-width time bar — Chronological Days (oldest -> newest) on left, Time Jumps on right.
        let visible_day_indices =
            chronological_day_window(self.tv_guide.days.len(), self.tv_guide.selected_day, 5);
        let can_older = self.tv_guide.selected_day + 1 < self.tv_guide.days.len();
        let can_newer = self.tv_guide.selected_day > 0;
        let current = self.tv_guide.selected_day;
        let day_label = |info: &DayInfo| -> String {
            let (_, m, d) = civil_from_days(info.day_num);
            let short = format!("{d:02}.{m:02}.");
            if info.day_num == today_day {
                format!("Heute · {short}")
            } else if info.day_num == today_day - 1 {
                format!("Gestern · {short}")
            } else {
                format!("{} {short}", weekday_short_de(info.day_num))
            }
        };

        let wide_bar = ui.available_width() >= 860.;
        let render_days = |ui: &mut Ui, tv: &mut TvGuideState| {
            segmented_group(ui, p, |ui| {
                if segment_button(ui, p, "‹", false, can_older)
                    .on_hover_text("Einen Tag zurück")
                    .clicked()
                {
                    tv.selected_day += 1;
                    tv.selected_film = None;
                }
                for &i in &visible_day_indices {
                    let lbl = day_label(&tv.days[i]);
                    if segment_button(ui, p, &lbl, i == current, true).clicked() {
                        tv.selected_day = i;
                        tv.selected_film = None;
                    }
                }
                if segment_button(ui, p, "›", false, can_newer)
                    .on_hover_text("Einen Tag weiter")
                    .clicked()
                {
                    tv.selected_day -= 1;
                    tv.selected_film = None;
                }
            });
        };
        let time_presets = [
            ("08:00", "Morgens (08:00 Uhr)", 7.75f32),
            ("14:00", "Nachmittag (14:00 Uhr)", 13.75),
            ("18:00", "Vorabend (18:00 Uhr)", 17.75),
            ("20:15", "Primetime (20:15 Uhr)", 19.75),
            ("22:30", "Spätabend (22:30 Uhr)", 22.0),
        ];
        let trigger_now = |tv: &mut TvGuideState| {
            let is_today_selected = tv
                .days
                .get(tv.selected_day)
                .is_some_and(|d| d.day_num == today_day);
            if !is_today_selected {
                if let Some(today_idx) = tv.days.iter().position(|d| d.day_num == today_day) {
                    tv.selected_day = today_idx;
                    tv.selected_film = None;
                }
            }
            tv.scroll_to_hour = Some((now_secs as f32 / 3600. - 0.5).clamp(0., 21.));
        };
        let render_times = |ui: &mut Ui, tv: &mut TvGuideState, rtl: bool| {
            Frame::new()
                .fill(p.input_well)
                .stroke(Stroke::new(1., p.line))
                .corner_radius(19)
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    if rtl {
                        if segment_button_accent(ui, p, "Jetzt")
                            .on_hover_text("Zu Heute und der aktuellen Uhrzeit springen")
                            .clicked()
                        {
                            trigger_now(tv);
                        }
                        for (label, tip, hour) in time_presets.into_iter().rev() {
                            if segment_button(ui, p, label, false, true)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                tv.scroll_to_hour = Some(hour);
                            }
                        }
                    } else {
                        for (label, tip, hour) in time_presets {
                            if segment_button(ui, p, label, false, true)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                tv.scroll_to_hour = Some(hour);
                            }
                        }
                        if segment_button_accent(ui, p, "Jetzt")
                            .on_hover_text("Zu Heute und der aktuellen Uhrzeit springen")
                            .clicked()
                        {
                            trigger_now(tv);
                        }
                    }
                });
        };

        if wide_bar {
            ui.horizontal(|ui| {
                render_days(ui, &mut self.tv_guide);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    render_times(ui, &mut self.tv_guide, true);
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8., 6.);
                render_days(ui, &mut self.tv_guide);
                render_times(ui, &mut self.tv_guide, false);
            });
        }

        // Selected program quick-action strip (when a user clicks a block in the EPG grid).
        if let Some(film_idx) = self.tv_guide.selected_film {
            if let Some(film) = self.films.get(film_idx).cloned() {
                let ctx = ui.ctx().clone();
                ui.add_space(6.);
                p.panel_frame(10).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let start = parse_time_secs(&film.time).unwrap_or(0);
                        let end = start + film.seconds.max(60);
                        ui.label(
                            text(
                                format!(
                                    "{} · {} – {} Uhr",
                                    film.channel,
                                    format_hhmm(start),
                                    format_hhmm(end)
                                ),
                                12.,
                                p.accent,
                            )
                            .strong(),
                        );
                        ui.label(text(&film.title, 15., p.text).strong());
                        if film.seconds >= 60 {
                            ui.label(text(format!("({} Min.)", film.seconds / 60), 12., p.muted));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let saved = self.saved(&film);
                            if round_icon(
                                ui,
                                p,
                                if saved { Glyph::Check } else { Glyph::Bookmark },
                                if saved { "Gemerkt" } else { "Merken" },
                                saved,
                                false,
                            )
                            .clicked()
                            {
                                self.bookmark(&film);
                            }
                            if round_icon(
                                ui,
                                p,
                                Glyph::Download,
                                "Sendung herunterladen",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                self.download(&ctx, &film);
                            }
                            if icon_action(ui, p, Glyph::Info, "Details", false, false).clicked() {
                                self.show_film(&film);
                            }
                            if icon_action(ui, p, Glyph::Play, "Abspielen", true, false).clicked() {
                                self.play_at(&film, None, None);
                            }
                        });
                    });
                    if !film.description.is_empty() {
                        let desc = collapse_whitespace(&film.description);
                        let mut short: String = desc.chars().take(240).collect();
                        if desc.chars().count() > 240 {
                            short.push_str(" …");
                        }
                        ui.label(text(short, 12., p.muted));
                    }
                });
            }
        }

        ui.add_space(8.);

        // Filter visible rows for the day.
        let query_lower = self.tv_guide.schedule_query.trim().to_lowercase();
        let favs: HashSet<String> = self
            .profile
            .favorites
            .iter()
            .map(|s| s.to_lowercase())
            .collect();
        let visible_rows: Vec<(String, Vec<ScheduleSlot>)> = self
            .tv_guide
            .day_rows
            .iter()
            .filter(|row| {
                !self.tv_guide.favorites_only || favs.contains(&row.channel.to_lowercase())
            })
            .filter_map(|row| {
                let slots: Vec<ScheduleSlot> = if query_lower.is_empty() {
                    row.slots.clone()
                } else {
                    row.slots
                        .iter()
                        .filter(|s| {
                            self.films
                                .get(s.film_index)
                                .is_some_and(|f| f.index.contains(&query_lower))
                        })
                        .cloned()
                        .collect()
                };
                (!slots.is_empty()).then(|| (row.channel.clone(), slots))
            })
            .collect();

        if visible_rows.is_empty() {
            ui.label(text(
                "Keine Sendungen für diese Filterauswahl an diesem Tag.",
                14.,
                p.muted,
            ));
            return;
        }

        // Determine timeline hour range from visible slots (always covering at least 18:00..23:30 if evening shows exist).
        let min_secs = visible_rows
            .iter()
            .flat_map(|(_, slots)| slots.iter().map(|s| s.start_secs))
            .min()
            .unwrap_or(0);
        let max_secs = visible_rows
            .iter()
            .flat_map(|(_, slots)| slots.iter().map(|s| s.start_secs + s.duration_secs))
            .max()
            .unwrap_or(24 * 3600);
        let start_hour = (min_secs / 3600).min(19);
        let end_hour = max_secs.div_ceil(3600).clamp(start_hour + 4, 25);
        let total_hours = (end_hour - start_hour) as f32;
        let timeline_width = (total_hours * PX_PER_HOUR).max(ui.available_width() - CHANNEL_COL_WIDTH - 24.);
        let is_today = self
            .tv_guide
            .days
            .get(self.tv_guide.selected_day)
            .is_some_and(|d| d.day_num == today_day);

        let mut clicked_select: Option<usize> = None;
        let mut clicked_play: Option<Film> = None;
        let mut clicked_details: Option<Film> = None;
        let mut clicked_download: Option<Film> = None;

        let mut scroll = ScrollArea::both()
            .id_salt("tv_guide_grid")
            .auto_shrink([false, false]);
        if let Some(target_hour) = self.tv_guide.scroll_to_hour.take() {
            let offset_x = ((target_hour - start_hour as f32).max(0.) * PX_PER_HOUR)
                .min((timeline_width - 200.).max(0.));
            scroll = scroll.horizontal_scroll_offset(offset_x);
        }

        scroll.show(ui, |ui| {
            let total_height = RULER_HEIGHT + visible_rows.len() as f32 * ROW_HEIGHT + 12.;
            let total_width = CHANNEL_COL_WIDTH + timeline_width;
            let (grid_rect, _) =
                ui.allocate_exact_size(Vec2::new(total_width, total_height), Sense::hover());

            let sticky_left = ui.clip_rect().left().max(grid_rect.left());
            let sticky_right = sticky_left + CHANNEL_COL_WIDTH;
            let timeline_clip = Rect::from_min_max(
                pos2(sticky_right, grid_rect.top()),
                grid_rect.right_bottom(),
            )
            .intersect(ui.clip_rect());
            let painter = ui.painter().with_clip_rect(timeline_clip);
            let timeline_left = grid_rect.left() + CHANNEL_COL_WIDTH;

            // Header time ruler background.
            let ruler_rect = Rect::from_min_size(
                grid_rect.min,
                Vec2::new(total_width, RULER_HEIGHT),
            );
            painter.rect_filled(ruler_rect, 6, p.panel);

            // Hour vertical grid lines and ruler labels.
            for h in start_hour..=end_hour {
                let x = timeline_left + (h - start_hour) as f32 * PX_PER_HOUR;
                painter.line_segment(
                    [pos2(x, grid_rect.top()), pos2(x, grid_rect.bottom())],
                    Stroke::new(1., p.line.gamma_multiply(0.55)),
                );
                if h < end_hour {
                    painter.text(
                        pos2(x + 6., ruler_rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("{:02}:00", h % 24),
                        FontId::proportional(12.),
                        p.muted,
                    );
                    // Half-hour subtle tick.
                    let half_x = x + PX_PER_HOUR * 0.5;
                    painter.line_segment(
                        [pos2(half_x, ruler_rect.bottom()), pos2(half_x, grid_rect.bottom())],
                        Stroke::new(0.6, p.line.gamma_multiply(0.28)),
                    );
                }
            }

            // Channel rows & broadcast blocks.
            for (row_idx, (_channel, slots)) in visible_rows.iter().enumerate() {
                let y = grid_rect.top() + RULER_HEIGHT + row_idx as f32 * ROW_HEIGHT;
                let row_rect = Rect::from_min_size(
                    pos2(grid_rect.left(), y),
                    Vec2::new(total_width, ROW_HEIGHT),
                );
                if row_idx % 2 == 1 {
                    painter.rect_filled(row_rect, 0, p.surface.gamma_multiply(0.32));
                }
                painter.line_segment(
                    [pos2(grid_rect.left(), row_rect.bottom()), pos2(grid_rect.right(), row_rect.bottom())],
                    Stroke::new(0.8, p.line.gamma_multiply(0.4)),
                );

                // Program blocks along the timeline.
                for (slot_i, slot) in slots.iter().enumerate() {
                    let Some(film) = self.films.get(slot.film_index) else {
                        continue;
                    };
                    let start_h = slot.start_secs as f32 / 3600.;
                    let x_start = timeline_left + (start_h - start_hour as f32) * PX_PER_HOUR;
                    let natural_w = (slot.duration_secs as f32 / 3600.) * PX_PER_HOUR;
                    let max_w = if let Some(next_slot) = slots.get(slot_i + 1) {
                        let next_x = timeline_left
                            + (next_slot.start_secs as f32 / 3600. - start_hour as f32) * PX_PER_HOUR;
                        (next_x - x_start - 4.).max(52.)
                    } else {
                        (grid_rect.right() - x_start - 4.).max(80.)
                    };
                    let block_w = natural_w.max(92.).min(max_w);
                    let block_rect = Rect::from_min_size(
                        pos2(x_start + 1., y + 5.),
                        Vec2::new(block_w, ROW_HEIGHT - 10.),
                    );

                    // Skip blocks completely scrolled behind the sticky channel column or off-screen.
                    let visible_block = block_rect.intersect(timeline_clip);
                    if visible_block.width() < 2. || visible_block.height() < 2. {
                        continue;
                    }

                    let id = ui.scope_id().with(("epg_slot", row_idx, slot.film_index));
                    let resp = ui.interact(visible_block, id, Sense::click());
                    let is_selected = self.tv_guide.selected_film == Some(slot.film_index);
                    let hovered = resp.hovered();
                    let fill = if is_selected {
                        p.accent_tint
                    } else if hovered {
                        p.surface_hover
                    } else {
                        p.panel
                    };
                    let stroke_color = if is_selected || hovered {
                        p.accent
                    } else {
                        p.line
                    };
                    let bp = ui.painter().with_clip_rect(visible_block);
                    bp.rect_filled(block_rect, 7, fill);
                    bp.rect_stroke(block_rect, 7, Stroke::new(1., stroke_color), StrokeKind::Inside);

                    // Accent left stripe if seen or selected.
                    if is_selected || self.profile.seen.contains(&film.url) {
                        let stripe = Rect::from_min_size(
                            block_rect.min,
                            Vec2::new(3.5, block_rect.height()),
                        );
                        bp.rect_filled(
                            stripe,
                            2,
                            if is_selected { p.accent } else { p.muted },
                        );
                    }

                    // Start time + duration header.
                    let mins = film.seconds / 60;
                    let meta = if mins > 0 {
                        format!("{}  ·  {} Min.", format_hhmm(slot.start_secs), mins)
                    } else {
                        format_hhmm(slot.start_secs)
                    };
                    bp.text(
                        pos2(block_rect.left() + 9., block_rect.top() + 13.),
                        Align2::LEFT_CENTER,
                        meta,
                        FontId::proportional(11.),
                        if is_selected { p.accent } else { p.muted },
                    );

                    // Title (single-line truncated cleanly).
                    let title_w = (block_rect.width() - if hovered { 34. } else { 16. }).max(20.);
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        film.title.clone(),
                        FontId::new(13., art::heading()),
                        p.text,
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width(title_w);
                    let galley = bp.layout_job(job);
                    bp.galley(pos2(block_rect.left() + 9., block_rect.top() + 24.), galley, p.text);

                    // Quick play badge on hover.
                    let mut over_play = false;
                    if hovered && block_rect.width() >= 76. {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        let play_center = pos2(block_rect.right() - 16., block_rect.center().y);
                        let play_rect = Rect::from_center_size(play_center, Vec2::splat(24.));
                        over_play = ui.rect_contains_pointer(play_rect);
                        bp.circle_filled(
                            play_center,
                            11.,
                            if over_play { p.accent } else { p.surface },
                        );
                        Glyph::Play.paint(
                            &bp,
                            play_center + Vec2::new(1., 0.),
                            if over_play { p.on_accent } else { p.text },
                        );
                    }

                    // Rich high-contrast hover tooltip.
                    resp.clone().on_hover_ui(|ui| {
                        ui.set_max_width(380.);
                        ui.label(text(&film.title, 15., p.text).strong());
                        let end_secs = slot.start_secs + film.seconds.max(60);
                        let mut meta_parts = vec![
                            film.channel.to_string(),
                            format!("{} – {} Uhr", format_hhmm(slot.start_secs), format_hhmm(end_secs)),
                        ];
                        if !film.topic.is_empty() && film.topic.as_ref() != film.title {
                            meta_parts.push(film.topic.to_string());
                        }
                        ui.label(text(meta_parts.join("  ·  "), 12., p.muted));
                        if !film.description.is_empty() {
                            let desc = collapse_whitespace(&film.description);
                            let mut short: String = desc.chars().take(360).collect();
                            if desc.chars().count() > 360 {
                                short.push_str(" …");
                            }
                            ui.label(text(short, 12., p.text));
                        }
                        ui.label(text(
                            "Klick: Auswählen  ·  Doppelklick oder ▶: Direkt abspielen",
                            11.,
                            p.muted,
                        ));
                    });

                    if resp.double_clicked() || (resp.clicked() && over_play) {
                        clicked_play = Some(film.clone());
                    } else if resp.clicked() {
                        clicked_select = Some(slot.film_index);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Abspielen").clicked() {
                            clicked_play = Some(film.clone());
                            ui.close();
                        }
                        if ui.button("Herunterladen").clicked() {
                            clicked_download = Some(film.clone());
                            ui.close();
                        }
                        if ui.button("Details öffnen").clicked() {
                            clicked_details = Some(film.clone());
                            ui.close();
                        }
                    });
                }
            }

            // Current-time accent marker line when viewing Today.
            if is_today {
                let now_h = now_secs as f32 / 3600.;
                if now_h >= start_hour as f32 && now_h <= end_hour as f32 {
                    let x = timeline_left + (now_h - start_hour as f32) * PX_PER_HOUR;
                    painter.line_segment(
                        [pos2(x, grid_rect.top()), pos2(x, grid_rect.bottom())],
                        Stroke::new(2., p.accent),
                    );
                    painter.circle_filled(pos2(x, ruler_rect.bottom()), 4.5, p.accent);
                }
            }

            // Sticky pinned left channel column (stays visible at any horizontal scroll position).
            let sticky_rect = Rect::from_min_max(
                pos2(sticky_left, grid_rect.top()),
                pos2(sticky_right, grid_rect.bottom()),
            );
            let sp = ui.painter().with_clip_rect(sticky_rect.intersect(ui.clip_rect()));
            let sticky_header = Rect::from_min_size(
                pos2(sticky_left, grid_rect.top()),
                Vec2::new(CHANNEL_COL_WIDTH, RULER_HEIGHT),
            );
            sp.rect_filled(sticky_header, 0, p.panel);
            sp.text(
                pos2(sticky_left + 12., sticky_header.center().y),
                Align2::LEFT_CENTER,
                "Sender",
                FontId::new(12., art::heading()),
                p.muted,
            );
            for (row_idx, (channel, slots)) in visible_rows.iter().enumerate() {
                let y = grid_rect.top() + RULER_HEIGHT + row_idx as f32 * ROW_HEIGHT;
                let ch_rect = Rect::from_min_size(
                    pos2(sticky_left, y),
                    Vec2::new(CHANNEL_COL_WIDTH, ROW_HEIGHT),
                );
                sp.rect_filled(
                    ch_rect,
                    0,
                    if row_idx % 2 == 1 { p.surface } else { p.panel },
                );
                sp.line_segment(
                    [pos2(sticky_left, ch_rect.bottom()), pos2(sticky_right, ch_rect.bottom())],
                    Stroke::new(0.8, p.line.gamma_multiply(0.4)),
                );
                art::channel_badge(&sp, pos2(sticky_left + 10., y + 12.), channel, 22.);
                sp.text(
                    pos2(sticky_left + 10., y + 44.),
                    Align2::LEFT_CENTER,
                    format!("{} Send.", slots.len()),
                    FontId::proportional(11.),
                    p.muted,
                );
            }
            sp.line_segment(
                [pos2(sticky_right - 0.5, grid_rect.top()), pos2(sticky_right - 0.5, grid_rect.bottom())],
                Stroke::new(1., p.line),
            );
        });

        if let Some(film) = clicked_download {
            let ctx = ui.ctx().clone();
            self.download(&ctx, &film);
        } else if let Some(film) = clicked_play {
            self.play_at(&film, None, None);
        } else if let Some(film) = clicked_details {
            self.show_film(&film);
        } else if let Some(idx) = clicked_select {
            self.tv_guide.selected_film = Some(idx);
        }
    }

    fn tv_guide_zap(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        frame: &eframe::Frame,
        deterministic: bool,
    ) {
        let count = self.tv_guide.virtual_channels.len();
        if count == 0 {
            ui.add_space(16.);
            ui.label(text(
                "Für 24/7-Zappen sind aktuell keine passenden Sendungen im Katalog.",
                14.,
                p.muted,
            ));
            return;
        }

        // Keyboard zapping with Up/Down when no text box has focus.
        let ctx = ui.ctx().clone();
        let mut channel_switched = false;
        if !ctx.egui_wants_keyboard_input() {
            let delta = ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown)
                {
                    1isize
                } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp)
                {
                    -1isize
                } else {
                    0
                }
            });
            if delta != 0 {
                self.tv_guide.active_channel =
                    (self.tv_guide.active_channel as isize + delta).rem_euclid(count as isize)
                        as usize;
                channel_switched = true;
            }
        }

        let active = self.tv_guide.active_channel.min(count - 1);
        let Some(live) = self.tv_guide.live_program(active, &self.films, deterministic) else {
            return;
        };

        let mut zap_to: Option<(usize, bool)> = None;
        let mut expand_fullscreen: Option<(Film, Option<f64>, usize)> = None;
        let mut restart_inline = false;
        let mut toggle_pause = false;
        let mut open_details: Option<Film> = None;
        let mut download_film: Option<Film> = None;

        // 1. Pinned Live-Stage container at top (full width, dynamic height with generous bottom padding).
        let stage_width = ui.available_width();
        let preview = self.previews.get(&ctx, &live.film).cloned();
        let tagline = self.tv_guide.virtual_channels[active].tagline;
        let mut video_box_rect: Option<Rect> = None;

        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let stage_resp = Frame::new()
            .inner_margin(Margin::symmetric(20, 20))
            .show(ui, |ui| {
                ui.set_min_width((stage_width - 40.).max(200.));
                let wide_stage = stage_width >= 780.;
                let video_w = if wide_stage {
                    ((stage_width - 40.) * 0.35).clamp(290., 356.)
                } else {
                    0.
                };
                let video_h = (video_w * 9. / 16.).round();

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 20.;
                    if wide_stage {
                        let (vrect, vresp) =
                            ui.allocate_exact_size(Vec2::new(video_w, video_h), Sense::click());
                        video_box_rect = Some(vrect);
                        let vp = ui.painter().with_clip_rect(vrect);
                        vp.rect_filled(vrect, 8, Color32::BLACK);
                        if let Some(tex) = &preview {
                            preview::paint(&vp, vrect, tex);
                        } else {
                            art::channel_background(&vp, vrect, &live.film.channel);
                        }
                        if self.tv_guide.zap_paused || deterministic || self.demo {
                            vp.rect_filled(vrect, 8, Color32::from_black_alpha(90));
                            let c = vrect.center();
                            vp.circle_filled(c, 22., p.accent);
                            Glyph::Play.paint(&vp, c + Vec2::new(1.5, 0.), p.on_accent);
                            if vresp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if vresp.clicked() {
                                toggle_pause = true;
                            }
                        }
                        vp.rect_stroke(
                            vrect,
                            8,
                            Stroke::new(1., Color32::from_white_alpha(28)),
                            StrokeKind::Inside,
                        );
                    }

                    ui.vertical(|ui| {
                        let calc_w = if wide_stage {
                            (stage_width - 40. - video_w - 24.).max(220.)
                        } else {
                            (stage_width - 40.).max(220.)
                        };
                        let info_w = ui.available_width().min(calc_w).max(200.);
                        ui.set_max_width(info_w);
                        ui.spacing_mut().item_spacing.y = 6.;

                        // Channel status pill + tagline.
                        ui.horizontal_wrapped(|ui| {
                            let badge_text = if self.tv_guide.zap_paused {
                                format!("PAUSIERT · CH {:02}", live.channel_number)
                            } else {
                                format!("● ON AIR · CH {:02}", live.channel_number)
                            };
                            Frame::new()
                                .fill(if self.tv_guide.zap_paused {
                                    Color32::from_white_alpha(40)
                                } else {
                                    p.accent
                                })
                                .corner_radius(5)
                                .inner_margin(Margin::symmetric(8, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(badge_text)
                                            .size(11.)
                                            .color(if self.tv_guide.zap_paused {
                                                Color32::WHITE
                                            } else {
                                                p.on_accent
                                            })
                                            .strong(),
                                    );
                                });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{}  ·  {tagline}", live.channel_name))
                                        .size(12.5)
                                        .color(art::rgb(0xc9dcd9)),
                                )
                                .show_tooltip_when_elided(false),
                            );
                        });

                        // Title (2 lines max, full tooltip if elided).
                        let mut tjob = egui::text::LayoutJob::simple(
                            live.film.title.clone(),
                            FontId::new(24., art::heading()),
                            art::rgb(0xf6f4f9),
                            info_w,
                        );
                        tjob.wrap.max_rows = 2;
                        let title_elided = ui.painter().layout_job(tjob.clone()).elided;
                        let tresp = ui.add(
                            egui::Label::new(tjob)
                                .wrap()
                                .show_tooltip_when_elided(false),
                        );
                        if title_elided {
                            tresp.on_hover_ui(|ui| {
                                ui.set_max_width(420.);
                                ui.label(text(&live.film.title, 14., p.text).strong());
                            });
                        }

                        // Broadcast metadata.
                        let meta = format!(
                            "{}  ·  {}  ·  {} – {} Uhr  ·  läuft seit {} Min. (noch {} Min.)",
                            live.film.channel,
                            live.film.topic,
                            live.started_hhmm,
                            live.ends_hhmm,
                            live.elapsed_secs / 60,
                            live.remaining_secs.div_ceil(60)
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(meta).size(12.5).color(art::rgb(0xc9dcd9)),
                            )
                            .show_tooltip_when_elided(false),
                        );

                        // Description (2 lines max, safe themed tooltip if elided).
                        if !live.film.description.is_empty() {
                            let plain = collapse_whitespace(&live.film.description);
                            let mut djob = egui::text::LayoutJob::simple(
                                plain.clone(),
                                FontId::proportional(13.5),
                                art::rgb(0xe1e9e8),
                                info_w,
                            );
                            djob.wrap.max_rows = 2;
                            let elided = ui.painter().layout_job(djob.clone()).elided;
                            let dresp =
                                ui.add(egui::Label::new(djob).show_tooltip_when_elided(false));
                            if elided {
                                dresp.on_hover_ui(|ui| {
                                    ui.set_max_width(420.);
                                    let mut full: String = plain.chars().take(600).collect();
                                    if plain.chars().count() > 600 {
                                        full.push_str(" …");
                                    }
                                    ui.label(text(full, 13., p.text));
                                });
                            }
                        }

                        // Live progress bar.
                        ui.add_space(2.);
                        let bar_w = info_w.min(480.);
                        let (bar_rect, _) =
                            ui.allocate_exact_size(Vec2::new(bar_w, 5.), Sense::hover());
                        ui.painter()
                            .rect_filled(bar_rect, 3, Color32::from_white_alpha(45));
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                bar_rect.min,
                                Vec2::new(bar_rect.width() * live.progress, 5.),
                            ),
                            3,
                            p.accent_dark,
                        );

                        // Uniform 38px-tall action buttons with clean breathing room below.
                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6., 8.);
                            let paused = self.tv_guide.zap_paused;
                            let play_glyph = if paused { Glyph::Play } else { Glyph::Pause };
                            let play_lbl = if paused { "Abspielen" } else { "Pause" };
                            if stage_button(ui, p, Some(play_glyph), play_lbl, true)
                                .on_hover_text(if paused {
                                    "Live-Wiedergabe starten (automatischer Start beim Kanalwechsel aktiv)"
                                } else {
                                    "Wiedergabe pausieren (Kanalwechsel startet dann nicht automatisch)"
                                })
                                .clicked()
                            {
                                toggle_pause = true;
                            }
                            if stage_button(ui, p, None, "Von vorn", false)
                                .on_hover_text("Aktuelle Sendung ab 0:00 abspielen")
                                .clicked()
                            {
                                restart_inline = true;
                            }
                            if stage_button(ui, p, None, "‹ Kanal", false)
                                .on_hover_text("Vorheriger Kanal (Pfeil hoch)")
                                .clicked()
                            {
                                zap_to = Some(((active + count - 1) % count, false));
                            }
                            if stage_button(ui, p, None, "Kanal ›", false)
                                .on_hover_text("Nächster Kanal (Pfeil runter)")
                                .clicked()
                            {
                                zap_to = Some(((active + 1) % count, false));
                            }
                            if stage_button(ui, p, None, "Groß", false)
                                .on_hover_text("Im großen Vollfenster-Player öffnen")
                                .clicked()
                            {
                                expand_fullscreen = Some((
                                    live.film.clone(),
                                    Some(live.elapsed_secs as f64),
                                    active,
                                ));
                            }
                            if stage_icon_button(ui, p, Glyph::Download, "Herunterladen", false)
                                .clicked()
                            {
                                download_film = Some(live.film.clone());
                            }
                            if stage_icon_button(ui, p, Glyph::Info, "Details öffnen", false)
                                .clicked()
                            {
                                open_details = Some(live.film.clone());
                            }
                            let saved = self.saved(&live.film);
                            if stage_icon_button(
                                ui,
                                p,
                                if saved { Glyph::Check } else { Glyph::Bookmark },
                                if saved { "Gemerkt" } else { "Merken" },
                                saved,
                            )
                            .clicked()
                            {
                                self.bookmark(&live.film);
                            }
                        });
                    });
                });
            });

        // Paint the exact measured dark background card behind the Live-Stage so buttons NEVER clip.
        let stage_rect = stage_resp.response.rect;
        ui.painter().set(
            bg_slot,
            egui::Shape::rect_filled(stage_rect, 10, p.image_base),
        );

        // 2. Full-width "Als Nächstes" bar matching Live-Stage & channel rows 100%.
        if !live.up_next.is_empty() {
            ui.add_space(10.);
            p.panel_frame(10).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(text("Als Nächstes:", 12., p.muted).strong());
                    for (i, (clock, next_film)) in live.up_next.iter().take(3).enumerate() {
                        if i > 0 {
                            ui.label(text("·", 12., p.muted));
                        }
                        let label = format!("{clock}  {}", next_film.title);
                        let mut short: String = label.chars().take(46).collect();
                        if label.chars().count() > 46 {
                            short.push('…');
                        }
                        if ui
                            .link(text(short, 12., p.text))
                            .on_hover_text(format!(
                                "{} ({}) · Klicken für Details",
                                next_film.title, next_film.channel
                            ))
                            .clicked()
                        {
                            open_details = Some(next_film.clone());
                        }
                    }
                });
            });
        }

        // 3. Real time-aligned 3-hour 24/7 Cable TV Program Guide Grid below!
        ui.add_space(12.);
        ui.horizontal(|ui| {
            ui.label(text("24/7-Programmplan", 18., p.text).family(art::heading()));
            ui.label(text(
                if self.tv_guide.zap_paused {
                    "·  Pausiert: Klick zeigt Vorschau, „Abspielen“ startet live"
                } else {
                    "·  Klick auf Kanal/Sendung schaltet sofort live um (Pause stoppt Auto-Start)"
                },
                12.,
                p.muted,
            ));
        });
        ui.add_space(6.);

        let (_, now_secs) = berlin_now(deterministic);
        let mut cable_rows: Vec<CableRow> = Vec::with_capacity(count);
        let mut row_films: Vec<Vec<Film>> = Vec::with_capacity(count);
        for ch_idx in 0..count {
            let Some(slot) = self.tv_guide.live_program(ch_idx, &self.films, deterministic) else {
                row_films.push(Vec::new());
                continue;
            };
            let mut slots = Vec::new();
            let mut films_for_row = Vec::new();
            let live_dur = slot.elapsed_secs + slot.remaining_secs;
            slots.push(CableSlot {
                title: slot.film.title.clone(),
                subtitle: slot.film.channel.to_string(),
                description: collapse_whitespace(&slot.film.description),
                start_rel_secs: -(slot.elapsed_secs as i64),
                duration_secs: live_dur,
                start_clock: slot.started_hhmm.clone(),
                end_clock: slot.ends_hhmm.clone(),
                is_live: true,
                progress: slot.progress,
                remaining_mins: slot.remaining_secs.div_ceil(60),
                slot_index: 0,
            });
            films_for_row.push(slot.film.clone());
            let mut rel_cursor = i64::from(slot.remaining_secs);
            for (i, (clock, next_film)) in slot.up_next.iter().enumerate() {
                let dur = next_film.seconds.max(300);
                let end_clock = format_hhmm((now_secs as i64 + rel_cursor + i64::from(dur)).rem_euclid(86_400) as u32);
                slots.push(CableSlot {
                    title: next_film.title.clone(),
                    subtitle: next_film.channel.to_string(),
                    description: collapse_whitespace(&next_film.description),
                    start_rel_secs: rel_cursor,
                    duration_secs: dur,
                    start_clock: clock.clone(),
                    end_clock,
                    is_live: false,
                    progress: 0.,
                    remaining_mins: 0,
                    slot_index: i + 1,
                });
                films_for_row.push(next_film.clone());
                rel_cursor += i64::from(dur);
            }
            cable_rows.push(CableRow {
                editable: false,
                channel_idx: ch_idx,
                channel_number: slot.channel_number,
                channel_name: slot.channel_name,
                slots,
            });
            row_films.push(films_for_row);
        }

        match render_live_cable_grid(ui, p, "tv_guide_zap_grid", &cable_rows, active, now_secs) {
            CableGridAction::TuneChannel(ch_idx) => {
                zap_to = Some((ch_idx, false));
            }
            CableGridAction::ExpandLive(ch_idx) => {
                if let Some(slot) = self.tv_guide.live_program(ch_idx, &self.films, deterministic) {
                    expand_fullscreen =
                        Some((slot.film, Some(slot.elapsed_secs as f64), ch_idx));
                }
            }
            CableGridAction::OpenSlot {
                channel_idx,
                slot_index,
            } => {
                if let Some(film) = row_films
                    .get(channel_idx)
                    .and_then(|v| v.get(slot_index))
                    .cloned()
                {
                    open_details = Some(film);
                }
            }
            CableGridAction::DownloadSlot {
                channel_idx,
                slot_index,
            } => {
                if let Some(film) = row_films
                    .get(channel_idx)
                    .and_then(|v| v.get(slot_index))
                    .cloned()
                {
                    download_film = Some(film);
                }
            }
            CableGridAction::None
            | CableGridAction::RemoveSlot { .. }
            | CableGridAction::AddToChannel(_)
            | CableGridAction::DeleteChannel(_)
            | CableGridAction::ChannelCommand(..) => {}
        }

        // Apply actions cleanly.
        if let Some(film) = download_film {
            self.download(&ctx, &film);
        }
        if let Some((ch_idx, force_play)) = zap_to {
            self.tv_guide.active_channel = ch_idx;
            channel_switched = true;
            if force_play {
                self.tv_guide.zap_paused = false;
            }
        }
        if toggle_pause {
            self.tv_guide.zap_paused = !self.tv_guide.zap_paused;
            if self.tv_guide.zap_paused {
                self.pause_inline_player();
            }
        }
        let mut force_start_zero = false;
        if restart_inline {
            self.tv_guide.zap_paused = false;
            force_start_zero = true;
            self.restart_inline_player();
        }
        if let Some((film, offset, ch_idx)) = expand_fullscreen {
            self.tv_guide.active_channel = ch_idx;
            self.play_at(
                &film,
                offset,
                Some(crate::ZapContext::Mediathek { channel_idx: ch_idx }),
            );
            return;
        }
        if let Some(film) = open_details {
            self.close_inline_player();
            self.show_film(&film);
            return;
        }

        // Sync inline macOS AVPlayer directly inside the Live-Stage video box!
        if let Some(vrect) = video_box_rect {
            let current_active = self.tv_guide.active_channel.min(count - 1);
            if let Some(cur) = self
                .tv_guide
                .live_program(current_active, &self.films, deterministic)
            {
                if channel_switched && self.tv_guide.zap_paused {
                    // User paused auto-play: show the new channel preview without auto-playing.
                    self.close_inline_player();
                } else if !self.tv_guide.zap_paused && !deterministic && !self.report.open {
                    let start_pos = if force_start_zero {
                        0.0
                    } else {
                        cur.elapsed_secs as f64
                    };
                    self.sync_inline_player(
                        frame,
                        vrect,
                        ctx.pixels_per_point(),
                        &cur.film,
                        start_pos,
                    );
                } else if self.tv_guide.zap_paused && !self.report.open {
                    // Keep paused video frame parked neatly inside the video box.
                    self.layout_inline_player_if_open(vrect, ctx.pixels_per_point());
                }
            }
        }
    }
}

/// Returns up to `max_pills` indices into `days` (which is sorted newest-first) ordered
/// chronologically from OLDEST (left) to NEWEST (right) around `selected`.
fn chronological_day_window(total: usize, selected: usize, max_pills: usize) -> Vec<usize> {
    if total == 0 || max_pills == 0 {
        return Vec::new();
    }
    let window = total.min(max_pills);
    let mut start = selected.saturating_sub(window / 2);
    if start + window > total {
        start = total - window;
    }
    (start..start + window).rev().collect()
}

pub fn segmented_group(ui: &mut Ui, p: &Palette, add_contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(p.input_well)
        .stroke(Stroke::new(1., p.line))
        .corner_radius(19)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                add_contents(ui);
            });
        });
}

pub fn segment_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let font = FontId::new(13., art::heading());
    let text_color = if !enabled {
        p.muted.gamma_multiply(0.45)
    } else if active {
        p.on_accent
    } else {
        p.muted
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, text_color);
    let h_pad = if label.chars().count() <= 1 { 10. } else { 12. };
    let size = Vec2::new(galley.size().x + h_pad * 2., 30.);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let fill = if active {
        p.text
    } else if enabled && response.hovered() {
        p.surface_hover
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 16, fill);
    }
    ui.painter()
        .galley(rect.center() - galley.size() / 2., galley, text_color);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn segment_button_accent(ui: &mut Ui, p: &Palette, label: &str) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::new(13., art::heading()), p.accent);
    let size = Vec2::new(galley.size().x + 24., 30.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() {
        p.accent_tint
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 16, fill);
    }
    ui.painter()
        .galley(rect.center() - galley.size() / 2., galley, p.accent);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Uniform 38px-tall action button designed for dark Live-Stage banners (consistent height across all buttons).
pub fn stage_button(
    ui: &mut Ui,
    p: &Palette,
    glyph: Option<Glyph>,
    label: &str,
    primary: bool,
) -> egui::Response {
    let fg = if primary { p.on_accent } else { Color32::WHITE };
    let font = if primary {
        FontId::new(13.5, art::heading())
    } else {
        FontId::proportional(13.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let icon_w = if glyph.is_some() { 20. } else { 0. };
    let size = Vec2::new(galley.size().x + icon_w + 20., 38.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let fill = if primary {
        if hovered {
            p.accent.gamma_multiply(1.08)
        } else {
            p.accent
        }
    } else if hovered {
        Color32::from_white_alpha(44)
    } else {
        Color32::from_white_alpha(24)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 9, fill);
    if !primary {
        painter.rect_stroke(
            rect,
            9,
            Stroke::new(1., Color32::from_white_alpha(38)),
            StrokeKind::Inside,
        );
    }
    let text_x = if let Some(g) = glyph {
        g.paint(painter, pos2(rect.left() + 16., rect.center().y), fg);
        rect.left() + 29.
    } else {
        rect.center().x - galley.size().x / 2.
    };
    painter.galley(
        pos2(text_x, rect.center().y - galley.size().y / 2.),
        galley,
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Uniform 38x38 icon button for dark Live-Stage banners (matches `stage_button` height pixel-for-pixel).
pub fn stage_icon_button(
    ui: &mut Ui,
    p: &Palette,
    glyph: Glyph,
    tooltip: &str,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(38.), Sense::click());
    let hovered = response.hovered();
    let fill = if active {
        p.accent
    } else if hovered {
        Color32::from_white_alpha(44)
    } else {
        Color32::from_white_alpha(24)
    };
    let fg = if active { p.on_accent } else { Color32::WHITE };
    let painter = ui.painter();
    painter.rect_filled(rect, 9, fill);
    if !active {
        painter.rect_stroke(
            rect,
            9,
            Stroke::new(1., Color32::from_white_alpha(38)),
            StrokeKind::Inside,
        );
    }
    glyph.paint(painter, rect.center(), fg);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(tooltip)
}

#[derive(Clone)]
pub struct CableSlot {
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub start_rel_secs: i64,
    pub duration_secs: u32,
    pub start_clock: String,
    pub end_clock: String,
    pub is_live: bool,
    pub progress: f32,
    pub remaining_mins: u32,
    pub slot_index: usize,
}

pub struct CableRow {
    pub channel_idx: usize,
    pub channel_number: usize,
    pub channel_name: String,
    pub slots: Vec<CableSlot>,
    /// Own channels: programmes can be removed and added.
    pub editable: bool,
}

pub enum CableGridAction {
    None,
    TuneChannel(usize),
    ExpandLive(usize),
    OpenSlot { channel_idx: usize, slot_index: usize },
    DownloadSlot { channel_idx: usize, slot_index: usize },
    RemoveSlot { channel_idx: usize, slot_index: usize },
    AddToChannel(usize),
    DeleteChannel(usize),
    ChannelCommand(usize, ChannelCommand),
}

/// Right-click commands for own channels.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChannelCommand {
    Rebuild,
    Edit,
    MoveUp,
    MoveDown,
}

/// A small, quiet X in the corner; shown while the pointer is over `area`.
fn corner_x(ui: &mut Ui, p: &Palette, area: Rect, id: egui::Id, tip: &str) -> bool {
    if !ui.rect_contains_pointer(area) {
        return false;
    }
    let center = pos2(area.right() - 11., area.top() + 11.);
    let hit = Rect::from_center_size(center, Vec2::splat(18.));
    let resp = ui.interact(hit, id, Sense::click());
    let painter = ui.painter();
    painter.circle_filled(
        center,
        8.,
        if resp.hovered() { p.accent } else { p.surface_hover.gamma_multiply(0.9) },
    );
    let col = if resp.hovered() { p.on_accent } else { p.muted };
    let s = Stroke::new(1.3, col);
    let d = 3.;
    painter.line_segment([center + Vec2::new(-d, -d), center + Vec2::new(d, d)], s);
    painter.line_segment([center + Vec2::new(d, -d), center + Vec2::new(-d, d)], s);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tip).clicked()
}

/// Renders a real, time-aligned 2-hour Cable TV Program Guide Grid (half-hour time ruler,
/// glowing "JETZT" live line, channel badges, and proportional ON AIR + upcoming program blocks).
pub fn render_live_cable_grid(
    ui: &mut Ui,
    p: &Palette,
    id_salt: &str,
    rows: &[CableRow],
    active_channel: usize,
    now_secs: u32,
) -> CableGridAction {
    let mut action_out = CableGridAction::None;
    let ctx = ui.ctx().clone();
    // Anchor the 2-hour window at the start of the current half-hour (e.g. 20:28 -> 20:00..22:00),
    // shifted by the person through swiping, the arrow buttons or the slider below the grid.
    let base_start = i64::from((now_secs / 1800) * 1800);
    let window_secs = 2 * 3600u32;
    let ch_col_w = 178.;
    let ruler_h = 30.;
    let row_h = 62.;
    let shift_id = ui.scope_id().with((id_salt, "time_shift"));
    let mut shift: f32 = ctx.data(|d| d.get_temp(shift_id)).unwrap_or(0.);
    let now_abs = i64::from(now_secs);
    let earliest = rows
        .iter()
        .flat_map(|r| r.slots.iter().map(|s| now_abs + s.start_rel_secs))
        .min()
        .unwrap_or(base_start)
        .min(base_start);
    let latest = rows
        .iter()
        .flat_map(|r| r.slots.iter().map(|s| now_abs + s.start_rel_secs + i64::from(s.duration_secs)))
        .max()
        .unwrap_or(base_start + i64::from(window_secs))
        .max(base_start + i64::from(window_secs));
    let min_shift = ((earliest - base_start) / 1800 * 1800) as f32;
    let max_shift = (latest - base_start - i64::from(window_secs)).max(0) as f32;
    shift = shift.clamp(min_shift, max_shift);

    // Arrow keys (when no text field is focused) move through time.
    if ctx.memory(|m| m.focused().is_none()) {
        let (left, right) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight),
            )
        });
        if left {
            shift = (shift - 1800.).clamp(min_shift, max_shift);
        }
        if right {
            shift = (shift + 1800.).clamp(min_shift, max_shift);
        }
    }

    // Time navigation (visible way to move through the programme).
    ui.horizontal(|ui| {
        let mut jump = |ui: &mut Ui, label: &str, tip: &str, delta: Option<f32>| {
            let r = ui.add(
                egui::Button::new(text(label, 12.5, p.text))
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.line))
                    .corner_radius(14),
            );
            if r.on_hover_text(tip).clicked() {
                shift = match delta {
                    Some(d) => (shift + d).clamp(min_shift, max_shift),
                    None => 0.,
                };
            }
        };
        jump(ui, "‹  1 Std.", "Eine Stunde zurück", Some(-3600.));
        jump(ui, "Jetzt", "Zur aktuellen Zeit", None);
        jump(ui, "1 Std.  ›", "Eine Stunde weiter: was kommt als Nächstes", Some(3600.));
        ui.label(text(
            "Pfeiltasten links/rechts, Trackpad, Ziehen oder Regler unten: durch das Programm blättern",
            11.,
            p.muted,
        ));
    });
    ui.add_space(4.);

    ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let total_w = ui.available_width();
            let timeline_w = (total_w - ch_col_w).max(260.);
            let px_per_sec = timeline_w / window_secs as f32;
            let total_h = ruler_h + rows.len() as f32 * row_h + 8.;

            let (grid_rect, grid_resp) =
                ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::drag());
            // Trackpad swipe / shift+wheel anywhere over the grid moves through time.
            if ui.rect_contains_pointer(grid_rect) {
                let dx = ctx.input(|i| i.smooth_scroll_delta.x);
                if dx.abs() > 0.1 {
                    shift = (shift - dx / px_per_sec).clamp(min_shift, max_shift);
                    ctx.input_mut(|i| i.smooth_scroll_delta.x = 0.);
                }
            }
            // Dragging with the mouse pans the programme like a map.
            if grid_resp.dragged() {
                let dx = grid_resp.drag_delta().x;
                shift = (shift - dx / px_per_sec).clamp(min_shift, max_shift);
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            let window_start = base_start + shift as i64;
            let painter = ui.painter().with_clip_rect(grid_rect);
            let tl_left = grid_rect.left() + ch_col_w;

            // Top time ruler.
            let ruler_rect = Rect::from_min_size(grid_rect.min, Vec2::new(total_w, ruler_h));
            painter.rect_filled(ruler_rect, 7, p.panel);
            painter.rect_stroke(ruler_rect, 7, Stroke::new(1., p.line), StrokeKind::Inside);
            painter.text(
                pos2(grid_rect.left() + 14., ruler_rect.center().y),
                Align2::LEFT_CENTER,
                "KANAL",
                FontId::new(11., art::heading()),
                p.muted,
            );

            // Half-hour gridlines and clock labels across the visible 2-hour window.
            let timeline_clip = painter.with_clip_rect(Rect::from_min_max(
                pos2(tl_left, grid_rect.top()),
                grid_rect.max,
            ));
            let first_tick = (window_start.div_euclid(1800) + 1) * 1800;
            let mut tick = first_tick - 1800;
            while tick <= window_start + i64::from(window_secs) {
                let x = tl_left + (tick - window_start) as f32 * px_per_sec;
                let is_hour = tick.rem_euclid(3600) == 0;
                timeline_clip.line_segment(
                    [pos2(x, grid_rect.top()), pos2(x, grid_rect.bottom())],
                    Stroke::new(
                        if is_hour { 1.0 } else { 0.6 },
                        p.line.gamma_multiply(if is_hour { 0.55 } else { 0.3 }),
                    ),
                );
                timeline_clip.text(
                    pos2(x + 6., ruler_rect.center().y),
                    Align2::LEFT_CENTER,
                    format_hhmm(tick.rem_euclid(86_400) as u32),
                    FontId::new(11.5, if is_hour { art::heading() } else { egui::FontFamily::Proportional }),
                    if is_hour { p.text } else { p.muted },
                );
                tick += 1800;
            }

            // Channel rows with proportional program blocks.
            for (r_idx, row) in rows.iter().enumerate() {
                let y = grid_rect.top() + ruler_h + r_idx as f32 * row_h + 2.;
                let is_active = row.channel_idx == active_channel;
                let row_rect = Rect::from_min_size(
                    pos2(grid_rect.left(), y),
                    Vec2::new(total_w, row_h - 2.),
                );
                if r_idx % 2 == 1 && !is_active {
                    painter.rect_filled(row_rect, 0, p.surface.gamma_multiply(0.32));
                }
                painter.line_segment(
                    [
                        pos2(grid_rect.left(), row_rect.bottom()),
                        pos2(grid_rect.right(), row_rect.bottom()),
                    ],
                    Stroke::new(0.8, p.line.gamma_multiply(0.45)),
                );

                // Left clickable channel badge cell.
                let ch_rect = Rect::from_min_size(
                    pos2(grid_rect.left(), y + 2.),
                    Vec2::new(ch_col_w - 4., row_h - 6.),
                );
                let ch_resp = ui.interact(
                    ch_rect,
                    ui.scope_id().with((id_salt, "ch", row.channel_idx)),
                    Sense::click(),
                );
                let ch_hovered = ch_resp.hovered();
                let ch_fill = if is_active {
                    p.accent_tint
                } else if ch_hovered {
                    p.surface_hover
                } else {
                    p.panel
                };
                let cp = ui.painter().with_clip_rect(ch_rect);
                cp.rect_filled(ch_rect, 7, ch_fill);
                cp.rect_stroke(
                    ch_rect,
                    7,
                    Stroke::new(if is_active { 1.5 } else { 1. }, if is_active || ch_hovered { p.accent } else { p.line }),
                    StrokeKind::Inside,
                );
                cp.text(
                    pos2(ch_rect.left() + 12., ch_rect.top() + 17.),
                    Align2::LEFT_CENTER,
                    format!("CH {:02}{}", row.channel_number, if is_active { " · ON AIR" } else { "" }),
                    FontId::new(10.5, art::heading()),
                    if is_active { p.accent } else { p.muted },
                );
                let mut ch_job = egui::text::LayoutJob::simple_singleline(
                    row.channel_name.clone(),
                    FontId::new(13.5, art::heading()),
                    p.text,
                );
                ch_job.wrap = egui::text::TextWrapping::truncate_at_width(ch_col_w - 26.);
                let ch_g = cp.layout_job(ch_job);
                cp.galley(pos2(ch_rect.left() + 12., ch_rect.top() + 27.), ch_g, p.text);
                if ch_hovered {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let mut plus_clicked = false;
                if row.editable {
                    let center = pos2(ch_rect.right() - 18., ch_rect.center().y);
                    let plus_rect = Rect::from_center_size(center, Vec2::splat(24.));
                    let plus = ui.interact(
                        plus_rect,
                        ui.scope_id().with((id_salt, "add", row.channel_idx)),
                        Sense::click(),
                    );
                    cp.circle_filled(center, 11., if plus.hovered() { p.accent } else { p.surface });
                    crate::ui::icons::Glyph::Plus.paint(
                        &cp,
                        center,
                        if plus.hovered() { p.on_accent } else { p.text },
                    );
                    if plus.on_hover_text("Beitrag hinzufügen (Suche oder Link)").clicked() {
                        plus_clicked = true;
                        action_out = CableGridAction::AddToChannel(row.channel_idx);
                    }
                }
                if row.editable {
                    if corner_x(
                        ui,
                        p,
                        ch_rect,
                        ui.scope_id().with((id_salt, "del_ch", row.channel_idx)),
                        "Kanal löschen",
                    ) {
                        plus_clicked = true;
                        action_out = CableGridAction::DeleteChannel(row.channel_idx);
                    }
                    let idx = row.channel_idx;
                    let last = rows.len().saturating_sub(1);
                    ch_resp.context_menu(|ui| {
                        let mut pick = |ui: &mut Ui, label: &str, a: CableGridAction| {
                            if ui.button(label).clicked() {
                                action_out = a;
                                ui.close();
                            }
                        };
                        pick(ui, "Live einschalten", CableGridAction::ExpandLive(idx));
                        pick(ui, "Beitrag hinzufügen …", CableGridAction::AddToChannel(idx));
                        pick(ui, "Neu zusammenstellen", CableGridAction::ChannelCommand(idx, ChannelCommand::Rebuild));
                        pick(ui, "Bearbeiten …", CableGridAction::ChannelCommand(idx, ChannelCommand::Edit));
                        if r_idx > 0 {
                            pick(ui, "Nach oben", CableGridAction::ChannelCommand(idx, ChannelCommand::MoveUp));
                        }
                        if r_idx < last {
                            pick(ui, "Nach unten", CableGridAction::ChannelCommand(idx, ChannelCommand::MoveDown));
                        }
                        ui.separator();
                        pick(ui, "Kanal löschen", CableGridAction::DeleteChannel(idx));
                    });
                }
                if plus_clicked {
                } else if ch_resp.double_clicked() {
                    action_out = CableGridAction::ExpandLive(row.channel_idx);
                } else if ch_resp.clicked() {
                    action_out = CableGridAction::TuneChannel(row.channel_idx);
                }

                // Program blocks across the 3-hour window.
                let now_offset_in_window = now_abs - window_start;
                for slot in &row.slots {
                    // `start_rel_secs` is relative to `now_secs` (negative for currently airing show).
                    let start_in_win = now_offset_in_window + slot.start_rel_secs;
                    let end_in_win = start_in_win + i64::from(slot.duration_secs);
                    if end_in_win <= 0 || start_in_win >= i64::from(window_secs) {
                        continue;
                    }
                    let clamped_start = start_in_win.max(0) as f32;
                    let clamped_end = end_in_win.min(i64::from(window_secs)) as f32;
                    let x0 = tl_left + clamped_start * px_per_sec + 1.5;
                    let x1 = tl_left + clamped_end * px_per_sec - 1.5;
                    let w = x1 - x0;
                    if w < 18. {
                        continue;
                    }
                    let block_rect = Rect::from_min_size(pos2(x0, y + 3.), Vec2::new(w, row_h - 8.));
                    let bresp = ui.interact(
                        block_rect,
                        ui.scope_id()
                            .with((id_salt, "slot", row.channel_idx, slot.slot_index)),
                        Sense::click(),
                    );
                    let hovered = bresp.hovered();
                    let fill = if slot.is_live && is_active {
                        p.accent_tint
                    } else if hovered {
                        p.surface_hover
                    } else if slot.is_live {
                        p.panel
                    } else {
                        p.surface.gamma_multiply(0.75)
                    };
                    let stroke_col = if (slot.is_live && is_active) || hovered {
                        p.accent
                    } else if slot.is_live {
                        p.line
                    } else {
                        p.line.gamma_multiply(0.75)
                    };
                    let bp = ui.painter().with_clip_rect(block_rect);
                    bp.rect_filled(block_rect, 7, fill);
                    bp.rect_stroke(block_rect, 7, Stroke::new(1., stroke_col), StrokeKind::Inside);

                    if w >= 58. {
                        let header = if slot.is_live {
                            format!("JETZT · noch {} Min.", slot.remaining_mins)
                        } else {
                            format!("{} · {}", slot.start_clock, slot.subtitle)
                        };
                        let mut hjob = egui::text::LayoutJob::simple_singleline(
                            header,
                            FontId::proportional(10.5),
                            if slot.is_live { p.accent } else { p.muted },
                        );
                        hjob.wrap = egui::text::TextWrapping::truncate_at_width((w - 14.).max(10.));
                        let hg = bp.layout_job(hjob);
                        bp.galley(pos2(block_rect.left() + 8., block_rect.top() + 7.), hg, p.muted);

                        let mut tjob = egui::text::LayoutJob::simple_singleline(
                            slot.title.clone(),
                            FontId::new(13., if slot.is_live { art::heading() } else { egui::FontFamily::Proportional }),
                            if slot.is_live { p.text } else { p.text.gamma_multiply(0.88) },
                        );
                        tjob.wrap = egui::text::TextWrapping::truncate_at_width((w - 14.).max(10.));
                        let tg = bp.layout_job(tjob);
                        bp.galley(pos2(block_rect.left() + 8., block_rect.top() + 23.), tg, p.text);
                    } else if w >= 26. {
                        let header = if slot.is_live {
                            "LIVE".to_owned()
                        } else {
                            slot.start_clock.clone()
                        };
                        let mut hjob = egui::text::LayoutJob::simple_singleline(
                            header,
                            FontId::proportional(10.),
                            if slot.is_live { p.accent } else { p.muted },
                        );
                        hjob.wrap = egui::text::TextWrapping::truncate_at_width((w - 8.).max(8.));
                        let hg = bp.layout_job(hjob);
                        bp.galley(pos2(block_rect.left() + 5., block_rect.top() + 7.), hg, p.muted);

                        let mut tjob = egui::text::LayoutJob::simple_singleline(
                            slot.title.clone(),
                            FontId::proportional(11.5),
                            if slot.is_live { p.text } else { p.text.gamma_multiply(0.88) },
                        );
                        tjob.wrap = egui::text::TextWrapping::truncate_at_width((w - 8.).max(8.));
                        let tg = bp.layout_job(tjob);
                        bp.galley(pos2(block_rect.left() + 5., block_rect.top() + 22.), tg, p.text);
                    }

                    if slot.is_live {
                        let prog = Rect::from_min_size(
                            pos2(block_rect.left() + 8., block_rect.bottom() - 7.),
                            Vec2::new((block_rect.width() - 16.).max(12.), 3.),
                        );
                        bp.rect_filled(prog, 2, p.line);
                        bp.rect_filled(
                            Rect::from_min_size(prog.min, Vec2::new(prog.width() * slot.progress, 3.)),
                            2,
                            p.accent,
                        );
                    }

                    if hovered {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if row.editable
                        && w >= 44.
                        && corner_x(
                            ui,
                            p,
                            block_rect,
                            ui.scope_id().with((id_salt, "del", row.channel_idx, slot.slot_index)),
                            "Aus diesem Kanal entfernen",
                        )
                    {
                        action_out = CableGridAction::RemoveSlot {
                            channel_idx: row.channel_idx,
                            slot_index: slot.slot_index,
                        };
                    }
                    bresp.clone().on_hover_ui(|ui| {
                        ui.set_max_width(360.);
                        ui.label(text(&slot.title, 14.5, p.text).strong());
                        ui.label(text(
                            format!(
                                "CH {:02} {}  ·  {} – {} Uhr  ·  {}",
                                row.channel_number,
                                row.channel_name,
                                slot.start_clock,
                                slot.end_clock,
                                slot.subtitle
                            ),
                            12.,
                            p.muted,
                        ));
                        if !slot.description.is_empty() {
                            let mut short: String = slot.description.chars().take(300).collect();
                            if slot.description.chars().count() > 300 {
                                short.push_str(" …");
                            }
                            ui.label(text(short, 12., p.text));
                        }
                        ui.label(text(
                            if slot.is_live {
                                "Klick: Kanal einschalten  ·  Doppelklick: Großer Player"
                            } else {
                                if row.editable {
                                "Klick: ab hier abspielen  ·  Rechtsklick: entfernen, laden, Details"
                            } else {
                                "Klick: Details öffnen  ·  Rechtsklick: Herunterladen"
                            }
                            },
                            11.,
                            p.muted,
                        ));
                    });

                    if bresp.double_clicked() && slot.is_live {
                        action_out = CableGridAction::ExpandLive(row.channel_idx);
                    } else if bresp.clicked() {
                        if slot.is_live {
                            action_out = CableGridAction::TuneChannel(row.channel_idx);
                        } else {
                            action_out = CableGridAction::OpenSlot {
                                channel_idx: row.channel_idx,
                                slot_index: slot.slot_index,
                            };
                        }
                    }
                    bresp.context_menu(|ui| {
                        if ui.button("Live auf Kanal umschalten").clicked() {
                            action_out = CableGridAction::TuneChannel(row.channel_idx);
                            ui.close();
                        }
                        if ui.button("Im großen Player öffnen").clicked() {
                            action_out = CableGridAction::ExpandLive(row.channel_idx);
                            ui.close();
                        }
                        if ui.button("Herunterladen").clicked() {
                            action_out = CableGridAction::DownloadSlot {
                                channel_idx: row.channel_idx,
                                slot_index: slot.slot_index,
                            };
                            ui.close();
                        }
                        if ui.button("Details öffnen").clicked() {
                            action_out = CableGridAction::OpenSlot {
                                channel_idx: row.channel_idx,
                                slot_index: slot.slot_index,
                            };
                            ui.close();
                        }
                        if row.editable {
                            ui.separator();
                            if ui.button("Aus diesem Kanal entfernen").clicked() {
                                action_out = CableGridAction::RemoveSlot {
                                    channel_idx: row.channel_idx,
                                    slot_index: slot.slot_index,
                                };
                                ui.close();
                            }
                            if ui.button("Beitrag hinzufügen …").clicked() {
                                action_out = CableGridAction::AddToChannel(row.channel_idx);
                                ui.close();
                            }
                        }
                    });
                }
            }

            // Glowing live "JETZT" vertical line across the entire program grid.
            let now_x = tl_left + (now_abs - window_start) as f32 * px_per_sec;
            if now_x >= tl_left && now_x <= grid_rect.right() {
                painter.line_segment(
                    [pos2(now_x, grid_rect.top()), pos2(now_x, grid_rect.bottom())],
                    Stroke::new(2., p.accent),
                );
                painter.circle_filled(pos2(now_x, ruler_rect.bottom()), 4.5, p.accent);
            }

            // Always-visible time slider: the thumb shows which part of the programme is on screen.
            if max_shift > min_shift {
                ui.add_space(6.);
                let (track, track_resp) = ui.allocate_exact_size(
                    Vec2::new(total_w, 14.),
                    Sense::click_and_drag(),
                );
                let bar = Rect::from_min_max(
                    pos2(tl_left, track.center().y - 3.),
                    pos2(track.right(), track.center().y + 3.),
                );
                let span = (max_shift - min_shift) + window_secs as f32;
                let thumb_w = (bar.width() * window_secs as f32 / span).max(40.);
                let frac = (shift - min_shift) / (max_shift - min_shift);
                let thumb_x = bar.left() + frac * (bar.width() - thumb_w);
                let thumb = Rect::from_min_size(pos2(thumb_x, bar.top() - 2.), Vec2::new(thumb_w, 10.));
                let tp = ui.painter();
                tp.rect_filled(bar, 3, p.surface);
                tp.rect_filled(
                    thumb,
                    5,
                    if track_resp.hovered() || track_resp.dragged() { p.accent } else { p.muted },
                );
                tp.text(
                    pos2(grid_rect.left() + 12., track.center().y),
                    Align2::LEFT_CENTER,
                    "ZEIT",
                    FontId::new(10., art::heading()),
                    p.muted,
                );
                if track_resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
                if let Some(pos) = track_resp.interact_pointer_pos() {
                    if track_resp.dragged() || track_resp.clicked() {
                        let f = ((pos.x - bar.left() - thumb_w / 2.) / (bar.width() - thumb_w)).clamp(0., 1.);
                        shift = min_shift + f * (max_shift - min_shift);
                    }
                }
            }
        });

    ctx.data_mut(|d| d.insert_temp(shift_id, shift));
    action_out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn chronological_day_window_runs_oldest_to_newest_left_to_right() {
        // days[0] = newest (Sa 05.12.), days[4] = oldest (Di 01.12.)
        assert_eq!(chronological_day_window(10, 0, 5), vec![4, 3, 2, 1, 0]);
        assert_eq!(chronological_day_window(10, 2, 5), vec![4, 3, 2, 1, 0]);
        assert_eq!(chronological_day_window(10, 5, 5), vec![7, 6, 5, 4, 3]);
        assert_eq!(chronological_day_window(10, 9, 5), vec![9, 8, 7, 6, 5]);
        assert_eq!(chronological_day_window(2, 0, 5), vec![1, 0]);
    }

    #[test]
    fn civil_date_roundtrip_and_berlin_dst() {
        let d = days_from_civil(2026, 11, 30);
        assert_eq!(civil_from_days(d), (2026, 11, 30));
        assert_eq!(weekday_short_de(d), "Mo");
        assert_eq!(parse_date_de("30.11.2026"), Some((2026, 11, 30)));
        assert_eq!(parse_time_secs("20:15:00"), Some(20 * 3600 + 15 * 60));

        // Winter (CET = UTC+1): 2026-01-15 12:00 UTC -> 13:00 Berlin.
        let winter = days_from_civil(2026, 1, 15) * 86_400 + 12 * 3600;
        assert_eq!(berlin_from_unix(winter).1, 13 * 3600);
        // Summer (CEST = UTC+2): 2026-07-15 12:00 UTC -> 14:00 Berlin.
        let summer = days_from_civil(2026, 7, 15) * 86_400 + 12 * 3600;
        assert_eq!(berlin_from_unix(summer).1, 14 * 3600);
    }

    #[test]
    fn live_slot_clock_advances_deterministically() {
        let durs = [1800, 3600, 1200]; // total = 6600s
        let (idx, elapsed, remaining, next) = compute_live_slot_indices(&durs, 2000).unwrap();
        assert_eq!(idx, 1);
        assert_eq!(elapsed, 200);
        assert_eq!(remaining, 3400);
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].0, 2);
        assert_eq!(next[1].0, 0);
    }

    #[test]
    fn tv_guide_builds_schedule_and_virtual_channels_from_demo() {
        let films = demo::films();
        let mut state = TvGuideState::default();
        state.ensure_ready(
            &films,
            None,
            &HashSet::new(),
            &HashSet::new(),
            &[],
            &HashMap::new(),
            true,
        );
        assert!(!state.days.is_empty());
        assert!(!state.day_rows.is_empty());
        assert!(!state.virtual_channels.is_empty());
        let live = state.live_program(0, &films, true).unwrap();
        assert!(!live.film.title.is_empty());
        assert!(live.progress >= 0. && live.progress <= 1.);
    }
}

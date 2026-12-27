//! Shared search, filter, and personalized ranking engine used by both the desktop UI and MCP.

use crate::catalog::{Film, Filter};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Recent,
    Title,
    Short,
    Personal,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Neueste",
            Self::Title => "Titel A–Z",
            Self::Short => "Kürzeste",
            Self::Personal => "Für mich",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchScope {
    All,
    Discover,
    Saved,
    History,
    Follows,
}

pub struct SearchParams {
    pub scope: SearchScope,
    pub sort: Sort,
    pub filter: Filter,
    pub saved_urls: HashSet<String>,
    pub saved_topics: HashSet<String>,
    pub seen_urls: HashSet<String>,
    pub follows: Vec<(String, String)>,
    pub favorites: HashSet<String>,
    pub hidden_urls: HashSet<String>,
    pub blacklist_titles: Vec<String>,
    /// When set, programmes whose `geo` restriction excludes this country code are hidden.
    pub active_country: Option<String>,
    pub current_url: Option<String>,
}

pub struct SearchOutput {
    pub results: Vec<usize>,
    pub error: String,
    pub selected: Option<(String, usize)>,
}

pub fn execute_search(
    films: &[Film],
    params: &SearchParams,
    canceled: Option<&AtomicBool>,
) -> SearchOutput {
    execute_at(films, params, canceled, crate::home::now_unix())
}

fn execute_at(
    films: &[Film],
    params: &SearchParams,
    canceled: Option<&AtomicBool>,
    now: i64,
) -> SearchOutput {
    let filter = &params.filter;
    let query_lower = filter.query.to_lowercase();
    let pattern = if filter.regex && !filter.query.is_empty() {
        match regex::RegexBuilder::new(&filter.query)
            .case_insensitive(true)
            .build()
        {
            Ok(pattern) => Some(pattern),
            Err(_) => {
                return SearchOutput {
                    results: Vec::new(),
                    error: "Der reguläre Ausdruck ist ungültig.".into(),
                    selected: None,
                };
            }
        }
    } else {
        None
    };

    let tokens: Vec<&str> = query_lower.split_whitespace().collect();
    let blacklist_lower: Vec<String> = params
        .blacklist_titles
        .iter()
        .map(|title| title.to_lowercase())
        .collect();
    let follows_lower: Vec<(&str, String)> = params
        .follows
        .iter()
        .map(|(ch, topic)| (ch.as_str(), topic.to_lowercase()))
        .collect();
    let topic_lower = filter.topic.to_lowercase();
    let channels_lower: Vec<String> = filter.channels.iter().map(|c| c.to_lowercase()).collect();
    let min_seconds = filter.min.saturating_mul(60);
    let max_seconds = filter.max.saturating_mul(60);

    let mut duplicates: HashSet<(&str, &str, &str)> = HashSet::new();
    let mut results = Vec::new();

    for (i, f) in films.iter().enumerate() {
        if i % 1024 == 0 && canceled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return SearchOutput {
                results: Vec::new(),
                error: String::new(),
                selected: None,
            };
        }
        // Skip impossible dates before deduplication: a future repeat must not
        // displace an already aired episode with the same title.
        if params.scope == SearchScope::Discover && !(1..=now).contains(&f.timestamp) {
            continue;
        }
        if params.hidden_urls.contains(&f.url) {
            continue;
        }
        // "Entdecken" and "Alle Sendungen" belong to the Mediathek: no YouTube or Archive here.
        if matches!(params.scope, SearchScope::All | SearchScope::Discover)
            && !crate::catalog::is_mediathek(f)
        {
            continue;
        }
        match params.scope {
            SearchScope::Saved if !params.saved_urls.contains(&f.url) => continue,
            SearchScope::History if !params.seen_urls.contains(&f.url) => continue,
            SearchScope::Follows
                if !follows_lower
                    .iter()
                    .any(|(ch, tp)| f.matches_subscription_lower(ch, tp)) =>
            {
                continue;
            }
            _ => {}
        }

        // Fast O(1) bitflag & numeric filters before text search.
        if f.seconds < min_seconds || (max_seconds > 0 && f.seconds > max_seconds) {
            continue;
        }
        if (filter.hd && !f.has_hd())
            || (filter.subtitles && !f.has_subtitles())
            || (filter.live && !f.live())
            || (filter.hide_trailers && f.trailer())
            || (filter.hide_audio && f.audio_description())
            || (filter.only_audio && !f.audio_description())
            || (filter.hide_sign && f.sign_language())
            || (filter.only_sign && !f.sign_language())
            || (filter.hide_geo && f.has_geo())
            || params
                .active_country
                .as_deref()
                .is_some_and(|country| !f.available_in(country))
        {
            continue;
        }
        if (filter.saved && !params.saved_urls.contains(&f.url))
            || (filter.unseen && params.seen_urls.contains(&f.url))
        {
            continue;
        }
        if !channels_lower.is_empty()
            && !channels_lower
                .iter()
                .any(|c| f.channel.eq_ignore_ascii_case(c))
        {
            continue;
        }
        if !topic_lower.is_empty() && !f.topic_lower().contains(&topic_lower) {
            continue;
        }
        if !blacklist_lower.is_empty()
            && blacklist_lower
                .iter()
                .any(|entry| f.title_lower().contains(entry))
        {
            continue;
        }
        let text_ok = pattern.as_ref().map_or_else(
            || tokens.iter().all(|token| f.index.contains(token)),
            |pat| pat.is_match(&f.index),
        );
        if !text_ok {
            continue;
        }
        if filter.dedup
            && !duplicates.insert((f.channel.as_ref(), f.topic.as_ref(), f.title.as_str()))
        {
            continue;
        }
        results.push(i);
    }

    match params.sort {
        Sort::Title => {
            results.sort_unstable_by(|a, b| films[*a].title.cmp(&films[*b].title));
        }
        Sort::Short => {
            results.sort_unstable_by_key(|&i| films[i].seconds);
        }
        Sort::Personal => {
            // Personalized ranking combining follows, favorite channels, saved topics, and unseen boost.
            // Stable sort keeps newest-first ordering within identical score tiers.
            results.sort_by_key(|&i| {
                std::cmp::Reverse(personal_score(
                    &films[i],
                    &params.favorites,
                    &follows_lower,
                    &params.saved_topics,
                    &params.seen_urls,
                ))
            });
        }
        Sort::Recent if params.scope == SearchScope::Discover => {
            // The catalog already arrives newest first. Favorites only break ties.
            results.sort_by_cached_key(|&i| {
                let film = &films[i];
                (std::cmp::Reverse(film.timestamp), !params.favorites.contains(film.channel.as_ref()))
            });
        }
        Sort::Recent => {}
    }

    let selected = params.current_url.as_ref().and_then(|url| {
        results
            .iter()
            .position(|&index| films[index].url == *url)
            .map(|row| (url.clone(), row))
    });

    SearchOutput {
        results,
        error: String::new(),
        selected,
    }
}

/// Multi-signal personalization score:
/// +50 followed series/topic, +40 favorite channel, +25 topic from watchlist, +10 unseen.
fn personal_score(
    film: &Film,
    favorites: &HashSet<String>,
    follows_lower: &[(&str, String)],
    saved_topics: &HashSet<String>,
    seen_urls: &HashSet<String>,
) -> i32 {
    let mut score = 0;
    if favorites
        .iter()
        .any(|fav| fav.eq_ignore_ascii_case(film.channel.as_ref()))
    {
        score += 40;
    }
    if follows_lower
        .iter()
        .any(|(ch, tp)| film.matches_subscription_lower(ch, tp))
    {
        score += 50;
    }
    if !film.topic_lower().is_empty() && saved_topics.contains(film.topic_lower()) {
        score += 25;
    }
    if !seen_urls.contains(&film.url) {
        score += 10;
    }
    score
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NextReason {
    Series,
    Topic,
    Similar,
    Channel,
}

impl NextReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Series => "Nächste Folge",
            Self::Topic => "Passend zum Thema",
            Self::Similar => "Ähnliche Sendung",
            Self::Channel => "Nächster im Kanal",
        }
    }
}

#[derive(Clone)]
pub struct AutoplayCandidate {
    pub film: Film,
    pub reason: NextReason,
}

/// Extracts an episode or part number from common German/broadcast title patterns
/// such as `Folge 3`, `(3/6)`, `Teil 2`, `S01E04`, or `Episode 5`.
fn extract_episode_number(title: &str) -> Option<u32> {
    let lower = title.to_ascii_lowercase();
    for marker in ["folge ", "episode ", "teil "] {
        if let Some(pos) = lower.find(marker) {
            let digits: String = lower[pos + marker.len()..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                if n > 0 && n < 10_000 {
                    return Some(n);
                }
            }
        }
    }
    let bytes = lower.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'(' {
            if let Some(close) = lower[i + 1..].find(')') {
                let inner = &lower[i + 1..i + 1 + close];
                if let Some((left, right)) = inner.split_once('/') {
                    if let (Ok(n), Ok(total)) =
                        (left.trim().parse::<u32>(), right.trim().parse::<u32>())
                    {
                        if n > 0 && total >= n && total <= 999 {
                            return Some(n);
                        }
                    }
                }
            }
        }
        if bytes[i] == b's' && i + 4 < bytes.len() {
            let rest = &lower[i + 1..];
            let s_digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
            if (1..=2).contains(&s_digits) && rest.as_bytes().get(s_digits) == Some(&b'e') {
                let e_part = &rest[s_digits + 1..];
                let e_digits: String = e_part.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(n) = e_digits.parse::<u32>() {
                    if n > 0 && n < 10_000 {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

fn similarity_keywords(film: &Film) -> Vec<String> {
    const STOP: &[&str] = &[
        "der", "die", "das", "ein", "eine", "einer", "eines", "und", "oder", "aber", "mit", "von",
        "vom", "für", "auf", "aus", "bei", "nach", "über", "unter", "durch", "gegen", "ohne",
        "nicht", "auch", "noch", "sich", "sind", "wird", "einem", "einen", "folge", "teil",
        "staffel", "sendung", "video", "doku", "film", "uhr", "zum", "zur", "dem", "den", "des",
        "ist", "war", "wie", "was", "wer", "alle",
    ];
    let mut words = Vec::new();
    for source in [film.topic.as_ref(), film.title.as_str()] {
        for token in source
            .split(|c: char| !c.is_alphanumeric())
            .map(|s| s.to_lowercase())
        {
            if token.chars().count() >= 4
                && !token.chars().all(|c| c.is_ascii_digit())
                && !STOP.contains(&token.as_str())
                && !words.contains(&token)
            {
                words.push(token);
            }
        }
    }
    words
}

/// Picks the best next programme for Autoplay:
/// 1. Next episode in the same series (same channel + topic; sequential episode number or chronological next, unseen preferred)
/// 2. Same topic across channels
/// 3. Most similar programme (shared keywords, channel, duration bucket, unseen preferred)
pub fn pick_next_autoplay(
    current: &Film,
    films: &[Film],
    seen: &HashSet<String>,
    hidden: &HashSet<String>,
    active_country: Option<&str>,
) -> Option<AutoplayCandidate> {
    let source = crate::catalog::source_of(current);
    let eligible = |other: &Film| -> bool {
        other.url != current.url
            && crate::catalog::source_of(other) == source
            && other.title != current.title
            && crate::catalog::is_web(&other.url)
            && !hidden.contains(&other.url)
            && !other.trailer()
            && !other.live()
            && !other.audio_description()
            && !other.sign_language()
            && active_country.is_none_or(|c| other.available_in(c))
    };

    let current_ep = extract_episode_number(&current.title);
    let current_topic_lower = current.topic.to_lowercase();

    if !current.topic.is_empty() {
        let mut series_best: Option<(i64, usize)> = None;
        let mut topic_best: Option<(i64, usize)> = None;
        for (idx, other) in films.iter().enumerate() {
            if !eligible(other) {
                continue;
            }
            let same_topic = other.topic == current.topic
                || (!current_topic_lower.is_empty()
                    && other.topic_lower() == current_topic_lower);
            if !same_topic {
                continue;
            }
            let unseen_bonus: i64 = if seen.contains(&other.url) { 0 } else { 10_000 };
            if other.channel == current.channel {
                let mut score = unseen_bonus;
                if let (Some(cur_n), Some(oth_n)) =
                    (current_ep, extract_episode_number(&other.title))
                {
                    if oth_n == cur_n + 1 {
                        score += 100_000;
                    } else if oth_n > cur_n {
                        score += 40_000 - ((oth_n - cur_n) as i64).min(10_000);
                    }
                } else if other.timestamp > current.timestamp {
                    let delta = (other.timestamp - current.timestamp).min(50_000_000);
                    score += 50_000 - (delta / 3600).min(45_000);
                } else {
                    score += (other.timestamp / 86_400).clamp(0, 30_000);
                }
                if series_best.is_none_or(|(best_score, _)| score > best_score) {
                    series_best = Some((score, idx));
                }
            } else {
                let dur_bonus: i64 = if current.seconds >= 600
                    && other.seconds >= current.seconds / 2
                    && other.seconds <= current.seconds.saturating_mul(2)
                {
                    1_000
                } else {
                    0
                };
                let score = unseen_bonus + dur_bonus + (other.timestamp / 86_400).clamp(0, 30_000);
                if topic_best.is_none_or(|(best_score, _)| score > best_score) {
                    topic_best = Some((score, idx));
                }
            }
        }
        if let Some((_, idx)) = series_best {
            return Some(AutoplayCandidate {
                film: films[idx].clone(),
                reason: NextReason::Series,
            });
        }
        if let Some((_, idx)) = topic_best {
            return Some(AutoplayCandidate {
                film: films[idx].clone(),
                reason: NextReason::Topic,
            });
        }
    }

    let keywords = similarity_keywords(current);
    let mut best: Option<(i64, usize)> = None;
    for (idx, other) in films.iter().enumerate() {
        if !eligible(other) {
            continue;
        }
        let mut score: i64 = 0;
        let mut matched = 0i64;
        for kw in &keywords {
            if other.topic_lower().contains(kw.as_str())
                || other.title_lower().contains(kw.as_str())
            {
                matched += 1;
                score += 40;
            } else if other.index.contains(kw.as_str()) {
                matched += 1;
                score += 15;
            }
        }
        if other.channel == current.channel {
            score += 20;
        }
        if current.seconds >= 600
            && other.seconds >= current.seconds / 2
            && other.seconds <= current.seconds.saturating_mul(2)
        {
            score += 15;
        }
        if matched == 0 && other.channel != current.channel {
            continue;
        }
        if !seen.contains(&other.url) {
            score += 30;
        }
        if !other.hd.is_empty() {
            score += 5;
        }
        let tie = (other.timestamp / 86_400).clamp(0, 25_000);
        let total = score * 100_000 + tie;
        if best.is_none_or(|(best_score, _)| total > best_score) {
            best = Some((total, idx));
        }
    }
    best.map(|(_, idx)| AutoplayCandidate {
        film: films[idx].clone(),
        reason: NextReason::Similar,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn film(channel: &str, topic: &str, title: &str, seconds: u32, hd: bool) -> Film {
        let mut f = Film {
            channel: Arc::from(channel),
            topic: Arc::from(topic),
            title: title.into(),
            seconds,
            url: format!("https://example.org/{title}"),
            hd: if hd {
                format!("https://example.org/{title}_hd")
            } else {
                String::new()
            },
            ..Film::default()
        };
        f.prepare();
        f
    }

    fn base_params() -> SearchParams {
        SearchParams {
            scope: SearchScope::All,
            sort: Sort::Recent,
            filter: Filter::default(),
            saved_urls: HashSet::new(),
            saved_topics: HashSet::new(),
            seen_urls: HashSet::new(),
            follows: Vec::new(),
            favorites: HashSet::new(),
            hidden_urls: HashSet::new(),
            blacklist_titles: Vec::new(),
            active_country: None,
            current_url: None,
        }
    }

    #[test]
    fn fresh_respects_air_time_before_dedup_filters_and_favorite_ties() {
        let mut params = base_params();
        params.scope = SearchScope::Discover;
        params.filter.unseen = true;
        params.filter.dedup = true;
        params.favorites.insert("ZDF".into());
        let films: Vec<_> = [
            ("ZDF", "Glockner", 7_414_292_700), ("NDR", "Winter", 110),
            ("ZDF", "Gesehen", 100), ("NDR", "Heute", 100),
            ("NDR", "Winter", 95), ("ZDF", "Natur", 95), ("ARD", "Ohne Datum", 0),
        ].iter().map(|&(channel, title, date)| {
            let mut f = film(channel, "Doku", title, 2700, true);
            f.timestamp = date;
            f
        }).collect();
        params.seen_urls.insert(films[2].url.clone());
        assert_eq!(execute_at(&films, &params, None, 100).results, [3, 5, 4]);
        assert_eq!(execute_at(&films, &params, None, 110).results, [1, 3, 5]);
        params.scope = SearchScope::All;
        assert_eq!(execute_at(&films, &params, None, 100).results, [0, 1, 3, 5, 6]);
    }

    #[test]
    fn filters_by_tokens_flags_blacklist_and_dedup() {
        let films = vec![
            film("ARTE", "Natur", "Alpenblick", 3000, true),
            film("ARTE", "Natur", "Alpenblick", 3000, true),
            film("ZDF", "Wissen", "Trailer: Ozeane", 120, false),
            film("ARD", "Krimi", "Tatort München", 5400, true),
        ];

        let mut params = base_params();
        params.filter.hide_trailers = true;
        params.filter.dedup = true;
        params.blacklist_titles = vec!["München".into()];
        let out = execute_search(&films, &params, None);
        assert!(out.error.is_empty());
        assert_eq!(out.results, vec![0]);
    }

    #[test]
    fn invalid_regex_returns_user_friendly_error() {
        let films = vec![film("ARTE", "Natur", "Alpen", 1800, true)];
        let mut params = base_params();
        params.filter.query = "[unclosed".into();
        params.filter.regex = true;
        let out = execute_search(&films, &params, None);
        assert!(out.results.is_empty());
        assert!(!out.error.is_empty());
    }

    #[test]
    fn personal_sort_combines_follows_favorites_and_saved_topics() {
        let films = vec![
            film("NDR", "Küche", "Suppe", 1800, true),
            film("ARTE", "Natur", "Berge", 1800, true),
            film("ZDF", "Terra X", "Vulkane", 1800, true),
        ];
        let mut params = base_params();
        params.sort = Sort::Personal;
        params.favorites.insert("ARTE".into());
        params.follows.push(("ZDF".into(), "Terra X".into()));
        let out = execute_search(&films, &params, None);
        // ZDF Terra X (+50 follow +10 unseen = 60) > ARTE (+40 fav +10 unseen = 50) > NDR (+10)
        assert_eq!(out.results, vec![2, 1, 0]);
    }

    #[test]
    fn active_country_hides_only_unplayable_geo_films() {
        let mut world = film("ARTE", "Natur", "Weltweit", 1800, true);
        world.geo.clear();
        world.prepare();
        let mut de_only = film("WDR", "Musik", "Jazz DE", 1800, true);
        de_only.geo = "DE".into();
        de_only.prepare();
        let mut dach = film("SRF", "Doku", "Alpen DACH", 1800, true);
        dach.geo = "DE-AT-CH".into();
        dach.prepare();
        let films = vec![world, de_only, dach];

        let mut us = base_params();
        us.active_country = Some("US".into());
        assert_eq!(execute_search(&films, &us, None).results, vec![0]);

        let mut ch = base_params();
        ch.active_country = Some("CH".into());
        assert_eq!(execute_search(&films, &ch, None).results, vec![0, 2]);

        let mut de = base_params();
        de.active_country = Some("DE".into());
        assert_eq!(execute_search(&films, &de, None).results, vec![0, 1, 2]);
    }

    #[test]
    fn autoplay_prefers_next_episode_then_similar_and_respects_geo() {
        let mut ep1 = film("ARD", "Babylon Berlin", "Folge 1: Auftakt", 2700, true);
        ep1.timestamp = 1_700_000_000;
        let mut ep2 = film("ARD", "Babylon Berlin", "Folge 2: Spuren", 2700, true);
        ep2.timestamp = 1_700_010_000;
        let mut ep3 = film("ARD", "Babylon Berlin", "Folge 3: Schatten", 2700, true);
        ep3.timestamp = 1_700_020_000;
        let mut ep4_geo = film("ARD", "Babylon Berlin", "Folge 4: Finale", 2700, true);
        ep4_geo.geo = "DE".into();
        ep4_geo.prepare();
        ep4_geo.timestamp = 1_700_030_000;
        let mut similar = film("ARD", "Historie", "Berlin in den Zwanzigern", 2600, true);
        similar.timestamp = 1_700_040_000;

        let films = vec![ep1.clone(), ep2.clone(), ep3.clone(), ep4_geo, similar];
        let mut seen = HashSet::new();
        seen.insert(ep1.url.clone());
        let hidden = HashSet::new();

        let next = pick_next_autoplay(&ep2, &films, &seen, &hidden, Some("US")).unwrap();
        assert_eq!(next.reason, NextReason::Series);
        assert_eq!(next.film.title, "Folge 3: Schatten");

        let mut hidden2 = HashSet::new();
        hidden2.insert(ep1.url.clone());
        hidden2.insert(ep2.url.clone());
        let fallback = pick_next_autoplay(&ep3, &films, &seen, &hidden2, Some("US")).unwrap();
        assert_eq!(fallback.reason, NextReason::Similar);
        assert_eq!(fallback.film.title, "Berlin in den Zwanzigern");
    }
}

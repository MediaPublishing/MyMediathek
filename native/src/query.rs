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
        if params.hidden_urls.contains(&f.url) {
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
        Sort::Recent if params.scope == SearchScope::Discover && !params.favorites.is_empty() => {
            results.sort_by_key(|&i| !params.favorites.contains(films[i].channel.as_ref()));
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
    if favorites.contains(film.channel.as_ref()) {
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
}

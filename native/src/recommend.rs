//! Empfehlungen zur Merkliste: neue Folgen gemerkter Reihen und passende Sendungen zu
//! Stichworten, die in der Merkliste mehrfach oder prägnant vorkommen.

use crate::catalog::Film;
use std::sync::Arc;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
pub struct Recs {
    /// Neue Ausgaben von Reihen (Sender + Thema), die gemerkt sind.
    pub new_episodes: Vec<Film>,
    /// Sendungen zu Stichworten aus der Merkliste.
    pub similar: Vec<Film>,
    /// Die verwendeten Stichworte (für die Überschrift).
    pub keywords: Vec<String>,
}

const STOP: &[&str] = &[
    "folge", "folgen", "staffel", "teil", "doku", "dokumentation", "reportage", "spezial", "sendung",
    "ganze", "ganzer", "filme", "about", "their", "there", "which", "where", "unter", "wieder",
    "diese", "dieser", "einem", "einer", "eines", "nicht", "zwischen", "durch", "gegen", "warum",
    "unsere", "unser", "seine", "ihrer", "heute", "neues", "neuen", "neue", "deutsch", "deutschland",
    "episode", "season", "series", "part", "trailer", "magazin", "nachrichten", "ausgabe", "untertitel",
    "hörfassung", "audiodeskription", "gebärdensprache", "live", "youtube", "mediathek", "full",
    "movie", "official", "video",
];

fn series_key(f: &Film) -> Option<(String, String)> {
    let topic = f.topic.trim();
    if topic.is_empty() || topic.eq_ignore_ascii_case(f.title.trim()) || topic == "Internet Archive" {
        return None;
    }
    Some((f.channel.to_string(), topic.to_lowercase()))
}

/// Lowercased "topic title" of a prepared film without allocating.
fn topic_title(f: &Film) -> std::borrow::Cow<'_, str> {
    let (a, b) = (f.topic_span.0 as usize, f.title_span.1 as usize);
    if a < b && b <= f.index.len() && f.index.is_char_boundary(a) && f.index.is_char_boundary(b) {
        std::borrow::Cow::Borrowed(&f.index[a..b])
    } else {
        std::borrow::Cow::Owned(format!("{} {}", f.topic, f.title).to_lowercase())
    }
}

/// True when the lowercase `term` occurs in the lowercase `hay` as a whole word.
fn word_in(hay: &str, term: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = hay[from..].find(term) {
        let start = from + pos;
        let end = start + term.len();
        let before = hay[..start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = hay[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before && after {
            return true;
        }
        from = end;
    }
    false
}

pub fn keywords(saved: &[Film]) -> Vec<String> {
    let mut count: HashMap<String, usize> = HashMap::new();
    for f in saved {
        let mut words: HashSet<String> = HashSet::new();
        for text in [f.title.as_str(), f.topic.as_ref()] {
            for w in text.split(|c: char| !c.is_alphanumeric()) {
                let w = w.to_lowercase();
                if w.chars().count() >= 5 && !STOP.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()) {
                    words.insert(w);
                }
            }
        }
        for w in words {
            *count.entry(w).or_default() += 1;
        }
    }
    let mut list: Vec<(String, usize)> = count.into_iter().collect();
    // Frequent words first, then longer (more specific) words.
    list.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.chars().count().cmp(&a.0.chars().count())).then(a.0.cmp(&b.0)));
    list.into_iter().take(14).map(|(w, _)| w).collect()
}

pub fn compute(
    films: &[Film],
    saved: &[Film],
    seen: &HashSet<String>,
    hidden: &HashSet<String>,
    now: i64,
) -> Recs {
    let saved_urls: HashSet<&str> = saved.iter().map(|f| f.url.as_str()).collect();
    let saved_titles: HashSet<String> = saved.iter().map(|f| f.title.to_lowercase()).collect();
    // Newest saved timestamp per series.
    let mut series: HashMap<(String, String), i64> = HashMap::new();
    for f in saved {
        if let Some(key) = series_key(f) {
            let e = series.entry(key).or_insert(f.timestamp);
            *e = (*e).max(f.timestamp);
        }
    }
    let mut by_channel: HashMap<&str, Vec<(String, i64)>> = HashMap::new();
    for ((ch, tp), t) in &series {
        by_channel.entry(ch.as_str()).or_default().push((tp.clone(), *t));
    }
    let keys = keywords(saved);
    // Only suggest from the sources the bookmarks come from (Mediathek, YouTube, Archive stay apart).
    let sources: HashSet<crate::catalog::Source> = saved.iter().map(crate::catalog::source_of).collect();
    let usable = |f: &Film| {
        !saved_urls.contains(f.url.as_str())
            && sources.contains(&crate::catalog::source_of(f))
            && !seen.contains(&f.url)
            && !hidden.contains(&f.url)
            && !f.trailer()
            && !f.live()
            && f.timestamp <= now + 86_400
    };

    let mut new_episodes: Vec<Film> = Vec::new();
    let mut similar: Vec<(usize, Film)> = Vec::new();
    for f in films {
        if !usable(f) {
            continue;
        }
        let latest = by_channel.get(&*f.channel).and_then(|list| {
            let topic = f.topic.trim().to_lowercase();
            list.iter().find(|(tp, _)| *tp == topic).map(|(_, t)| *t)
        });
        if let Some(latest) = latest {
            // A newer issue of a saved series (or, for old bookmarks, one from the last 30 days).
            let recent = now - 30 * 86_400;
            if (f.timestamp > latest || (latest < recent && f.timestamp >= recent))
                && !saved_titles.contains(&f.title.to_lowercase())
            {
                new_episodes.push(f.clone());
            }
            continue;
        }
        if keys.is_empty() || f.timestamp < now - 120 * 86_400 {
            continue;
        }
        let hay = topic_title(f);
        let hits = keys.iter().filter(|k| word_in(&hay, k)).count();
        if hits > 0 && !saved_titles.contains(&f.title.to_lowercase()) {
            similar.push((hits, f.clone()));
        }
    }
    new_episodes.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    let mut seen_titles = HashSet::new();
    new_episodes.retain(|f| seen_titles.insert(f.title.to_lowercase()));
    new_episodes.truncate(24);

    similar.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.timestamp.cmp(&a.1.timestamp)));
    let mut similar: Vec<Film> = similar
        .into_iter()
        .map(|(_, f)| f)
        .filter(|f| seen_titles.insert(f.title.to_lowercase()))
        .collect();
    similar.truncate(24);
    Recs {
        new_episodes,
        similar,
        keywords: keys,
    }
}

impl crate::App {
    /// Recommendations for the bookmark page, recomputed only when the inputs change.
    pub fn saved_recs(&mut self) -> std::rc::Rc<Recs> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut urls: Vec<&String> = self.profile.saved.keys().collect();
        urls.sort();
        urls.hash(&mut h);
        self.films.len().hash(&mut h);
        (Arc::as_ptr(&self.films) as usize).hash(&mut h);
        self.profile.hidden.len().hash(&mut h);
        self.profile.seen.len().hash(&mut h);
        let key = h.finish();
        if let Some((k, recs)) = &self.saved_recs_cache {
            if *k == key {
                return recs.clone();
            }
        }
        let saved: Vec<Film> = self.profile.saved.values().cloned().collect();
        let recs = std::rc::Rc::new(compute(
            &self.films,
            &saved,
            &self.profile.seen,
            &self.profile.hidden,
            crate::channels::now_unix(),
        ));
        self.saved_recs_cache = Some((key, recs.clone()));
        recs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(ch: &str, topic: &str, title: &str, ts: i64) -> Film {
        let mut f = Film {
            channel: Arc::from(ch),
            topic: Arc::from(topic),
            title: title.into(),
            url: format!("https://example.com/{title}"),
            timestamp: ts,
            ..Film::default()
        };
        f.prepare();
        f
    }

    #[test]
    fn finds_new_episodes_and_keyword_matches() {
        let now = 10_000_000;
        let saved = vec![
            film("ZDF", "Terra X", "Die Wikinger", now - 40 * 86_400),
            film("ARTE", "Natur", "Vulkane der Arktis", now - 50 * 86_400),
        ];
        let catalog = vec![
            film("ZDF", "Terra X", "Die Römer", now - 86_400),
            film("ARD", "Wissen", "Vulkane in Island", now - 2 * 86_400),
            film("ARD", "Sport", "Fußball", now - 86_400),
            saved[0].clone(),
        ];
        let r = compute(&catalog, &saved, &HashSet::new(), &HashSet::new(), now);
        assert_eq!(r.new_episodes.len(), 1);
        assert_eq!(r.new_episodes[0].title, "Die Römer");
        assert_eq!(r.similar.len(), 1);
        assert_eq!(r.similar[0].title, "Vulkane in Island");
        assert!(r.keywords.contains(&"vulkane".to_owned()));
    }
}

impl crate::App {
    /// Compact "Für dich" panel above the bookmark grid: one shelf, switchable between new
    /// episodes of saved series and keyword matches.
    pub fn saved_recs_panel(&mut self, ui: &mut egui::Ui, p: &crate::ui::theme::Palette) {
        use crate::ui::{theme::text, widgets::chip};
        if self.profile.saved.is_empty() || self.films.is_empty() {
            return;
        }
        let recs = self.saved_recs();
        if recs.new_episodes.is_empty() && recs.similar.is_empty() {
            return;
        }
        let id = ui.make_persistent_id("saved_recs_state");
        // 0 = new episodes, 1 = similar, 2 = folded.
        let mut state: u8 = ui.ctx().data_mut(|d| *d.get_persisted_mut_or(id, 0u8));
        if state == 0 && recs.new_episodes.is_empty() {
            state = 1;
        }
        if state == 1 && recs.similar.is_empty() {
            state = 0;
        }
        let mut next = state;
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.label(text("Für dich", 18., p.text).strong());
            ui.add_space(8.);
            if !recs.new_episodes.is_empty()
                && chip(ui, p, &format!("Neue Folgen deiner Reihen ({})", recs.new_episodes.len()), state == 0)
                    .clicked()
            {
                next = 0;
            }
            if !recs.similar.is_empty()
                && chip(ui, p, &format!("Passt zu deiner Merkliste ({})", recs.similar.len()), state == 1)
                    .on_hover_text(format!("Stichworte: {}", recs.keywords.join(", ")))
                    .clicked()
            {
                next = 1;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (glyph, tip) = if state == 2 { ("⌄", "Empfehlungen zeigen") } else { ("×", "Empfehlungen einklappen") };
                if ui
                    .add(egui::Button::new(text(glyph, 16., p.muted)).frame(false))
                    .on_hover_text(tip)
                    .clicked()
                {
                    next = if state == 2 { 0 } else { 2 };
                }
            });
        });
        if next != state {
            ui.ctx().data_mut(|d| d.insert_persisted(id, next));
        }
        if state == 2 {
            ui.add_space(4.);
            return;
        }
        if state == 1 && !recs.keywords.is_empty() {
            let words: Vec<&str> = recs.keywords.iter().take(6).map(String::as_str).collect();
            ui.label(text(&format!("Weil du Sendungen zu {} gemerkt hast", words.join(", ")), 12., p.muted));
        } else {
            ui.label(text("Neuere Ausgaben von Sendereihen aus deiner Merkliste, die du noch nicht gesehen hast", 12., p.muted));
        }
        ui.add_space(4.);
        let list = if state == 0 { &recs.new_episodes } else { &recs.similar };
        let _ = self.film_row(ui, p, "", list, "saved_recs_row");
        ui.add_space(8.);
    }
}

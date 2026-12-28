use super::{filmdata as db, groups, key, matching, research, Source, State, Update};
use crate::ui::{
    theme::{text, Palette},
    widgets::{action, chip},
};
use egui::{Ui, Vec2};
use std::{
    collections::HashMap,
    fs,
    sync::{atomic::Ordering, Arc},
};

#[derive(Clone)]
struct Row {
    id: String,
    name: String,
    query: String,
    year: String,
    collection: bool,
    checked: bool,
    draft: Option<db::Info>,
    error: String,
}
impl Row {
    fn new(id: String, name: String, year: String, collection: bool) -> Self {
        let query = if collection {
            name.clone()
        } else {
            db::clean(&name)
        };
        let draft = fs::read(db::root().join(format!("draft-{id}.json")))
            .ok()
            .and_then(|v| serde_json::from_slice::<db::Info>(&v).ok())
            .filter(|v| {
                v.ai_source
                    .as_ref()
                    .is_some_and(|s| s.starts_with("https://"))
            });
        Self {
            id,
            name,
            query,
            year,
            collection,
            checked: false,
            draft,
            error: String::new(),
        }
    }
}
#[derive(Default)]
pub(super) struct Queue {
    pub open: bool,
    rows: Vec<Row>,
    pub(super) tab: usize,
    search: String,
}
pub(super) fn stable(src: &Source, group: &str) -> String {
    let suffix = group.split_once(':').map_or(group, |(_, v)| v);
    format!("collection-{}", key(&format!("{src:?}\0{suffix}")))
}
fn process(
    rows: &mut [Row],
    progress: &db::Progress,
    mut work: impl FnMut(&str, &Row) -> super::Res<db::Info>,
) -> String {
    let mut ok = 0;
    let mut failed = 0;
    let mut done = 0;
    for row in rows.iter_mut().filter(|r| r.checked && r.draft.is_none()) {
        if progress.stop.load(Ordering::Relaxed) {
            break;
        }
        let result = work(row.query.trim(), row);
        row.checked = false;
        done += 1;
        progress.done.store(done, Ordering::Relaxed);
        match result {
            Ok(info) => {
                row.draft = Some(info);
                row.error.clear();
                ok += 1;
            }
            Err(e) => {
                row.error = e;
                failed += 1;
            }
        }
    }
    let stop = if progress.stop.load(Ordering::Relaxed) {
        "Gestoppt. "
    } else {
        ""
    };
    format!("{stop}{ok} Vorschläge bereit · {failed} fehlgeschlagen")
}

impl State {
    pub(super) fn begin_queue(&mut self, only_group: bool) {
        let mut rows = Vec::new();
        let mut groups = HashMap::<String, (String, usize)>::new();
        let q = self.search.to_lowercase();
        for (i, (src, movies)) in self.library.sources.iter().enumerate() {
            if self.source.is_some_and(|s| s != i) {
                continue;
            }
            for m in movies {
                let group = groups::folder(i, src, m);
                if self
                    .folder
                    .as_ref()
                    .is_some_and(|(id, _)| group.as_ref().is_none_or(|g| g.0 != *id))
                {
                    continue;
                }
                if !only_group && !self.matches_filter(m, &q) {
                    continue;
                }
                if let Some((id, name)) = group {
                    groups.entry(stable(src, &id)).or_insert((name, 0)).1 += 1;
                }
                if !only_group && m.info.is_none() {
                    rows.push(Row::new(
                        db::identity(m),
                        m.title.clone(),
                        m.year.clone(),
                        false,
                    ));
                }
            }
        }
        for (id, (name, n)) in groups {
            if n > 1 && !self.matches.data.0.contains_key(&id) {
                rows.push(Row::new(id, name, String::new(), true));
            }
        }
        rows.sort_by_cached_key(|r| groups::order(&r.name));
        let tab = if rows.iter().any(|r| r.draft.is_some()) {
            2
        } else if rows.iter().any(|r| r.collection) {
            0
        } else {
            1
        };
        self.queue = Queue {
            open: true,
            rows,
            tab,
            search: String::new(),
        };
        self.matches.preview = None;
        self.manage = false;
        self.message.clear();
    }

    pub(super) fn collection_header(&mut self, ui: &mut Ui, p: &Palette, group: &str) {
        let Some(src) = group
            .split_once(':')
            .and_then(|v| v.0.parse::<usize>().ok())
            .and_then(|i| self.library.sources.get(i))
        else {
            return;
        };
        let id = stable(&src.0, group);
        if let Some(v) = self.matches.data.0.get(&id).cloned() {
            preview(
                ui,
                p,
                &mut self.images,
                &v,
                self.folder
                    .as_ref()
                    .map(|(_, name)| name.as_str())
                    .unwrap_or(""),
            );
            if ui
                .add_enabled_ui(self.worker.is_none(), |ui| {
                    action(ui, p, "Zuordnung entfernen", false).clicked()
                })
                .inner
            {
                self.assign(ui.ctx(), id, None);
            }
        } else if ui
            .add_enabled_ui(self.worker.is_none(), |ui| {
                action(ui, p, "AI-Cover und Beschreibung", false).clicked()
            })
            .inner
        {
            self.begin_queue(true);
        }
    }

    pub(super) fn queue_ui(&mut self, ui: &mut Ui, p: &Palette) {
        if self.worker.is_some() {
            ui.label("Die Auswahl wird nacheinander verarbeitet. Beim Stoppen wird die laufende Anfrage noch abgeschlossen.");
            return;
        }
        if action(ui, p, "‹  Zurück", false).clicked() {
            self.queue.open = false;
            return;
        }
        ui.label(text("AI-Abgleich", 22., p.text).strong());
        ui.label(text("Für jeden markierten Titel nutzt die App dein ChatGPT-Kontingent für Websuche und Cover. Gesendet werden der sichtbare Suchbegriff und, falls vorhanden, das Jahr. Du prüfst die Vorschläge vor der Übernahme.",14.,p.muted));
        let q = &mut self.queue;
        ui.horizontal_wrapped(|ui| {
            for (i, name) in ["Sammlungen", "Einzelvideos", "Vorschläge", "Fehler"]
                .iter()
                .enumerate()
            {
                let n = q.rows.iter().filter(|r| in_tab(r, i)).count();
                if chip(ui, p, &format!("{name} ({n})"), q.tab == i).clicked() {
                    q.tab = i;
                    q.search.clear();
                }
            }
        });
        let count = q.rows.iter().filter(|r| r.checked).count();
        let safe = q
            .rows
            .iter()
            .filter(|r| r.checked)
            .all(|r| db::safe_title(r.query.trim()));
        let mut start = false;
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut q.search)
                    .hint_text("Auswahl durchsuchen")
                    .desired_width(180.),
            );
            start = ui
                .add_enabled_ui(count > 0 && safe, |ui| {
                    action(ui, p, format!("{count} starten"), true).clicked()
                })
                .inner;
            if count > 0 && action(ui, p, "Auswahl leeren", false).clicked() {
                for r in &mut q.rows {
                    r.checked = false;
                }
            }
        });
        if count > 0 {
            let selected = q
                .rows
                .iter()
                .filter(|r| r.checked)
                .map(|r| {
                    let label = if r.collection { "Sammlung" } else { "Video" };
                    let year = if r.year.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", r.year)
                    };
                    format!("{label} „{}“{year}", r.query.trim())
                })
                .collect::<Vec<_>>()
                .join(" · ");
            ui.label(text(selected, 14., p.text));
        }
        if !safe {
            ui.label("Bitte markierte Suchbegriffe ohne Pfade, Links und Dateiendungen eingeben.");
        }
        if start {
            let mut rows = q.rows.clone();
            let progress = Arc::new(db::Progress::default());
            self.matches.progress = Some((progress.clone(), count));
            self.start(ui.ctx(), "", move || {
                let msg = process(&mut rows, &progress, |title, r| {
                    let dir = db::root();
                    super::prepare(&dir)?;
                    let path = dir.join(format!("draft-{}.json", r.id));
                    if path.exists() {
                        return Err("Vorschlag bereits vorhanden.".into());
                    }
                    let info = research::request(title, &r.year, r.collection)?;
                    db::atomic(
                        &path,
                        &serde_json::to_vec(&info).map_err(|_| "Ungültiger Vorschlag.")?,
                    )?;
                    Ok(info)
                });
                Ok(Update::Queue(
                    Queue {
                        open: true,
                        tab: if rows.iter().any(|r| r.draft.is_some()) {
                            2
                        } else {
                            3
                        },
                        rows,
                        search: String::new(),
                    },
                    msg,
                ))
            });
            return;
        }
        let search = q.search.to_lowercase();
        let tab = q.tab;
        let mut decision = None;
        let mut shown = 0;
        for (idx, row) in q
            .rows
            .iter_mut()
            .enumerate()
            .filter(|(_, r)| in_tab(r, tab) && r.name.to_lowercase().contains(&search))
        {
            shown += 1;
            ui.push_id(idx, |ui| {
                ui.separator();
                if let Some(info) = &row.draft {
                    ui.label(text(&row.name, 16., p.text).strong());
                    preview(ui, p, &mut self.images, info, &row.name);
                    ui.horizontal_wrapped(|ui| {
                        if action(ui, p, "Übernehmen", true).clicked() {
                            decision = Some((idx, true));
                        }
                        if action(ui, p, "Verwerfen", false).clicked() {
                            decision = Some((idx, false));
                        }
                    });
                } else {
                    let label = if row.year.is_empty() {
                        row.name.clone()
                    } else {
                        format!("{} ({})", row.name, row.year)
                    };
                    ui.scope(|ui| {
                        ui.visuals_mut().widgets.inactive.bg_stroke =
                            egui::Stroke::new(1., p.muted);
                        ui.checkbox(&mut row.checked, text(label, 14., p.text));
                    });
                    if row.checked {
                        ui.add(
                            egui::TextEdit::singleline(&mut row.query)
                                .desired_width(ui.available_width()),
                        );
                    }
                    if !row.error.is_empty() {
                        ui.label(&row.error);
                    }
                }
            });
        }
        if shown == 0 {
            ui.label("Keine passenden Einträge in dieser Auswahl.");
        }
        if let Some((idx, accept)) = decision {
            let row = &q.rows[idx];
            let id = row.id.clone();
            if accept {
                let info = row.draft.clone();
                self.assign(ui.ctx(), id, info);
            } else {
                match fs::remove_file(db::root().join(format!("draft-{id}.json"))) {
                    Ok(()) => {
                        q.rows[idx].draft = None;
                        self.message = "Vorschlag verworfen.".into();
                    }
                    Err(_) => self.message = "Vorschlag konnte nicht entfernt werden.".into(),
                }
            }
            self.matches.current.clear();
        }
    }
}
fn in_tab(r: &Row, tab: usize) -> bool {
    if r.draft.is_some() {
        tab == 2
    } else if !r.error.is_empty() {
        tab == 3
    } else {
        tab == usize::from(!r.collection)
    }
}
fn preview(
    ui: &mut Ui,
    p: &Palette,
    images: &mut HashMap<String, egui::TextureHandle>,
    v: &db::Info,
    name: &str,
) {
    ui.horizontal_top(|ui| {
        if let Some(tex) = matching::texture(images, ui.ctx(), v) {
            ui.add(
                egui::Image::new((tex.id(), Vec2::new(94., 94. / tex.aspect_ratio())))
                    .corner_radius(6),
            );
        }
        ui.vertical(|ui| {
            if !v.title.eq_ignore_ascii_case(name) {
                ui.label(text(&v.title, 17., p.text).strong());
            }
            ui.label(text(&v.plot, 14., p.text));
            ui.horizontal_wrapped(|ui| {
                ui.label(text(
                    if v.cover {
                        "AI-Cover und Beschreibung"
                    } else {
                        "AI-Beschreibung · kein Bild"
                    },
                    12.,
                    p.muted,
                ));
                if let Some(url) = &v.ai_source {
                    ui.hyperlink_to("Quelle öffnen", url);
                }
            });
        });
    });
}
impl Queue {
    pub(super) fn demo_selection(&mut self) {
        self.tab = 1;
        for r in self
            .rows
            .iter_mut()
            .filter(|r| !r.collection && r.draft.is_none() && !r.year.is_empty())
            .take(2)
        {
            r.checked = true;
        }
    }
    pub(super) fn applied(&mut self, db: &db::Database) {
        self.rows.retain(|r| !db.0.contains_key(&r.id));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_after_source_reorder() {
        let src = Source::Mega("/Movies".into());
        assert_eq!(stable(&src, "0:serie:test"), stable(&src, "2:serie:test"));
        assert_ne!(
            stable(&src, "0:serie:test"),
            stable(&Source::Mega("/Other".into()), "0:serie:test")
        );
    }
    #[test]
    fn batch_is_opt_in_and_stops_between_items() {
        let mut rows: Vec<_> = (0..4)
            .map(|i| Row::new(format!("test{i}"), format!("Film{i}"), "".into(), false))
            .collect();
        let progress = db::Progress::default();
        for r in &mut rows[1..] {
            r.checked = true
        }
        process(&mut rows, &progress, |title, _| {
            if title == "Film1" {
                return Err("offline".into());
            }
            progress.stop.store(true, Ordering::Relaxed);
            Ok(db::Info::default())
        });
        assert!(!rows[0].checked && rows[0].draft.is_none());
        assert_eq!(rows[1].error, "offline");
        assert!(rows[2].draft.is_some() && rows[3].checked);
        assert_eq!(progress.done.load(Ordering::Relaxed), 2);
    }
}

use super::{
    filmdata::{self as db, Database, Info, Job, Progress},
    Movie, State, Update,
};
use crate::{
    art,
    ui::{
        theme::{text, Palette},
        widgets::action,
    },
};
use egui::{Color32, Rect, TextureHandle, Ui, Vec2};
use std::{
    collections::HashMap,
    fs,
    sync::{atomic::Ordering, Arc},
};

#[derive(Default)]
pub(super) struct Matches {
    pub current: String,
    pub edit: bool,
    pub hits: Vec<Info>,
    pub notice: String,
    pub preview: Option<Vec<(bool, Job)>>,
    pub progress: Option<(Arc<Progress>, usize)>,
    pub mode: usize,
    pub draft: Option<(String, Info)>,
    pub query: String,
    pub(super) data: Database,
}

pub(super) fn rating_text(rating: f32) -> String {
    format!("{rating:.1}/10").replace('.', ",")
}
pub(super) fn texture(
    images: &mut HashMap<String, TextureHandle>,
    ctx: &egui::Context,
    v: &Info,
) -> Option<TextureHandle> {
    if !v.cover {
        return None;
    }
    if let Some(tex) = images.get(&v.id) {
        return Some(tex.clone());
    }
    let path = db::poster(&db::root(), &v.id)?;
    let img = image::open(&path)
        .or_else(|_| image::open(path.with_extension("png")))
        .ok()?
        .to_rgba8();
    let data = egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        &img,
    );
    let tex = ctx.load_texture(v.id.clone(), data, egui::TextureOptions::LINEAR);
    images.insert(v.id.clone(), tex.clone());
    Some(tex)
}

pub(super) fn paint_cover(paint: &egui::Painter, rect: Rect, tex: &TextureHandle) {
    crate::preview::paint_aligned(paint, rect, tex, 0.44);
    paint.rect_filled(rect, 0, Color32::from_black_alpha(178));
    let full = Rect::from_center_size(
        rect.center(),
        Vec2::new(rect.height() * tex.aspect_ratio(), rect.height()),
    );
    paint.image(
        tex.id(),
        full,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        Color32::WHITE,
    );
}

fn header(ui: &mut Ui, p: &Palette, m: &Movie, v: &Info) {
    ui.label(text(&m.title, 23., p.text).family(art::heading()));
    if !m.title.eq_ignore_ascii_case(&v.title) {
        ui.label(text(&v.title, 15., p.muted));
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(text(&v.year, 14., p.muted));
        if let Some(r) = v.rating {
            ui.label(text(format!("IMDb  {}", rating_text(r)), 15., p.accent).strong());
        }
        if !v.genres.is_empty() {
            ui.label(text(&v.genres, 14., p.muted));
        }
    });
    if !v.plot.is_empty() {
        ui.add_space(5.);
        ui.label(text(&v.plot, 15., p.text));
    }
    ui.add_space(6.);
    ui.horizontal_wrapped(|ui| {
        if let Some(url) = &v.ai_source {
            ui.label(text("AI-Beschreibung und AI-Cover", 12., p.muted));
            ui.hyperlink_to("Quelle öffnen", url);
            return;
        }
        ui.label(text("Cinemeta · MetaHub", 12., p.muted));
        ui.hyperlink_to(
            "Auf IMDb ansehen",
            format!("https://www.imdb.com/title/{}/", v.id),
        );
    });
}

impl State {
    pub(super) fn apply_data(&mut self, data: Database) {
        for (_, movies) in &mut self.library.sources {
            for m in movies {
                m.info = data.0.get(&db::identity(m)).cloned();
            }
        }
        self.matches.data = data;
    }
    pub(super) fn load_data(&mut self) {
        match Database::read(&db::root()) {
            Ok(data) => self.apply_data(data),
            Err(e) => self.message = e,
        }
    }
    pub(super) fn matches_filter(&self, m: &Movie, q: &str) -> bool {
        if !self.group.is_empty() && self.group != m.group {
            return false;
        }
        if self.matches.mode == 1 && m.info.is_none() || self.matches.mode == 2 && m.info.is_some()
        {
            return false;
        }
        if q.is_empty() {
            return true;
        }
        let mut s = format!(
            "{} {} {} {} {}",
            m.title, m.year, m.episode, m.path, m.summary
        );
        if let Some(v) = &m.info {
            s.push_str(&format!(" {} {} {} {}", v.title, v.year, v.genres, v.plot));
        }
        let lower = s.to_lowercase();
        q.split_whitespace().all(|t| lower.contains(t))
    }
    pub(super) fn toggle_batch(&mut self) {
        if self.matches.preview.take().is_some() {
            return;
        }
        self.message.clear();
        let q = self.search.to_lowercase();
        let folder = &self.folder;
        let movies = self
            .library
            .sources
            .iter()
            .enumerate()
            .filter(|(i, _)| self.source.is_none_or(|s| s == *i))
            .flat_map(|(i, (src, items))| {
                items.iter().filter(move |m| {
                    folder.as_ref().is_none_or(|(id, _)| {
                        super::groups::folder(i, src, m).is_some_and(|g| g.0 == *id)
                    })
                })
            })
            .filter(|m| self.matches_filter(m, &q));
        self.matches.preview = Some(
            self.matches
                .data
                .jobs(movies)
                .into_iter()
                .map(|j| (true, j))
                .collect(),
        );
    }
    pub(super) fn progress_ui(&mut self, ui: &mut Ui, p: &Palette) {
        if let Some((prog, n)) = &self.matches.progress {
            ui.horizontal_wrapped(|ui| {
                let done = prog.done.load(Ordering::Relaxed);
                ui.label(text(format!("{done} von {n} Titeln geprüft"), 14., p.text));
                if prog.stop.load(Ordering::Relaxed) {
                    ui.label("Wird beendet …");
                } else if action(ui, p, "Stoppen", false).clicked() {
                    prog.stop.store(true, Ordering::Relaxed);
                }
            });
        }
    }
    pub(super) fn preview_ui(&mut self, ui: &mut Ui, p: &Palette) {
        if action(ui, p, "‹  Zur Übersicht", false).clicked() {
            self.matches.preview = None;
            return;
        }
        ui.add_space(10.);
        ui.label(text("Filmdaten abgleichen", 22., p.text).family(art::heading()));
        ui.label(text("Nur markierte Titel gehen an Cinemeta. Das Jahr prüft MyMediathek auf deinem Mac. Nur eindeutige Treffer werden gespeichert. MetaHub liefert das Cover per Film-ID. Beschreibungen sind meist englisch.",14.,p.muted));
        let Some(rows) = self.matches.preview.as_mut() else {
            return;
        };
        if rows.is_empty() {
            ui.add_space(10.);
            ui.label("Keine offenen Spielfilme mit Jahr in dieser Auswahl. Du kannst auch einen einzelnen Film öffnen und nach dem Titel suchen.");
            return;
        }
        let count = rows.iter().filter(|(yes, _)| *yes).count();
        let mut start = false;
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            start = ui
                .add_enabled_ui(count > 0, |ui| {
                    action(ui, p, format!("{count} abgleichen"), true).clicked()
                })
                .inner;
            if action(
                ui,
                p,
                if count == rows.len() {
                    "Alle abwählen"
                } else {
                    "Alle auswählen"
                },
                false,
            )
            .clicked()
            {
                let yes = count != rows.len();
                for (selected, _) in rows.iter_mut() {
                    *selected = yes;
                }
            }
        });
        if start {
            let jobs: Vec<_> = rows
                .iter()
                .filter(|(yes, _)| *yes)
                .map(|(_, job)| job.clone())
                .collect();
            self.matches.preview = None;
            let progress = Arc::new(Progress::default());
            self.matches.progress = Some((progress.clone(), jobs.len()));
            self.start(ui.ctx(), "", move || {
                let (data, msg) = db::batch(&db::root(), &jobs, &progress)?;
                Ok(Update::Matched(data, msg))
            });
            return;
        }
        ui.separator();
        for (selected, j) in rows {
            ui.checkbox(selected, format!("{}  ·  {}", j.title, j.year));
        }
    }

    pub(super) fn movie_header(&mut self, ui: &mut Ui, p: &Palette, m: &Movie) {
        let Some(info) = &m.info else {
            ui.label(text(&m.title, 23., p.text).family(art::heading()));
            return;
        };
        if let Some(tex) = texture(&mut self.images, ui.ctx(), info) {
            let w = if ui.available_width() > 550. {
                148.
            } else {
                100.
            };
            ui.horizontal_top(|ui| {
                ui.add(
                    egui::Image::new((tex.id(), Vec2::new(w, w / tex.aspect_ratio())))
                        .corner_radius(6),
                );
                ui.add_space(6.);
                ui.vertical(|ui| header(ui, p, m, info));
            });
        } else {
            header(ui, p, m, info);
        }
        ui.add_space(8.);
        ui.separator();
    }

    pub(super) fn assign(&mut self, ctx: &egui::Context, id: String, hit: Option<Info>) {
        self.start(ctx,"Filmdaten werden aktualisiert …",move||{
            let dir=db::root();
            let mut data=Database::read(&dir)?;
            let pending=dir.join(format!("draft-{id}.json"));
            let msg=if let Some(hit)=hit {
                let info=if hit.ai_source.is_some(){hit}else{db::details(&dir,&hit)?};
                let cover=info.cover;
                data.0.insert(id,info);
                if cover {"Filmdaten gespeichert."} else {"Filmdaten gespeichert. Cover nicht verfügbar. Über „Aktualisieren“ erneut versuchen."}
            }else{
                data.0.remove(&id);
                "Zuordnung entfernt. Deine Videodatei bleibt unverändert."
            };
            data.save(&dir)?;
            if pending.is_file(){let _=fs::remove_file(pending);}
            Ok(Update::Matched(data,msg.into()))
        });
    }

    pub(super) fn match_ui(&mut self, ui: &mut Ui, p: &Palette, m: &Movie) {
        let id = db::identity(m);
        let ctx = ui.ctx().clone();
        if self.matches.current != id {
            self.matches.query = db::clean(&m.title);
            self.matches.current = id.clone();
            self.matches.draft = fs::read(db::root().join(format!("draft-{id}.json")))
                .ok()
                .and_then(|v| serde_json::from_slice::<Info>(&v).ok())
                .filter(|v| {
                    v.ai_source
                        .as_ref()
                        .is_some_and(|s| s.starts_with("https://"))
                })
                .map(|v| (id.clone(), v));
            self.matches.edit = false;
            self.matches.hits.clear();
            self.matches.notice.clear();
        }
        ui.add_enabled_ui(self.worker.is_none(),|ui|{
            ui.horizontal_wrapped(|ui|{
                let title=if m.info.is_some(){"Zuordnung ändern"}else{"Filmdaten suchen"};
                if action(ui,p,title,self.matches.edit).clicked(){self.matches.edit=!self.matches.edit;}
                if let Some(v)=&m.info{
                    if v.ai_source.is_none() && action(ui,p,"Aktualisieren",false).on_hover_text("Beschreibung, Cover und Bewertung über die Film-ID abrufen").clicked(){ self.assign(&ctx,id.clone(),Some(v.clone()));}
                    if action(ui,p,"Zuordnung entfernen",false).clicked(){self.assign(&ctx,id.clone(),None);}
                }
            });
            if m.info.is_none() && self.matches.draft.as_ref().is_some_and(|(key,_)|key==&id){
                let (_,draft)=self.matches.draft.clone().unwrap();
                ui.separator();
                ui.label(text("AI-Vorschlag · Bitte anhand der Quelle prüfen",16.,p.text).strong());
                if !draft.cover{ui.label("Das Bild war nicht verfügbar. Du kannst den Text trotzdem übernehmen.");}
                let mut sample=m.clone();
                sample.title=draft.title.clone();
                sample.info=Some(draft.clone());
                self.movie_header(ui,p,&sample);
                ui.horizontal_wrapped(|ui|{
                    if action(ui,p,"Übernehmen",true).clicked(){
                        self.assign(&ctx,id.clone(),Some(draft));
                        self.matches.draft=None;
                    }
                    if action(ui,p,"Verwerfen",false).clicked(){
                        let _=fs::remove_file(db::root().join(format!("draft-{id}.json")));
                        self.matches.draft=None;self.message.clear();
                    }
                });
                return;
            }
            if !self.matches.edit{return}
            ui.add_space(8.);
            ui.label(text("Nur der Suchbegriff geht an Cinemeta. Das Jahr dient zur Sortierung auf deinem Mac. Wähle den passenden Film aus. Das Poster kommt von MetaHub.",14.,p.muted));
            let mut search=false;
            ui.horizontal_wrapped(|ui|{
                let response=ui.add(egui::TextEdit::singleline(&mut self.matches.query).desired_width((ui.available_width()-115.).clamp(135.,440.)).hint_text("Filmtitel"));
                if response.changed(){self.matches.hits.clear();self.matches.notice.clear();}
                search=action(ui,p,"Suchen",true).clicked() || (response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter)));
            });
            if search{
                let q=self.matches.query.trim().to_string();
                let year=m.year.clone();
                self.matches.hits.clear();
                self.matches.notice.clear();
                self.start(&ctx,"Suche bei Cinemeta …", move||Ok(Update::Candidates(id,db::search(&q,&year)?)));
                return
            }
            if m.info.is_none(){
                ui.add_space(7.);
                ui.label(text(format!("Optional über Codex mit ChatGPT. Suchbegriff und Jahr ({}) gehen zur Websuche an OpenAI. Eine deutsche Beschreibung und ein neues Bild nutzen dein Kontingent. Erst nach deiner Bestätigung zuordnen.",if m.year.is_empty(){"unbekannt"}else{&m.year}),13.,p.muted));
                if action(ui,p,"AI-Websuche und Cover erstellen",false).clicked(){
                    let title=self.matches.query.trim().to_owned();
                    let year=m.year.clone();
                    self.start(&ctx,"AI recherchiert und erstellt ein Cover …",move||{
                        let v=super::research::run(&title,&year)?;
                        let dir=db::root();
                        super::prepare(&dir)?;
                        db::atomic(&dir.join(format!("draft-{id}.json")),&serde_json::to_vec(&v).map_err(|_|"Ungültiger Vorschlag.")?)?;
                        Ok(Update::Research(id,v))
                    });
                    return
                }
            }
            if !self.matches.notice.is_empty(){ui.label(&self.matches.notice);}
            let mut picked=None;
            for hit in &self.matches.hits {
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    if action(ui,p,"Übernehmen",false).clicked(){picked=Some(hit.clone());}
                    ui.label(text(format!("{} ({})",hit.title,hit.year),15.,p.text));
                    ui.hyperlink_to("IMDb",format!("https://www.imdb.com/title/{}/",hit.id));
                });
            }
            if let Some(hit)=picked{self.assign(&ctx,id,Some(hit));}
        });
    }

    pub(super) fn demo_matches(&mut self) {
        // Only explicit QA fixtures, never the private index.
        let Some(examples) = fs::read(db::root().join("examples.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Info>>(&bytes).ok())
        else {
            return;
        };
        for ((_, movies), info) in self.library.sources.iter_mut().zip(examples) {
            let m = &mut movies[0];
            m.title = info.title.clone();
            m.year = info.year.clone();
            m.group = "Filme".into();
            m.path = format!("{} ({}).mp4", m.title, m.year);
            m.format = "MP4".into();
            self.matches.data.0.insert(db::identity(m), info.clone());
            m.info = Some(info);
        }
        match std::env::var("MYMEDIATHEK_SHOT_MATCHES").as_deref() {
            Ok("detail") => self.chosen = Some((0, 0)),
            Ok("preview") => self.toggle_batch(),
            _ => {}
        }
    }
}

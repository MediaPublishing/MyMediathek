//! Hero banner, Continue Watching shelf, and the paginated Library / Saved / History / Follows views.

use crate::{
    art,
    catalog::{self, Film},
    preview,
    ui::{
        icons::Glyph,
        theme::{text, Palette, LIST_ROW},
        widgets::{
            action, card, card_height, collapse_whitespace, glyph_button, group_digits,
            icon_action, list_row, round_icon, CardAction,
        },
    },
    App, Page,
};
use egui::{Align, Color32, Frame, Layout, Margin, RichText, ScrollArea, Ui, Vec2};
use std::time::Duration;

/// Computes a right-aligned, ~16:9-proportioned image frame inside a hero banner so wide windows
/// show the whole scene cleanly without over-zooming and cutting off people's heads.
pub fn hero_image_rect(rect: egui::Rect) -> egui::Rect {
    let target_w = (rect.height() * 1.92)
        .clamp(rect.width() * 0.46, rect.width() * 0.68)
        .min(rect.width());
    egui::Rect::from_min_max(
        egui::pos2(rect.right() - target_w, rect.top()),
        rect.right_bottom(),
    )
}

/// Paints the shared Netflix-style dark hero backdrop with a right-aligned, top-biased image and
/// smooth left/bottom fades used by both Mediathek and Internet Archive `Entdecken`.
pub fn paint_hero_backdrop(
    painter: &egui::Painter,
    p: &Palette,
    rect: egui::Rect,
    preview: Option<&egui::TextureHandle>,
    fallback_channel: &str,
) {
    painter.rect_filled(rect, 10, p.image_base);
    let image = hero_image_rect(rect);
    let bp = painter.with_clip_rect(rect);
    if let Some(preview) = preview {
        preview::paint_aligned(&bp, image, preview, 0.10);
    } else {
        art::channel_background(&bp, image, fallback_channel);
    }
    art::shade(
        &bp,
        image,
        false,
        &[
            (0., Color32::TRANSPARENT),
            (0.62, Color32::from_black_alpha(20)),
            (1., Color32::from_black_alpha(145)),
        ],
    );
    art::shade(
        &bp,
        image,
        true,
        &[
            (0., p.image_base),
            (0.28, Color32::from_black_alpha(165)),
            (0.62, Color32::from_black_alpha(28)),
            (1., Color32::TRANSPARENT),
        ],
    );
}

/// Shared deterministic hero height used identically by Mediathek and Internet Archive `Entdecken`.
pub fn hero_height(width: f32) -> f32 {
    if width < 620. {
        248.
    } else {
        312.
    }
}

impl App {
    pub fn hero(&mut self, ui: &mut Ui, p: &Palette, film: &Film) -> egui::Rect {
        let width = ui.available_width();
        let compact = width < 620.;
        // Keep headline and summary neatly on the left dark side while the full 16:9 image shines on the right.
        let inner_w = (width - 56.).max(120.);
        let title_width = inner_w.min(if compact {
            440.
        } else {
            (width * 0.52).clamp(420., 640.)
        });
        let text_width = inner_w.min(if compact { 420. } else { (width * 0.48).clamp(380., 540.) });
        let title_chars = film.title.chars().count();
        let title_size = if compact {
            if title_chars > 38 {
                22.
            } else {
                26.
            }
        } else if title_chars > 46 {
            28.
        } else if title_chars > 26 {
            34.
        } else {
            38.
        };
        let mut title = egui::text::LayoutJob::simple(
            film.title.clone(),
            egui::FontId::new(title_size, art::heading()),
            art::rgb(0xf6f4f9),
            title_width,
        );
        title.wrap.max_rows = 2;
        let description = if film.description.is_empty() {
            None
        } else {
            let plain = collapse_whitespace(&film.description);
            let mut job = egui::text::LayoutJob::simple(
                plain.clone(),
                egui::FontId::proportional(14.5),
                art::rgb(0xe1e9e8),
                text_width,
            );
            job.wrap.max_rows = 2;
            Some((job, plain))
        };
        let gap = ui.spacing().item_spacing.y;
        let title_galley = ui.painter().layout_job(title.clone());
        let title_elided = title_galley.elided;
        let title_height = title_galley.size().y;
        let (description_height, description_elided) =
            description.as_ref().map_or((0., false), |(job, _)| {
                let galley = ui.painter().layout_job(job.clone());
                (galley.size().y + gap, galley.elided)
            });
        let content_height =
            16. + gap + title_height + gap + 17. + description_height + gap + 10. + 40.;
        let height = hero_height(width);
        let top_space = (height - 40. - content_height).max(0.);
        let preview = self.previews.get(ui.ctx(), film).cloned();
        let mut frame = Frame::new()
            .inner_margin(Margin::symmetric(24, 20))
            .begin(ui);
        let content = &mut frame.content_ui;
        content.set_width((width - 48.).max(100.));
        content.set_min_height(height - 40.);
        let rect = egui::Rect::from_min_size(
            content.min_rect().min - Vec2::new(24., 20.),
            Vec2::new(width, height),
        );
        paint_hero_backdrop(content.painter(), p, rect, preview.as_ref(), &film.channel);
        content.add_space(top_space);
        content.scope(|ui| {
            ui.set_max_width(title_width);
            ui.add(
                egui::Label::new(
                    RichText::new(if self.demo { "BEISPIEL" } else { "" })
                        .size(12.)
                        .color(p.accent_dark)
                        .family(art::heading()),
                )
                .show_tooltip_when_elided(false),
            );
            hero_label_with_tooltip(ui, p, title, title_elided, &film.title, true);
        });
        content.scope(|ui| {
            ui.set_max_width(text_width);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        [film.channel.as_ref(), film.topic.as_ref()]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .map(str::to_owned)
                            .chain((film.seconds > 0).then(|| format!("{} Min.", film.seconds / 60)))
                            .collect::<Vec<_>>()
                            .join("  ·  "),
                    )
                    .size(13.)
                    .color(art::rgb(0xc9dcd9)),
                )
                .show_tooltip_when_elided(false),
            );
            if let Some((job, plain)) = description {
                hero_label_with_tooltip(ui, p, job, description_elided, &plain, false);
            }
        });
        content.add_space(10.);
        content.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            let playable = catalog::is_web(film.quality(self.profile.quality));
            if playable && icon_action(ui, p, Glyph::Play, "Abspielen", true, false).clicked() {
                self.show_film(film);
                self.play(film);
            }
            if icon_action(ui, p, Glyph::Info, "Details", !playable, false).clicked() {
                self.show_film(film);
            }
            if playable
                && round_icon(ui, p, Glyph::Download, "Herunterladen", false, true).clicked()
            {
                let ctx = ui.ctx().clone();
                self.download(&ctx, film);
            }
            let saved = self.saved(film);
            if round_icon(
                ui,
                p,
                if saved { Glyph::Check } else { Glyph::Bookmark },
                if saved {
                    "Gemerkt · von der Merkliste entfernen"
                } else {
                    "Merken"
                },
                saved,
                true,
            )
            .clicked()
            {
                self.bookmark(film);
            }
        });
        frame.end(ui).rect
    }

    pub fn continue_watching(&mut self, ui: &mut Ui, p: &Palette) {
        if self.unfinished.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut chosen = None;
        let mut play_chosen = None;
        let mut drop_from_row = None;
        let mut download_film = None;
        let mut bookmark_film = None;
        ScrollArea::horizontal()
            .id_salt("continue_watching")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for film in self.unfinished.iter().filter(|f| crate::catalog::is_mediathek(f)).take(12) {
                        let saved = self.saved(film);
                        let progress = self.progress(film);
                        let force_hover = self.shot_hover(&film.url);
                        let preview = self.previews.get(&ctx, film);
                        match card(
                            ui,
                            p,
                            film,
                            190.,
                            preview,
                            saved,
                            progress,
                            "Aus „Weiterschauen“ entfernen",
                            force_hover,
                        ) {
                            CardAction::Remove => drop_from_row = Some(film.clone()),
                            CardAction::Open => chosen = Some(film.clone()),
                            CardAction::Play => play_chosen = Some(film.clone()),
                            CardAction::Download => download_film = Some(film.clone()),
                            CardAction::Bookmark => bookmark_film = Some(film.clone()),
                            CardAction::None => {}
                        }
                    }
                });
            });
        ui.add_space(12.);
        if let Some(film) = bookmark_film {
            self.bookmark(&film);
        } else if let Some(film) = download_film {
            self.download(&ctx, &film);
        } else if let Some(film) = drop_from_row {
            self.unfinished.retain(|entry| entry.url != film.url);
            self.profile.playback_positions.remove(&film.url);
            self.status = format!("„{}“ aus „Weiterschauen“ entfernt", film.title);
            self.save();
        } else if let Some(film) = play_chosen {
            self.play(&film);
            self.selected = Some(film);
            self.selected_row = None;
        } else if let Some(film) = chosen {
            self.show_film(&film);
        }
    }

    pub fn browse(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        if self.page == Page::Discover {
            self.discover(ui, p);
            return;
        }
        if self.page == Page::Follows {
            p.panel_frame(12).show(ui, |ui| {
                if ui
                    .checkbox(
                        &mut self.profile.auto_record,
                        "Neue Folgen beim Aktualisieren automatisch speichern",
                    )
                    .changed()
                {
                    self.save();
                }
                if self.profile.auto_record {
                    ui.label(text(
                        "Bis zu 12 passende Folgen aus den letzten sieben Tagen pro Aktualisierung.",
                        12.,
                        p.muted,
                    ));
                }
                ui.horizontal_wrapped(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.follow_input)
                            .hint_text("Thema abonnieren"),
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (action(ui, p, "Hinzufügen", false).clicked() || enter)
                        && !self.follow_input.trim().is_empty()
                    {
                        let pair = (
                            String::new(),
                            std::mem::take(&mut self.follow_input).trim().to_owned(),
                        );
                        if !self.profile.follows.contains(&pair) {
                            self.profile.follows.push(pair);
                            self.modified = true;
                            self.save();
                        }
                    }
                });
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, (channel, topic)) in self.profile.follows.iter().enumerate() {
                        let label = if channel.is_empty() {
                            format!("×  {topic}")
                        } else {
                            format!("×  {topic} ({channel})")
                        };
                        let resp = ui.button(label);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            remove = Some(i);
                        }
                    }
                });
                if let Some(i) = remove {
                    self.profile.follows.remove(i);
                    self.modified = true;
                    self.save();
                }
            });
            ui.add_space(6.);
        }
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(text(self.page.label(), 24., p.text).family(art::heading()));
                ui.label(text(
                    format!("{} Sendungen", group_digits(self.results.len())),
                    12.,
                    p.muted,
                ));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                if glyph_button(ui, p, Glyph::List, "Als Liste anzeigen", self.list).clicked() {
                    self.list = true;
                }
                if glyph_button(ui, p, Glyph::Grid, "Als Kacheln anzeigen", !self.list).clicked() {
                    self.list = false;
                }
                ui.spacing_mut().item_spacing.x = 9.;
                if self.page == Page::Library && !self.list {
                    let mut tile_width = self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
                    if ui
                        .add(
                            egui::Slider::new(&mut tile_width, 112.0..=320.0)
                                .show_value(false)
                                .text("Kachelgröße"),
                        )
                        .changed()
                    {
                        self.profile.tile_width = Some(tile_width);
                        self.save();
                    }
                }
            });
        });
        if !self.error.is_empty() {
            ui.label(text(&self.error, 14., p.warning));
        }
        let alive_archived: Vec<Film> = if self.page == Page::Saved {
            self.archived_saved
                .iter()
                .filter(|film| self.archived_alive.get(&film.url) == Some(&true))
                .map(Film::archived_display)
                .collect()
        } else {
            Vec::new()
        };
        if self.searching && self.results.is_empty() {
            ui.label(text("Sendungen werden gesucht …", 14., p.muted));
        } else if self.results.is_empty() && alive_archived.is_empty() && !self.archived_checking {
            ui.add_space(12.);
            ui.label(text(
                if self.page == Page::Saved {
                    "Hier erscheinen deine gemerkten Sendungen."
                } else {
                    "Keine Sendungen für diese Auswahl."
                },
                14.,
                p.muted,
            ));
        }
        if self.page == Page::Saved && !self.searching {
            self.saved_recs_panel(ui, p);
        }
        let width = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let tile_width = self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
        let columns = if self.list {
            1
        } else {
            ((width + gap) / (tile_width + gap)).floor().max(1.) as usize
        };
        let item_width = ((width - (columns - 1) as f32 * gap - 1.) / columns as f32).max(1.);
        if self.page == Page::Saved && (!alive_archived.is_empty() || self.archived_checking) {
            ui.add_space(4.);
            let header_label = match (alive_archived.len(), self.archived_checking) {
                (0, true) => "Außerhalb der aktuellen Filmliste · prüfe Links …".to_owned(),
                (n, true) => format!("Außerhalb der aktuellen Filmliste ({n} verfügbar · prüfe …)"),
                (n, false) => format!("Außerhalb der aktuellen Filmliste ({n})"),
            };
            let can_expand = !alive_archived.is_empty();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(22., 22.),
                    if can_expand {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                let glyph = if self.archived_open && can_expand {
                    Glyph::Down
                } else {
                    Glyph::Forward
                };
                glyph.paint(ui.painter(), rect.center(), p.muted);
                let label_resp = ui.add(
                    egui::Label::new(text(header_label, 14., p.text).strong()).sense(
                        if can_expand {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    ),
                );
                if can_expand && (response.hovered() || label_resp.hovered()) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if can_expand && (response.clicked() || label_resp.clicked()) {
                    self.archived_open = !self.archived_open;
                }
                if self.archived_checking {
                    ui.add(egui::Spinner::new().size(14.));
                }
            });
            if self.archived_open && !alive_archived.is_empty() {
                ui.add_space(6.);
                let mut open_archived = None;
                let mut play_archived = None;
                let mut remove_archived = None;
                ScrollArea::vertical()
                    .id_salt("archived")
                    .max_height(340.)
                    .auto_shrink([false, true])
                    .show_rows(
                        ui,
                        if self.list {
                            LIST_ROW
                        } else {
                            card_height(item_width)
                        },
                        alive_archived.len().div_ceil(columns),
                        |ui, rows| {
                            for row in rows {
                                ui.horizontal(|ui| {
                                    for offset in 0..columns {
                                        let Some(film) = alive_archived.get(row * columns + offset)
                                        else {
                                            break;
                                        };
                                        let saved = self.saved(film);
                                        let progress = self.progress(film);
                                        let force_hover = self.shot_hover(&film.url);
                                        let preview = self.previews.get(&ctx, film);
                                        if self.list {
                                            if list_row(
                                                ui, p, film, item_width, preview, saved, progress,
                                            )
                                            .clicked()
                                            {
                                                open_archived = Some(film.clone());
                                            }
                                        } else {
                                            match card(
                                                ui,
                                                p,
                                                film,
                                                item_width,
                                                preview,
                                                saved,
                                                progress,
                                                "Aus der Merkliste entfernen",
                                                force_hover,
                                            ) {
                                                CardAction::Remove | CardAction::Bookmark => {
                                                    remove_archived = Some(film.clone())
                                                }
                                                CardAction::Play => {
                                                    play_archived = Some(film.clone())
                                                }
                                                CardAction::Download => {
                                                    self.download(&ctx, film);
                                                }
                                                CardAction::Open => {
                                                    open_archived = Some(film.clone())
                                                }
                                                CardAction::None => {}
                                            }
                                        }
                                    }
                                });
                            }
                        },
                    );
                if let Some(film) = remove_archived {
                    self.bookmark(&film);
                    self.archived_saved.retain(|f| f.url != film.url);
                } else if let Some(film) = play_archived {
                    self.play(&film);
                } else if let Some(film) = open_archived {
                    self.selected = Some(film);
                    self.selected_row = None;
                }
            }
            ui.add_space(6.);
        }
        let count = self.results.len();
        let mut chosen = None;
        let mut play_row = None;
        let mut hide_row = None;
        let mut download_row = None;
        let mut bookmark_row = None;
        ScrollArea::vertical()
            .id_salt(("results", self.next_revision))
            .auto_shrink([false, false])
            .show_rows(
                ui,
                if self.list {
                    LIST_ROW
                } else {
                    card_height(item_width)
                },
                count.div_ceil(columns),
                |ui, rows| {
                    for row in rows {
                        ui.horizontal(|ui| {
                            for offset in 0..columns {
                                let index = row * columns + offset;
                                let Some(&i) = self.results.get(index) else {
                                    break;
                                };
                                let film = &self.films[i];
                                let saved = self.saved(film);
                                let progress = self.progress(film);
                                let force_hover = self.shot_hover(&film.url);
                                let preview = self.previews.get(&ctx, film);
                                if self.list {
                                    if list_row(ui, p, film, item_width, preview, saved, progress)
                                        .clicked()
                                    {
                                        chosen = Some(index);
                                    }
                                } else {
                                    match card(
                                        ui,
                                        p,
                                        film,
                                        item_width,
                                        preview,
                                        saved,
                                        progress,
                                        if self.page == Page::Saved {
                                            "Von der Merkliste entfernen"
                                        } else {
                                            "Aus der Übersicht ausblenden"
                                        },
                                        force_hover,
                                    ) {
                                        CardAction::Remove => hide_row = Some(index),
                                        CardAction::Play => play_row = Some(index),
                                        CardAction::Download => download_row = Some(i),
                                        CardAction::Bookmark => bookmark_row = Some(i),
                                        CardAction::Open => chosen = Some(index),
                                        CardAction::None => {}
                                    }
                                }
                            }
                        });
                    }
                },
            );
        if let Some(i) = bookmark_row {
            let film = self.films[i].clone();
            self.bookmark(&film);
        }
        if let Some(i) = download_row {
            let film = self.films[i].clone();
            self.download(&ctx, &film);
        }
        self.apply_row_action(hide_row, play_row, chosen);
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

fn hero_label_with_tooltip(
    ui: &mut Ui,
    p: &Palette,
    job: egui::text::LayoutJob,
    elided: bool,
    full_text: &str,
    strong: bool,
) -> egui::Response {
    let response = ui.add(egui::Label::new(job).wrap().show_tooltip_when_elided(false));
    if elided {
        response.on_hover_ui(|ui| {
            ui.set_max_width(420.);
            let mut body: String = full_text.chars().take(800).collect();
            if full_text.chars().count() > 800 {
                body.push_str(" …");
            }
            let rich = text(body, if strong { 14. } else { 13. }, p.text);
            ui.label(if strong { rich.strong() } else { rich });
        })
    } else {
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Accent, Appearance};

    fn collect_text_colors(shape: &egui::epaint::Shape, out: &mut Vec<(String, bool, Color32)>) {
        match shape {
            egui::epaint::Shape::Text(text_shape) => {
                let full = text_shape.galley.text().to_owned();
                let elided = text_shape.galley.elided;
                for section in &text_shape.galley.job.sections {
                    let color = if section.format.color == Color32::PLACEHOLDER {
                        text_shape.override_text_color.unwrap_or(Color32::BLACK)
                    } else {
                        section.format.color
                    };
                    out.push((full.clone(), elided, color));
                }
            }
            egui::epaint::Shape::Vec(shapes) => {
                for s in shapes {
                    collect_text_colors(s, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn elided_hero_description_tooltip_uses_readable_light_theme_text_color() {
        let ctx = egui::Context::default();
        Palette::apply(&ctx, Appearance::Light, Accent::Coral);
        let p = Palette::resolve(true, Accent::Coral);
        let long_desc = "Die Justizbeamtin Amber sitzt nun selbst in einer Zelle. Sie weiß, wie tief die Verbrecherorganisation bis in den Polizeiapparat hinein vernetzt ist, und misstraut auch der Polizeichefin. Wenn sie helfen soll, den untergetauchten Kronzeugen in letzter Minute in den Gerichtssaal zu bringen, dann nur zu ihren Konditionen.";
        let hero_light_color = art::rgb(0xe1e9e8);

        let mut label_center = egui::Pos2::ZERO;
        let mut last_output = None;

        for (step, time) in [0.0, 0.2, 1.5, 2.0].into_iter().enumerate() {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1000., 600.),
                )),
                time: Some(time),
                ..Default::default()
            };
            if step == 1 {
                input.events.push(egui::Event::PointerMoved(label_center));
            }
            let mut output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(420.);
                        let mut job = egui::text::LayoutJob::simple(
                            long_desc.to_owned(),
                            egui::FontId::proportional(15.),
                            hero_light_color,
                            420.,
                        );
                        job.wrap.max_rows = 3;
                        let elided = ui.painter().layout_job(job.clone()).elided;
                        assert!(elided, "test description should elide at 3 rows");
                        let resp = hero_label_with_tooltip(ui, &p, job, elided, long_desc, false);
                        label_center = resp.rect.center();
                    });
                });
            });
            output.textures_delta.clear();
            last_output = Some(output);
        }

        let output = last_output.unwrap();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text_colors(&clipped.shape, &mut texts);
        }

        let tooltip_entries: Vec<_> = texts
            .iter()
            .filter(|(t, elided, _)| !*elided && t.contains("Konditionen"))
            .collect();
        assert!(
            !tooltip_entries.is_empty(),
            "hovering the elided hero description should render the full text tooltip"
        );
        for (_, _, color) in tooltip_entries {
            assert_eq!(
                *color, p.text,
                "tooltip text must use theme text color {:?}, not light hero color {:?}",
                p.text, hero_light_color
            );
        }
    }

    #[test]
    fn hero_image_rect_keeps_natural_aspect_on_wide_banners() {
        let wide = egui::Rect::from_min_size(egui::pos2(0., 0.), Vec2::new(1400., 312.));
        let img = hero_image_rect(wide);
        assert_eq!(img.right(), wide.right());
        assert_eq!(img.height(), wide.height());
        let aspect = img.aspect_ratio();
        assert!(
            aspect <= 2.2,
            "hero image box should stay close to 16:9 instead of over-cropping vertically: {aspect}"
        );
    }
}

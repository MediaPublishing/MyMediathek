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

impl App {
    pub fn hero(&mut self, ui: &mut Ui, p: &Palette, film: &Film) -> egui::Rect {
        let width = ui.available_width();
        let compact = width < 620. || ui.available_height() < 560.;
        // Give the 2-line headline plenty of horizontal room so long titles don't cut off early.
        let title_width = (width - 56.).min(if compact {
            460.
        } else {
            (width * 0.72).clamp(640., 880.)
        });
        let text_width = (width - 56.).min(if compact { 440. } else { 620. });
        let title_chars = film.title.chars().count();
        let title_size = if compact {
            if title_chars > 38 {
                24.
            } else {
                30.
            }
        } else if title_chars > 52 {
            30.
        } else if title_chars > 28 {
            36.
        } else {
            44.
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
            let mut job = egui::text::LayoutJob::simple(
                collapse_whitespace(&film.description),
                egui::FontId::proportional(15.),
                art::rgb(0xe1e9e8),
                text_width,
            );
            job.wrap.max_rows = if compact { 2 } else { 3 };
            Some(job)
        };
        let gap = ui.spacing().item_spacing.y;
        let title_height = ui.painter().layout_job(title.clone()).size().y;
        let description_height = description.as_ref().map_or(0., |job| {
            ui.painter().layout_job(job.clone()).size().y + gap
        });
        let content_height =
            16. + gap + title_height + gap + 17. + description_height + gap + 10. + 40.;
        let base: f32 = if compact { 232. } else { 354. };
        let height = base.max(content_height + 40. + 4.);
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
        let painter = content.painter();
        painter.rect_filled(rect, 7, p.image_base);
        let image = egui::Rect::from_min_max(
            rect.left_top() + Vec2::new(rect.width() * 0.18, 0.),
            rect.right_bottom(),
        );
        if let Some(preview) = &preview {
            preview::paint(painter, image, preview);
        } else {
            art::channel_background(painter, image, &film.channel);
        }
        art::shade(
            painter,
            image,
            false,
            &[
                (0., Color32::TRANSPARENT),
                (0.5, Color32::from_black_alpha(26)),
                (1., Color32::from_black_alpha(155)),
            ],
        );
        art::shade(
            painter,
            image,
            true,
            &[
                (0., p.image_base),
                (0.44, Color32::from_black_alpha(175)),
                (0.82, Color32::from_black_alpha(30)),
                (1., Color32::TRANSPARENT),
            ],
        );
        content.add_space(top_space);
        content.scope(|ui| {
            ui.set_max_width(title_width);
            ui.label(
                RichText::new(if self.demo { "BEISPIEL" } else { "" })
                    .size(12.)
                    .color(p.accent_dark)
                    .family(art::heading()),
            );
            ui.label(title);
        });
        content.scope(|ui| {
            ui.set_max_width(text_width);
            ui.label(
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
            );
            if let Some(description) = description {
                ui.label(description);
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
        let mut drop_from_row = None;
        ScrollArea::horizontal()
            .id_salt("continue_watching")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for film in self.unfinished.iter().take(12) {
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
                            CardAction::Open | CardAction::Play => chosen = Some(film.clone()),
                            CardAction::None => {}
                        }
                    }
                });
            });
        ui.add_space(12.);
        if let Some(film) = drop_from_row {
            self.unfinished.retain(|entry| entry.url != film.url);
            self.profile.playback_positions.remove(&film.url);
            self.status = format!("„{}“ aus „Weiterschauen“ entfernt", film.title);
            self.save();
        } else if let Some(film) = chosen {
            self.play(&film);
            self.selected = Some(film);
            self.selected_row = None;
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
                    ui.add(
                        egui::TextEdit::singleline(&mut self.follow_input)
                            .hint_text("Thema abonnieren"),
                    );
                    if action(ui, p, "Hinzufügen", false).clicked()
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
                        if ui.button(label).clicked() {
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
        if self.searching && self.results.is_empty() {
            ui.label(text("Sendungen werden gesucht …", 14., p.muted));
        } else if self.results.is_empty() {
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
        if self.page == Page::Saved && !self.archived_saved.is_empty() {
            let mut open_archived = None;
            ui.label(text("Außerhalb der aktuellen Filmliste", 15., p.text).strong());
            ScrollArea::vertical()
                .id_salt("archived")
                .max_height(135.)
                .show_rows(ui, 24., self.archived_saved.len(), |ui, rows| {
                    for row in rows {
                        let film = &self.archived_saved[row];
                        if ui
                            .button(if film.title.is_empty() {
                                &film.url
                            } else {
                                &film.title
                            })
                            .clicked()
                        {
                            open_archived = Some(film.clone());
                        }
                    }
                });
            if let Some(film) = open_archived {
                self.selected = Some(film);
                self.selected_row = None;
            }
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
        let count = self.results.len();
        let mut chosen = None;
        let mut play_row = None;
        let mut hide_row = None;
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
                                        "Aus der Übersicht ausblenden",
                                        force_hover,
                                    ) {
                                        CardAction::Remove => hide_row = Some(index),
                                        CardAction::Play => play_row = Some(index),
                                        CardAction::Open => chosen = Some(index),
                                        CardAction::None => {}
                                    }
                                }
                            }
                        });
                    }
                },
            );
        self.apply_row_action(hide_row, play_row, chosen);
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

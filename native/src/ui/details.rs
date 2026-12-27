//! Programme detail view and horizontal "More from this series" shelf.

use crate::{
    art,
    catalog::{self, Film},
    ui::{
        icons::{rounded_triangle, Glyph},
        theme::{text, Palette},
        widgets::{
            card, download_label, glyph_button_sized, group_digits, icon_action, more_links,
            program_text, round_icon, CardAction,
        },
    },
    App,
};
use egui::{Align, Color32, Frame, Layout, Margin, ScrollArea, Stroke, Ui, Vec2};
use std::collections::HashSet;

fn visible_episodes(
    indices: &[usize],
    films: &[Film],
    seen: &HashSet<String>,
    hide_seen: bool,
) -> Vec<usize> {
    indices
        .iter()
        .copied()
        .filter(|&i| !hide_seen || !seen.contains(&films[i].url))
        .take(40)
        .collect()
}

impl App {
    pub fn details(&mut self, ui: &mut Ui, p: &Palette, film: &Film) {
        let ctx = ui.ctx().clone();
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.selected = None;
            return;
        }
        let row = self.current_row();
        if let Some(row) = row.filter(|_| !ctx.egui_wants_keyboard_input()) {
            let step = ctx.input_mut(|input| {
                if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) && row > 0 {
                    Some(row - 1)
                } else if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                    && row + 1 < self.results.len()
                {
                    Some(row + 1)
                } else {
                    None
                }
            });
            if let Some(step) = step {
                self.open_details(step);
                return;
            }
        }
        let mut leave = false;
        let mut step = None;
        let bar_width = ui.available_width();
        ui.allocate_ui_with_layout(
            Vec2::new(bar_width, 40.),
            Layout::left_to_right(Align::Center),
            |ui| {
                if round_icon(
                    ui,
                    p,
                    Glyph::Back,
                    "Zurück zur Übersicht (Esc)",
                    false,
                    true,
                )
                .clicked()
                {
                    leave = true;
                }
                if let Some(row) = row {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        let mut next = None;
                        let mut previous = None;
                        ui.add_enabled_ui(row + 1 < self.results.len(), |ui| {
                            next = Some(round_icon(
                                ui,
                                p,
                                Glyph::Forward,
                                "Nächste Sendung (Pfeil rechts)",
                                false,
                                false,
                            ));
                        });
                        ui.add_enabled_ui(row > 0, |ui| {
                            previous = Some(round_icon(
                                ui,
                                p,
                                Glyph::Back,
                                "Vorherige Sendung (Pfeil links)",
                                false,
                                false,
                            ));
                        });
                        if next.is_some_and(|r| r.clicked()) {
                            step = Some(row + 1);
                        }
                        if previous.is_some_and(|r| r.clicked()) {
                            step = Some(row - 1);
                        }
                        ui.add_space(6.);
                        ui.label(text(
                            format!(
                                "{} von {}",
                                group_digits(row + 1),
                                group_digits(self.results.len())
                            ),
                            13.,
                            p.muted,
                        ));
                    });
                }
            },
        );
        if leave {
            self.selected = None;
            return;
        }
        if let Some(step) = step {
            self.open_details(step);
            return;
        }
        ui.add_space(10.);
        ScrollArea::vertical()
            .id_salt(("details", &film.url))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let wide = avail_w >= 860.;
                let cover_w = if wide {
                    (avail_w * 0.44).clamp(320., 560.)
                } else {
                    let max_h = (ctx.content_rect().height() * 0.45).max(180.);
                    avail_w.min(max_h * 16. / 9.)
                };
                let cover_size = Vec2::new(cover_w, cover_w * 9. / 16.);
                let playable = catalog::is_web(&film.url);
                let texture = self.previews.get(&ctx, film).cloned();

                let mut play_clicked = false;
                let paint_poster = |ui: &mut Ui, play_clicked: &mut bool| {
                    let (rect, picture) = ui.allocate_exact_size(
                        cover_size,
                        if playable {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    let painter = ui.painter().with_clip_rect(rect);
                    if let Some(tex) = &texture {
                        crate::preview::paint(&painter, rect, tex);
                    } else {
                        art::channel_background(&painter, rect, &film.channel);
                    }
                    art::channel_badge(
                        &painter,
                        rect.min + Vec2::new(12., 12.),
                        &film.channel,
                        24.,
                    );
                    if playable {
                        let hover = ctx.animate_bool_with_time(
                            picture.id.with("hover"),
                            picture.hovered(),
                            0.15,
                        );
                        painter.rect_filled(
                            rect,
                            0,
                            Color32::from_black_alpha((30. + 70. * hover) as u8),
                        );
                        let radius = 32. + 4. * hover;
                        painter.circle_filled(
                            rect.center(),
                            radius,
                            p.accent.gamma_multiply(0.85 + 0.15 * hover),
                        );
                        let c = rect.center() + Vec2::new(3., 0.);
                        rounded_triangle(
                            &painter,
                            [
                                c + Vec2::new(-8.5, -12.),
                                c + Vec2::new(12., 0.),
                                c + Vec2::new(-8.5, 12.),
                            ],
                            3.,
                            p.on_accent,
                        );
                        if picture.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if picture.on_hover_text("Abspielen").clicked() {
                            *play_clicked = true;
                        }
                    }
                };

                let render_info = |app: &mut App, ui: &mut Ui, play_clicked: &mut bool| {
                    program_text(ui, &film.title, 28., p.text, 3, art::heading());
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        let mut facts = vec![film.date.clone()];
                        if film.seconds >= 60 {
                            facts.push(format!("{} Min.", film.seconds / 60));
                        }
                        facts.retain(|fact| !fact.is_empty());
                        if !film.topic.is_empty() && film.topic.as_ref() != film.title {
                            facts.insert(0, film.topic.to_string());
                        }
                        ui.label(text(facts.join("  ·  "), 14., p.muted));
                        for (available, tag) in [
                            (film.live(), "LIVE"),
                            (film.has_hd(), "HD"),
                            (film.has_subtitles(), "UT"),
                            (film.audio_description(), "AD"),
                            (film.sign_language(), "DGS"),
                        ] {
                            if available {
                                Frame::new()
                                    .stroke(Stroke::new(1., p.line))
                                    .corner_radius(4)
                                    .inner_margin(Margin::symmetric(5, 1))
                                    .show(ui, |ui| ui.label(text(tag, 11., p.muted).strong()));
                            }
                        }
                    });
                    ui.add_space(12.);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8., 8.);
                        if playable {
                            let resume = app
                                .progress(film)
                                .is_some_and(|prog| prog > 0. && prog < 1.);
                            if icon_action(
                                ui,
                                p,
                                Glyph::Play,
                                if resume { "Weiterschauen" } else { "Abspielen" },
                                true,
                                false,
                            )
                            .clicked()
                            {
                                *play_clicked = true;
                            }
                        }
                        let saved = app.saved(film);
                        if icon_action(
                            ui,
                            p,
                            if saved { Glyph::Check } else { Glyph::Bookmark },
                            if saved { "Gemerkt" } else { "Merken" },
                            false,
                            saved,
                        )
                        .on_hover_text(if saved {
                            "Von der Merkliste entfernen"
                        } else {
                            "Auf die Merkliste setzen"
                        })
                        .clicked()
                        {
                            app.bookmark(film);
                        }
                        if playable {
                            let qualities: Vec<_> = [
                                (0, "Standard", &film.url),
                                (1, "HD", &film.hd),
                                (2, "Klein", &film.low),
                            ]
                            .into_iter()
                            .filter(|(_, _, url)| catalog::is_web(url))
                            .collect();
                            let trigger =
                                icon_action(ui, p, Glyph::Download, "Download", false, false)
                                    .on_hover_text(download_label("Herunterladen", &film.size));
                            if qualities.len() == 1 {
                                if trigger.clicked() {
                                    app.download_quality(&ctx, film, qualities[0].0);
                                }
                            } else {
                                egui::Popup::menu(&trigger).show(|ui| {
                                    ui.label(text("Qualität wählen", 12., p.muted));
                                    for (quality, name, _) in qualities {
                                        let label = download_label(
                                            name,
                                            if quality == 0 { &film.size } else { "" },
                                        );
                                        if ui.button(label).clicked() {
                                            app.download_quality(&ctx, film, quality);
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        }
                        let pair = (film.channel.to_string(), film.topic.to_string());
                        if !pair.1.is_empty() {
                            let following = app.profile.follows.contains(&pair);
                            let title = if following {
                                format!("Abonniert · Abo „{}“ beenden", pair.1)
                            } else {
                                format!(
                                    "„{}“ abonnieren: neue Folgen erscheinen unter Abos",
                                    pair.1
                                )
                            };
                            if icon_action(
                                ui,
                                p,
                                if following { Glyph::Check } else { Glyph::Bell },
                                if following { "Abonniert" } else { "Abo" },
                                false,
                                following,
                            )
                            .on_hover_text(&title)
                            .clicked()
                            {
                                if following {
                                    app.profile.follows.retain(|entry| entry != &pair);
                                } else {
                                    app.profile.follows.push(pair);
                                }
                                app.modified = true;
                                app.save();
                            }
                        }
                        let seen = app.profile.seen.contains(&film.url);
                        if round_icon(
                            ui,
                            p,
                            if seen { Glyph::Check } else { Glyph::Eye },
                            if seen {
                                "Gesehen · als ungesehen markieren"
                            } else {
                                "Als gesehen markieren"
                            },
                            seen,
                            true,
                        )
                        .clicked()
                        {
                            app.mark(film);
                        }
                        if playable
                            && round_icon(ui, p, Glyph::Copy, "Videolink kopieren", false, true)
                                .clicked()
                        {
                            ctx.copy_text(film.quality(app.profile.quality).to_owned());
                            app.status = "Videolink kopiert".into();
                        }
                        if catalog::is_web(&film.subtitle)
                            && round_icon(
                                ui,
                                p,
                                Glyph::Subtitles,
                                "Untertiteldatei öffnen",
                                false,
                                true,
                            )
                            .clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(&film.subtitle));
                        }
                        if catalog::is_web(&film.website)
                            && round_icon(
                                ui,
                                p,
                                Glyph::External,
                                "Auf der Senderseite öffnen",
                                false,
                                true,
                            )
                            .clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(&film.website));
                            app.status = "Senderseite wird im Browser geöffnet".into();
                        }
                        let more = round_icon(
                            ui,
                            p,
                            Glyph::Info,
                            "Mehr erfahren: Wikipedia, Bewertungen, Besetzung",
                            false,
                            true,
                        );
                        egui::Popup::menu(&more).show(|ui| {
                            ui.set_min_width(230.);
                            ui.label(text("Mehr über diese Sendung", 12., p.muted));
                            for (name, url) in more_links(film) {
                                if ui.button(name).clicked() {
                                    ctx.open_url(egui::OpenUrl::new_tab(url));
                                    ui.close();
                                }
                            }
                        });
                    });
                    if !film.description.is_empty() {
                        ui.add_space(14.);
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width().min(760.));
                            ui.label(text(&film.description, 15., p.text));
                        });
                    }
                    if !film.geo.is_empty() {
                        let current_country = app.effective_country_display();
                        let blocked = current_country
                            .as_deref()
                            .is_some_and(|code| !film.available_in(code));
                        if blocked {
                            ui.add_space(8.);
                            Frame::new()
                                .fill(p.accent_tint)
                                .stroke(Stroke::new(1., p.warning))
                                .corner_radius(8)
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.label(text(
                                        format!(
                                            "Länderbeschränkung: Diese Sendung ist laut Sender nur in {} abrufbar (aktueller Standort: {}).",
                                            film.geo,
                                            current_country.as_deref().unwrap_or("unbekannt")
                                        ),
                                        13.,
                                        p.text,
                                    ));
                                });
                        } else {
                            ui.add_space(6.);
                            ui.label(text(format!("Länderfreigabe: {}", film.geo), 11., p.muted));
                        }
                    }
                };

                if wide {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 24.;
                        paint_poster(ui, &mut play_clicked);
                        ui.vertical(|ui| {
                            render_info(self, ui, &mut play_clicked);
                        });
                    });
                } else {
                    paint_poster(ui, &mut play_clicked);
                    ui.add_space(14.);
                    render_info(self, ui, &mut play_clicked);
                }

                if play_clicked {
                    self.play(film);
                }
                self.more_episodes(ui, p, film);
                ui.add_space(20.);
            });
    }

    /// Other programmes of the same series (same channel and topic), deduplicated by title.
    fn more_episodes(&mut self, ui: &mut Ui, p: &Palette, film: &Film) {
        if film.topic.is_empty() {
            return;
        }
        if self
            .episodes
            .as_ref()
            .is_none_or(|(url, _)| *url != film.url)
        {
            let active_country = self.active_country().map(str::to_owned);
            let mut seen_titles: HashSet<&str> = HashSet::new();
            seen_titles.insert(&film.title);
            let mut found = Vec::new();
            for (index, other) in self.films.iter().enumerate() {
                if other.topic == film.topic
                    && other.channel == film.channel
                    && other.url != film.url
                    && !self.profile.hidden.contains(&other.url)
                    && active_country
                        .as_deref()
                        .is_none_or(|c| other.available_in(c))
                    && seen_titles.insert(other.title.as_str())
                {
                    found.push(index);
                }
            }
            self.episodes = Some((film.url.clone(), found));
        }
        let Some((_, all)) = self.episodes.as_ref() else {
            return;
        };
        if all.is_empty() {
            return;
        }
        // Filter before limiting the shelf so unseen episodes beyond the first 40 can move up.
        let episodes = visible_episodes(
            all,
            &self.films,
            &self.profile.seen,
            self.hide_seen_episodes,
        );
        ui.add_space(26.);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 30.;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    text(format!("Mehr aus „{}“", film.topic), 19., p.text).family(art::heading()),
                );
                ui.horizontal(|ui| {
                    let label = match episodes.len() {
                        1 => "1 Sendung".to_owned(),
                        n => format!("{n} Sendungen"),
                    };
                    ui.label(text(label, 12., p.muted));
                    let (icon, hint) = if self.hide_seen_episodes {
                        (Glyph::EyeOff, "Gesehene Sendungen einblenden")
                    } else {
                        (Glyph::Eye, "Gesehene Sendungen ausblenden")
                    };
                    if glyph_button_sized(ui, p, icon, hint, self.hide_seen_episodes, 30.).clicked()
                    {
                        self.hide_seen_episodes = !self.hide_seen_episodes;
                        ui.ctx().request_repaint();
                    }
                });
            });
        });
        if episodes.is_empty() {
            ui.label(text("Du hast alle Folgen gesehen.", 13., p.muted));
            return;
        }
        ui.add_space(4.);
        let ctx = ui.ctx().clone();
        let mut open = None;
        let mut play = None;
        let mut hide = None;
        let mut dl = None;
        let mut bm = None;
        let width = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let tile_width = self.profile.tile_width.unwrap_or(174.).clamp(112., 320.);
        let cols = ((width + gap) / (tile_width + gap)).floor().max(1.) as usize;
        let card_w = ((width - (cols - 1) as f32 * gap - 1.) / cols as f32).max(1.);
        let shown = (cols * 3).min(episodes.len());
        for row in episodes[..shown].chunks(cols) {
            ui.horizontal(|ui| {
                for &index in row {
                    let other = &self.films[index];
                    let saved = self.saved(other);
                    let progress = self.progress(other);
                    let force_hover = self.shot_hover(&other.url);
                    let preview = self.previews.get(&ctx, other);
                    match card(
                        ui,
                        p,
                        other,
                        card_w,
                        preview,
                        saved,
                        progress,
                        "Aus der Übersicht ausblenden",
                        force_hover,
                    ) {
                        CardAction::Remove => hide = Some(index),
                        CardAction::Play => play = Some(index),
                        CardAction::Download => dl = Some(index),
                        CardAction::Bookmark => bm = Some(index),
                        CardAction::Open => open = Some(index),
                        CardAction::None => {}
                    }
                }
            });
        }
        if let Some(index) = bm {
            let other = self.films[index].clone();
            self.bookmark(&other);
        } else if let Some(index) = dl {
            let other = self.films[index].clone();
            self.download(&ctx, &other);
        } else if let Some(index) = hide {
            let other = self.films[index].clone();
            if let Some((_, list)) = self.episodes.as_mut() {
                list.retain(|&i| i != index);
            }
            self.hide_film(&other);
        } else if let Some(index) = play.or(open) {
            let other = self.films[index].clone();
            self.selected_row = self.results.iter().position(|&i| i == index);
            self.detail_revision = self.next_revision;
            self.selected = Some(other.clone());
            if play.is_some() {
                self.play(&other);
            }
        }
    }
}

#[test]
fn seen_toggle_filters_before_the_limit_and_restores_the_shelf() {
    let films: Vec<_> = (0..42)
        .map(|i| Film {
            url: format!("demo:{i}"),
            ..Film::default()
        })
        .collect();
    let indices: Vec<_> = (0..films.len()).collect();
    let mut seen = films[..40]
        .iter()
        .map(|film| film.url.clone())
        .collect::<HashSet<_>>();
    assert_eq!(visible_episodes(&indices, &films, &seen, true), [40, 41]);
    seen.extend(films[40..].iter().map(|film| film.url.clone()));
    assert!(visible_episodes(&indices, &films, &seen, true).is_empty());
    assert_eq!(
        visible_episodes(&indices, &films, &seen, false),
        indices[..40]
    );
}

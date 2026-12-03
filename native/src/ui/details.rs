//! Programme detail view and horizontal "More from this series" shelf.

use crate::{
    art,
    catalog::{self, Film},
    ui::{
        icons::{rounded_triangle, Glyph},
        theme::{text, Palette},
        widgets::{
            card, download_label, group_digits, icon_action, more_links, program_text, round_icon,
            CardAction,
        },
    },
    App,
};
use egui::{Align, Color32, Frame, Layout, Margin, ScrollArea, Stroke, Ui, Vec2};
use std::collections::HashSet;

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
        let bar_width = ui.available_width().min(900.);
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
                ui.set_max_width(ui.available_width().min(900.));
                let max_height = (ctx.content_rect().height() * 0.5).max(180.);
                let width = ui.available_width().min(max_height * 16. / 9.);
                let size = Vec2::new(width, width * 9. / 16.);
                let playable = catalog::is_web(&film.url);
                let (rect, picture) = ui.allocate_exact_size(
                    size,
                    if playable {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                let painter = ui.painter().with_clip_rect(rect);
                if let Some(texture) = self.previews.get(&ctx, film) {
                    crate::preview::paint(&painter, rect, texture);
                    art::channel_badge(
                        &painter,
                        rect.min + Vec2::new(14., 14.),
                        &film.channel,
                        26.,
                    );
                } else {
                    art::channel_cover(&painter, rect, &film.channel, &film.topic);
                }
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
                    let radius = 34. + 4. * hover;
                    painter.circle_filled(
                        rect.center(),
                        radius,
                        p.accent.gamma_multiply(0.85 + 0.15 * hover),
                    );
                    let c = rect.center() + Vec2::new(3., 0.);
                    rounded_triangle(
                        &painter,
                        [
                            c + Vec2::new(-9., -13.),
                            c + Vec2::new(13., 0.),
                            c + Vec2::new(-9., 13.),
                        ],
                        3.,
                        p.on_accent,
                    );
                    if picture.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if picture.on_hover_text("Abspielen").clicked() {
                        self.play(film);
                    }
                }
                ui.add_space(18.);
                program_text(ui, &film.title, 30., p.text, 3, art::heading());
                ui.add_space(2.);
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
                ui.add_space(14.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8., 8.);
                    let playable = catalog::is_web(&film.url);
                    if playable {
                        let resume = self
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
                            self.play(film);
                        }
                    }
                    let saved = self.saved(film);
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
                        self.bookmark(film);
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
                        let trigger = icon_action(ui, p, Glyph::Download, "Download", false, false)
                            .on_hover_text(download_label("Herunterladen", &film.size));
                        if qualities.len() == 1 {
                            if trigger.clicked() {
                                self.download_quality(&ctx, film, qualities[0].0);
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
                                        self.download_quality(&ctx, film, quality);
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                    let pair = (film.channel.to_string(), film.topic.to_string());
                    if !pair.1.is_empty() {
                        let following = self.profile.follows.contains(&pair);
                        let title = if following {
                            format!("Abonniert · Abo „{}“ beenden", pair.1)
                        } else {
                            format!("„{}“ abonnieren: neue Folgen erscheinen unter Abos", pair.1)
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
                                self.profile.follows.retain(|entry| entry != &pair);
                            } else {
                                self.profile.follows.push(pair);
                            }
                            self.modified = true;
                            self.save();
                        }
                    }
                    let seen = self.profile.seen.contains(&film.url);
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
                        self.mark(film);
                    }
                    if playable
                        && round_icon(ui, p, Glyph::Copy, "Videolink kopieren", false, true)
                            .clicked()
                    {
                        ctx.copy_text(film.quality(self.profile.quality).to_owned());
                        self.status = "Videolink kopiert".into();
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
                        self.status = "Senderseite wird im Browser geöffnet".into();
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
                ui.add_space(16.);
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width().min(680.));
                    ui.label(text(&film.description, 15., p.text));
                });
                if !film.geo.is_empty() {
                    let current_country = self.effective_country_display();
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
                        ui.label(text(format!("Länderfreigabe: {}", film.geo), 11., p.muted));
                    }
                }
                self.more_episodes(ui, p, film);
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
            let mut seen_titles: HashSet<&str> = HashSet::new();
            seen_titles.insert(&film.title);
            let mut found = Vec::new();
            for (index, other) in self.films.iter().enumerate() {
                if other.topic == film.topic
                    && other.channel == film.channel
                    && other.url != film.url
                    && seen_titles.insert(other.title.as_str())
                {
                    found.push(index);
                    if found.len() >= 40 {
                        break;
                    }
                }
            }
            self.episodes = Some((film.url.clone(), found));
        }
        let Some((_, episodes)) = self.episodes.clone() else {
            return;
        };
        if episodes.is_empty() {
            return;
        }
        ui.add_space(26.);
        ui.horizontal(|ui| {
            ui.label(
                text(format!("Mehr aus „{}“", film.topic), 19., p.text).family(art::heading()),
            );
            ui.label(text(format!("{} Sendungen", episodes.len()), 12., p.muted));
        });
        ui.add_space(4.);
        let ctx = ui.ctx().clone();
        let mut open = None;
        let mut play = None;
        let mut hide = None;
        ScrollArea::horizontal()
            .id_salt(("episodes", &film.url))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for &index in &episodes {
                        let other = &self.films[index];
                        let saved = self.saved(other);
                        let progress = self.progress(other);
                        let force_hover = self.shot_hover(&other.url);
                        let preview = self.previews.get(&ctx, other);
                        match card(
                            ui,
                            p,
                            other,
                            220.,
                            preview,
                            saved,
                            progress,
                            "Aus der Übersicht ausblenden",
                            force_hover,
                        ) {
                            CardAction::Remove => hide = Some(index),
                            CardAction::Play => play = Some(index),
                            CardAction::Open => open = Some(index),
                            CardAction::None => {}
                        }
                    }
                });
            });
        if let Some(index) = hide {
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

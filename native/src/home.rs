//! Start page: rotating highlights, continue watching and a tabbed section
//! (fresh, watch list, history, subscriptions) whose tab order can be changed
//! by dragging. Every section can be folded away.

use crate::{
    art,
    catalog::Film,
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{action, card, focus_ring, glyph_button, group_digits, list_row, CardAction},
    },
    App, Page,
};
use egui::{pos2, Align, Color32, FontId, Layout, Rect, ScrollArea, Sense, Ui, Vec2};
use std::{
    collections::HashSet,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Tabs of the start page: stored key, label and the list they show.
pub const TABS: [(&str, &str, Page); 4] = [
    ("fresh", "Frisch", Page::Discover),
    ("saved", "Merkliste", Page::Saved),
    ("history", "Verlauf", Page::History),
    ("follows", "Abos", Page::Follows),
];

const ROTATE_SECONDS: f64 = 8.;
pub(crate) const CATALOG_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Up to eight programmes worth featuring: a real description, at least a
/// quarter of an hour long, no trailers, no future air dates, playable in the
/// active region, not hidden, and only one per series. When `channels` is non-empty,
/// picks highlights from those selected/preferred channels first.
pub fn pick_highlights(
    films: &[Film],
    active_country: Option<&str>,
    channels: &[String],
    hidden: &HashSet<String>,
) -> Vec<usize> {
    let now = now_unix();
    let select = |filter_channels: bool| -> Vec<usize> {
        let mut series = HashSet::new();
        let mut out = Vec::new();
        for (index, film) in films.iter().enumerate().take(6000) {
            if out.len() >= 8 {
                break;
            }
            if hidden.contains(&film.url) || !crate::catalog::is_mediathek(film) {
                continue;
            }
            if filter_channels
                && !channels
                    .iter()
                    .any(|c| film.channel.eq_ignore_ascii_case(c))
            {
                continue;
            }
            // Allow small clock skew (1 day) while excluding far-future schedule placeholders.
            let future = film.timestamp > 0 && film.timestamp > now + 86_400;
            let geo_blocked = active_country.is_some_and(|country| !film.available_in(country));
            if film.description.chars().count() < 40
                || film.seconds < 15 * 60
                || film.trailer()
                || future
                || geo_blocked
                || !series.insert((film.channel.as_ref(), film.topic.as_ref()))
            {
                continue;
            }
            out.push(index);
        }
        out
    };

    let mut out = if !channels.is_empty() {
        let filtered = select(true);
        if filtered.is_empty() {
            select(false)
        } else {
            filtered
        }
    } else {
        select(false)
    };

    if out.is_empty() && !films.is_empty() {
        if let Some(playable) = active_country.and_then(|country| {
            films.iter().position(|f| {
                !hidden.contains(&f.url)
                    && f.available_in(country)
                    && (channels.is_empty()
                        || channels.iter().any(|c| f.channel.eq_ignore_ascii_case(c)))
            })
        }) {
            out.push(playable);
        } else if let Some(playable) = active_country.and_then(|country| {
            films
                .iter()
                .position(|f| !hidden.contains(&f.url) && f.available_in(country))
        }) {
            out.push(playable);
        } else {
            out.push(0);
        }
    }
    out
}

impl App {
    /// Tab keys in the person's order; unknown keys are dropped, new ones appended.
    pub fn home_tabs(&self) -> Vec<&'static str> {
        let mut order: Vec<&'static str> = self
            .profile
            .home_tabs
            .iter()
            .filter_map(|key| TABS.iter().find(|(k, ..)| k == key).map(|(k, ..)| *k))
            .collect();
        for (key, ..) in TABS {
            if !order.contains(&key) {
                order.push(key);
            }
        }
        order
    }

    fn active_tab(&self) -> &'static str {
        TABS.iter()
            .find(|(key, ..)| *key == self.profile.home_tab)
            .map_or(self.home_tabs()[0], |(key, ..)| key)
    }

    /// The list the result search runs on: on the start page, the active tab's.
    pub fn source_page(&self) -> Page {
        if self.page == Page::Discover {
            let tab = self.active_tab();
            TABS.iter()
                .find(|(key, ..)| *key == tab)
                .map_or(Page::Discover, |(.., page)| *page)
        } else {
            self.page
        }
    }

    fn folded(&self, key: &str) -> bool {
        self.profile.collapsed.contains(key)
    }

    fn toggle_fold(&mut self, key: &str) {
        if !self.profile.collapsed.remove(key) {
            self.profile.collapsed.insert(key.to_owned());
        }
        self.save();
    }

    pub fn fold_chevron(ui: &mut Ui, p: &Palette, open: bool, title: &str) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
        if response.hovered() {
            ui.painter().circle_filled(rect.center(), 15., p.surface);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let glyph = if open { Glyph::Down } else { Glyph::Forward };
        glyph.paint(ui.painter(), rect.center(), p.muted);
        focus_ring(ui, p, &response, 15);
        response.on_hover_text(if open {
            format!("„{title}“ zuklappen")
        } else {
            format!("„{title}“ aufklappen")
        })
    }

    pub fn fold_header(&mut self, ui: &mut Ui, p: &Palette, key: &str, title: &str) -> bool {
        let open = !self.folded(key);
        let clicked = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let heading = ui.add(
                    egui::Label::new(
                        text(title, 22., if open { p.text } else { p.muted })
                            .family(art::heading()),
                    )
                    .sense(Sense::click()),
                );
                if heading.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let chevron = Self::fold_chevron(ui, p, open, title);
                heading.clicked() || chevron.clicked()
            })
            .inner;
        if clicked {
            self.toggle_fold(key);
        }
        !self.folded(key)
    }

    pub(crate) fn refresh_discovery(&mut self, ctx: &egui::Context) {
        let now = now_unix();
        // An episode can become current while the same catalog is still open.
        ctx.request_repaint_after(Duration::from_secs(60 - (now as u64 % 60)));
        if now / 60 != self.fresh_minute {
            self.fresh_minute = now / 60;
            self.modified = true;
        }
        if !self.busy && self.profile.catalog_path.is_empty()
            && self.catalog_due.is_some_and(|due| SystemTime::now() >= due)
            && ctx.input(|i| i.focused)
        {
            self.load_catalog(ctx, None);
        }
    }

    pub fn discover(&mut self, ui: &mut Ui, p: &Palette) {
        ScrollArea::vertical()
            .id_salt("home")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !self.highlights.is_empty() {
                    if self.fold_header(ui, p, "highlights", "Im Fokus") {
                        ui.add_space(4.);
                        self.carousel(ui, p);
                    }
                    ui.add_space(20.);
                }
                if self.unfinished.iter().any(crate::catalog::is_mediathek) {
                    if self.fold_header(ui, p, "continue", "Weiterschauen") {
                        ui.add_space(4.);
                        self.continue_watching(ui, p);
                    }
                    ui.add_space(20.);
                }
                self.tab_section(ui, p);
                ui.add_space(20.);
            });
    }

    fn carousel(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let count = self.highlights.len();
        let now = ctx.input(|i| i.time);
        if self.hero_since == 0. {
            self.hero_since = now;
        }
        let index = self.hero_index % count;
        let Some(film) = self.films.get(self.highlights[index]).cloned() else {
            return;
        };
        let rect = self.hero(ui, p, &film);
        if count < 2 {
            return;
        }
        let hovered = ui.rect_contains_pointer(rect);
        if hovered {
            self.hero_since = now;
        } else if now - self.hero_since >= ROTATE_SECONDS && self.shot.is_none() {
            self.hero_index = (index + 1) % count;
            self.hero_since = now;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(
            (ROTATE_SECONDS - (now - self.hero_since)).clamp(0.05, ROTATE_SECONDS),
        ));
        let painter = ui.painter();
        let step = 16.;
        let mut x = rect.right() - 28. - (count as f32 - 1.) * step - 10.;
        // At minimum width the bookmark occupies the same column as the dots.
        let y = rect.bottom() - if rect.width() < 560. { 10. } else { 22. };
        let mut jump = None;
        for dot in 0..count {
            let active = dot == index;
            let size = if active {
                Vec2::new(22., 6.)
            } else {
                Vec2::new(7., 7.)
            };
            let center = pos2(x + size.x / 2., y);
            let dot_rect = Rect::from_center_size(center, size);
            painter.rect_filled(
                dot_rect,
                3,
                if active {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(110)
                },
            );
            let hit = ui.interact(
                dot_rect.expand(6.),
                egui::Id::unique(("hero_dot", dot)),
                Sense::click(),
            );
            if hit.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if hit
                .on_hover_text(format!("Highlight {} von {count}", dot + 1))
                .clicked()
            {
                jump = Some(dot);
            }
            x += size.x + 9.;
        }
        if hovered {
            // Place prev/next buttons neatly in the top-right corner so they never overlap the headline.
            for (slot, glyph, delta, tip) in [
                (1., Glyph::Back, count - 1, "Vorheriges Highlight"),
                (0., Glyph::Forward, 1, "Nächstes Highlight"),
            ] {
                let center = pos2(rect.right() - 30. - slot * 48., rect.top() + 30.);
                let area = Rect::from_center_size(center, Vec2::splat(42.));
                let hit = ui.interact(
                    area,
                    egui::Id::unique(("hero_arrow", delta)),
                    Sense::click(),
                );
                painter.circle_filled(
                    center,
                    18.,
                    Color32::from_black_alpha(if hit.hovered() { 200 } else { 130 }),
                );
                glyph.paint(painter, center, Color32::WHITE);
                if hit.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if hit.on_hover_text(tip).clicked() {
                    jump = Some((index + delta) % count);
                }
            }
        }
        if let Some(dot) = jump {
            self.hero_index = dot;
            self.hero_since = now;
        }
    }

    fn tab_section(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let open = !self.folded("tabs");
        let tabs = self.home_tabs();
        let active = self.active_tab();
        let mut picked = None;
        let mut rects: Vec<Rect> = Vec::new();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for (index, key) in tabs.iter().enumerate() {
                let name = TABS
                    .iter()
                    .find(|(k, ..)| k == key)
                    .map_or("", |(_, name, _)| *name);
                let is_active = *key == active;
                let dragging = self.tab_drag == Some(index);
                let galley = ui.painter().layout_no_wrap(
                    name.to_owned(),
                    FontId::new(22., art::heading()),
                    p.text,
                );
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(galley.size().x + 20., 40.),
                    Sense::click_and_drag(),
                );
                let color = if dragging {
                    p.muted.gamma_multiply(0.5)
                } else if is_active && open {
                    p.text
                } else if response.hovered() {
                    p.text.gamma_multiply(0.85)
                } else {
                    p.muted
                };
                ui.painter().galley_with_override_text_color(
                    pos2(
                        rect.left() + 10.,
                        rect.center().y - galley.size().y / 2. - 2.,
                    ),
                    galley,
                    color,
                );
                if is_active && open {
                    ui.painter().rect_filled(
                        Rect::from_min_size(
                            pos2(rect.left() + 10., rect.bottom() - 4.),
                            Vec2::new(rect.width() - 20., 3.),
                        ),
                        2,
                        p.accent,
                    );
                }
                focus_ring(ui, p, &response, 8);
                if response.hovered() && self.tab_drag.is_none() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.drag_started() {
                    self.tab_drag = Some(index);
                }
                if response
                    .on_hover_text("Klicken zum Wechseln, ziehen zum Umsortieren")
                    .clicked()
                {
                    picked = Some(*key);
                }
                rects.push(rect);
            }
            let chevron = Self::fold_chevron(ui, p, open, "Sendungen");
            if chevron.clicked() {
                self.toggle_fold("tabs");
            }
            if open {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    if glyph_button(ui, p, Glyph::List, "Als Liste anzeigen", self.list).clicked() {
                        self.list = true;
                    }
                    if glyph_button(ui, p, Glyph::Grid, "Als Kacheln anzeigen", !self.list)
                        .clicked()
                    {
                        self.list = false;
                    }
                    ui.add_space(6.);
                    if action(ui, p, "Alle ansehen", false).clicked() {
                        let page = self.source_page();
                        self.go(if page == Page::Discover {
                            Page::Library
                        } else {
                            page
                        });
                    }
                });
            }
        });
        if let Some(from) = self.tab_drag {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let pointer_x = ctx.pointer_interact_pos().map_or(0., |pos| pos.x);
            let target = rects
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != from)
                .filter(|(_, r)| r.center().x < pointer_x)
                .count();
            let others: Vec<&Rect> = rects
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != from)
                .map(|(_, r)| r)
                .collect();
            let marker_x = if target == 0 {
                others.first().map_or(0., |r| r.left())
            } else {
                others.get(target - 1).map_or(0., |r| r.right())
            };
            if let Some(first) = rects.first() {
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(marker_x - 1.5, first.top() + 6.), Vec2::new(3., 28.)),
                    2,
                    p.accent,
                );
            }
            if ctx.input(|i| i.pointer.any_released()) {
                let mut order = tabs.clone();
                let moved = order.remove(from);
                order.insert(target.min(order.len()), moved);
                self.profile.home_tabs = order.into_iter().map(str::to_owned).collect();
                self.tab_drag = None;
                self.save();
            }
        }
        if let Some(key) = picked {
            if self.folded("tabs") {
                self.toggle_fold("tabs");
            }
            if self.profile.home_tab != key {
                self.profile.home_tab = key.to_owned();
                self.modified = true;
                self.save();
            }
        }
        if !open {
            return;
        }
        let page = self.source_page();
        ui.label(text(
            if self.searching && self.results.is_empty() {
                "Wird geladen …".to_owned()
            } else {
                format!("{} Sendungen", group_digits(self.results.len()))
            },
            12.,
            p.muted,
        ));
        ui.add_space(6.);
        if self.results.is_empty() && !self.searching {
            let empty_msg = match page {
                Page::Saved => "Noch nichts gemerkt. Über das Lesezeichen in den Details landet eine Sendung hier.",
                Page::History => "Noch nichts gesehen. Gesehene Sendungen erscheinen hier.",
                Page::Follows => "Noch keine Abos. Über die Glocke in den Details abonnierst du eine Sendereihe.",
                _ => "Keine Sendungen für diese Auswahl.",
            };
            ui.add_space(8.);
            ui.label(text(empty_msg, 14., p.muted));
            return;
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
        let shown = if self.list { 12 } else { columns * 4 }.min(self.results.len());
        let mut open_row = None;
        let mut play_row = None;
        let mut hide_row = None;
        let mut download_film = None;
        let mut bookmark_film = None;
        for row in 0..shown.div_ceil(columns) {
            ui.horizontal(|ui| {
                for offset in 0..columns {
                    let index = row * columns + offset;
                    if index >= shown {
                        break;
                    }
                    let film = &self.films[self.results[index]];
                    let saved = self.saved(film);
                    let progress = self.progress(film);
                    let force_hover = self.shot_hover(&film.url);
                    let preview = self.previews.get(&ctx, film);
                    if self.list {
                        if list_row(ui, p, film, item_width, preview, saved, progress).clicked() {
                            open_row = Some(index);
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
                            if page == Page::Saved {
                                "Von der Merkliste entfernen"
                            } else {
                                "Aus der Übersicht ausblenden"
                            },
                            force_hover,
                        ) {
                            CardAction::Remove => hide_row = Some(index),
                            CardAction::Play => play_row = Some(index),
                            CardAction::Download => download_film = Some(film.clone()),
                            CardAction::Bookmark => bookmark_film = Some(film.clone()),
                            CardAction::Open => open_row = Some(index),
                            CardAction::None => {}
                        }
                    }
                }
            });
        }
        if self.results.len() > shown {
            ui.add_space(8.);
            if action(
                ui,
                p,
                format!(
                    "Alle {} Sendungen ansehen",
                    group_digits(self.results.len())
                ),
                false,
            )
            .clicked()
            {
                self.go(if page == Page::Discover {
                    Page::Library
                } else {
                    page
                });
            }
        }
        if let Some(film) = bookmark_film {
            self.bookmark(&film);
        }
        if let Some(film) = download_film {
            self.download(&ctx, &film);
        }
        self.apply_row_action(hide_row, play_row, open_row);
    }

    /// Open a programme's details, keeping its place in the current results.
    pub fn show_film(&mut self, film: &Film) {
        self.close_playback();
        self.selected_row = self
            .results
            .iter()
            .position(|&i| self.films[i].url == film.url);
        self.detail_revision = self.next_revision;
        self.selected = Some(film.clone());
    }
}

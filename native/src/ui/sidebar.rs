//! Left navigation sidebar: compact Back/Forward icons, collapsible sections (Mediathek,
//! Internet Archive, Meine Medien, Gespeicherte Suchen), live download indicator, feedback, and settings.

use crate::{
    art,
    downloads::DownloadState,
    ui::{
        icons::{rounded_triangle, Glyph},
        theme::{text, Palette},
        widgets::{nav_row, nav_row_with_badge, nav_section_toggle},
    },
    App, Page,
};
use egui::{Align, Layout, ProgressBar, ScrollArea, Stroke, Ui, Vec2};

impl App {
    /// Section order chosen by the person (drag a section title, or right-click it).
    pub fn nav_order(&self) -> Vec<String> {
        let defaults = [
            "nav_mediathek",
            "nav_youtube",
            "nav_mychannels",
            "nav_archive",
            "nav_media",
            "nav_searches",
        ];
        let mut order: Vec<String> = self
            .profile
            .nav_order
            .iter()
            .filter(|k| defaults.contains(&k.as_str()))
            .cloned()
            .collect();
        for d in defaults {
            if !order.iter().any(|k| k == d) {
                order.push(d.to_owned());
            }
        }
        order
    }

    fn move_nav_section(&mut self, key: &str, to: usize) {
        let mut order = self.nav_order();
        if let Some(from) = order.iter().position(|k| k == key) {
            let item = order.remove(from);
            let to = to.min(order.len());
            order.insert(to, item);
            self.profile.nav_order = order;
            self.save();
        }
    }

    /// Drops a dragged section title where the pointer was released.
    fn finish_nav_drag(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(key) = self.nav_drag.clone() else {
            return;
        };
        let pointer = ui.ctx().pointer_interact_pos();
        let target = pointer.map(|pos| {
            self.nav_header_rects
                .iter()
                .filter(|(k, _)| *k != key)
                .take_while(|(_, r)| r.center().y < pos.y)
                .count()
        });
        if let (Some(pos), Some(idx)) = (pointer, target) {
            // Drop marker
            let y = self
                .nav_header_rects
                .iter()
                .filter(|(k, _)| *k != key)
                .nth(idx)
                .map(|(_, r)| r.top() - 2.)
                .unwrap_or(pos.y);
            let x0 = ui.min_rect().left();
            let x1 = ui.min_rect().right();
            ui.painter().line_segment(
                [egui::pos2(x0, y), egui::pos2(x1, y)],
                Stroke::new(2., p.accent),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if ui.input(|i| i.pointer.any_released()) {
            if let Some(idx) = target {
                self.move_nav_section(&key, idx);
            }
            self.nav_drag = None;
        }
    }

    fn sidebar_section_open(&mut self, ui: &mut Ui, p: &Palette, key: &str, title: &str) -> bool {
        let open = !self.profile.collapsed.contains(key);
        let response = nav_section_toggle(ui, p, title, open);
        self.nav_header_rects.push((key.to_owned(), response.rect));
        if response.drag_started() {
            self.nav_drag = Some(key.to_owned());
        }
        let order = self.nav_order();
        let pos = order.iter().position(|k| k == key).unwrap_or(0);
        let mut move_to = None;
        response.context_menu(|ui| {
            if ui.button("Ganz nach oben").clicked() {
                move_to = Some(0);
                ui.close();
            }
            if pos > 0 && ui.button("Nach oben").clicked() {
                move_to = Some(pos - 1);
                ui.close();
            }
            if pos + 1 < order.len() && ui.button("Nach unten").clicked() {
                move_to = Some(pos + 1);
                ui.close();
            }
            ui.label(text("Tipp: Titel ziehen zum Verschieben", 11., p.muted));
        });
        if let Some(to) = move_to {
            self.move_nav_section(key, to);
        }
        if response.clicked() {
            if open {
                self.profile.collapsed.insert(key.to_owned());
            } else {
                self.profile.collapsed.remove(key);
            }
            self.save();
        }
        !self.profile.collapsed.contains(key)
    }

    pub fn sidebar(&mut self, ui: &mut Ui, p: &Palette) {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.add_space(4.);
        let can_back = self.can_go_back();
        let can_fwd = self.can_go_forward();
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 32.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(2.);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.), egui::Sense::hover());
                let c = rect.center() + Vec2::new(1., 0.);
                rounded_triangle(
                    ui.painter(),
                    [
                        c + Vec2::new(-6., -8.5),
                        c + Vec2::new(8.5, 0.),
                        c + Vec2::new(-6., 8.5),
                    ],
                    2.5,
                    p.accent,
                );
                ui.add_space(1.);
                let size = if ui.available_width() < 140. { 14. } else { 15.5 };
                ui.label(text("MyMediathek", size, p.text).family(art::heading()));

                // Delicate icon-only Back / Forward controls sized to match the section chevrons below.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let small_nav = |ui: &mut Ui, forward: bool, enabled: bool, tip: &str| {
                        let sense = if enabled {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        };
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.), sense);
                        if enabled && resp.hovered() {
                            ui.painter().circle_filled(r.center(), 10., p.surface_hover);
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let fg = if enabled {
                            p.muted
                        } else {
                            p.muted.gamma_multiply(0.32)
                        };
                        let c = r.center();
                        let stroke = Stroke::new(1.4, if enabled && resp.hovered() { p.text } else { fg });
                        if forward {
                            ui.painter().line_segment(
                                [c + Vec2::new(-1.5, -3.5), c + Vec2::new(2., 0.)],
                                stroke,
                            );
                            ui.painter().line_segment(
                                [c + Vec2::new(2., 0.), c + Vec2::new(-1.5, 3.5)],
                                stroke,
                            );
                        } else {
                            ui.painter().line_segment(
                                [c + Vec2::new(1.5, -3.5), c + Vec2::new(-2., 0.)],
                                stroke,
                            );
                            ui.painter().line_segment(
                                [c + Vec2::new(-2., 0.), c + Vec2::new(1.5, 3.5)],
                                stroke,
                            );
                        }
                        resp.on_hover_text(tip)
                    };
                    if small_nav(ui, true, can_fwd, "Vorwärts (⌘])").clicked() {
                        self.nav_forward();
                    }
                    if small_nav(ui, false, can_back, "Zurück (⌘[)").clicked() {
                        self.nav_back();
                    }
                });
            },
        );
        ui.add_space(4.);

        let footer = if self.show_news { 128. } else { 90. };
        let scroll_height = (ui.available_height() - footer).max(0.);
        ScrollArea::vertical()
            .id_salt("sidebar")
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;

                self.nav_header_rects.clear();
                for key in self.nav_order() {
                    match key.as_str() {
                        "nav_mediathek" => {
                        // 1. MEDIATHEK (collapsible, can be switched off in Settings › Quellen)
                        if self.profile.sources.mediathek
                            && self.sidebar_section_open(ui, p, "nav_mediathek", "MEDIATHEK")
                        {
                            for page in [Page::Discover, Page::Library, Page::TvGuide] {
                                self.nav_item(ui, p, page);
                            }
                        }

                        }
                        "nav_youtube" => {
                        // YOUTUBE (curated channels; can be switched off)
                        if self.profile.sources.youtube
                            && self.sidebar_section_open(ui, p, "nav_youtube", "YOUTUBE")
                        {
                            let on_yt = self.page == Page::YouTube && self.selected.is_none();
                            if nav_row(ui, p, Glyph::Home, "Entdecken", on_yt && !self.youtube.manage_open)
                                .clicked()
                            {
                                self.close_playback();
                                self.youtube.manage_open = false;
                                self.go(Page::YouTube);
                            }
                            if nav_row(ui, p, Glyph::Settings, "Kanäle & Regeln", on_yt && self.youtube.manage_open)
                                .clicked()
                            {
                                self.close_playback();
                                self.youtube.manage_open = true;
                                self.go(Page::YouTube);
                            }
                        }

                        }
                        "nav_mychannels" => {
                        // MEINE KANÄLE (topic channels across all sources)
                        if self.sidebar_section_open(ui, p, "nav_mychannels", "MEINE KANÄLE") {
                            let on_guide = self.page == Page::Channels
                                && self.selected.is_none()
                                && !self.mychannels.editor_open;
                            if nav_row(ui, p, Glyph::Tv, "TV-Guide", false).clicked() {
                                self.close_playback();
                                self.mychannels.editor_open = false;
                                let ctx = ui.ctx().clone();
                                self.go(Page::Channels);
                                self.refresh_stale_channels(&ctx);
                            }
                            let mut open = None;
                            for (i, ch) in self.profile.my_channels.iter().enumerate() {
                                let active = on_guide && self.mychannels.current == i;
                                if nav_row(ui, p, Glyph::Play, &ch.name, active).clicked() {
                                    open = Some(i);
                                }
                            }
                            if let Some(i) = open {
                                let ctx = ui.ctx().clone();
                                self.open_channel(&ctx, i);
                            }
                            if nav_row(ui, p, Glyph::Plus, "Kanal erstellen", false).clicked() {
                                self.close_playback();
                                self.mychannels.editor_open = true;
                                self.mychannels.draft = crate::channels::MyChannel::default();
                                self.go(Page::Channels);
                            }
                        }

                        }
                        "nav_archive" => {
                        // 2. INTERNET ARCHIVE (collapsible)
                        if self.profile.sources.archive
                            && self.sidebar_section_open(ui, p, "nav_archive", "INTERNET ARCHIVE")
                        {
                            for (mode, glyph, label) in [
                                (crate::archive::ArchiveMode::Discover, Glyph::Home, "Entdecken"),
                                (crate::archive::ArchiveMode::All, Glyph::Folder, "Ordner & Filme"),
                                (crate::archive::ArchiveMode::TvGuide, Glyph::Tv, "TV-Guide"),
                            ] {
                                let active = self.page == Page::International
                                    && self.selected.is_none()
                                    && self.archive.selected_item.is_none()
                                    && self.archive.mode == mode;
                                if nav_row(ui, p, glyph, label, active).clicked() {
                                    self.close_playback();
                                    self.archive.mode = mode;
                                    self.archive.selected_item = None;
                                    self.go(Page::International);
                                }
                            }
                        }

                        }
                        "nav_media" => {
                        // 3. MEINE MEDIEN (collapsible)
                        if self.sidebar_section_open(ui, p, "nav_media", "MEINE MEDIEN") {
                            for page in [Page::Personal, Page::Saved, Page::History, Page::Follows] {
                                self.nav_item(ui, p, page);
                            }
                            self.nav_downloads_item(ui, p);
                        }

                        }
                        "nav_searches" => {
                        // 4. GESPEICHERTE SUCHEN (collapsible — supports both Mediathek & Internet Archive!)
                        if self.sidebar_section_open(ui, p, "nav_searches", "GESPEICHERTE SUCHEN") {
                            let mut chosen_mt = None;
                            let mut remove_mt = None;
                            for (index, (name, preset)) in self.profile.presets.iter().enumerate() {
                                let active = self.page == Page::Library
                                    && self.selected.is_none()
                                    && self.filter == *preset;
                                let response = nav_row(ui, p, Glyph::Search, name, active);
                                if response.clicked() {
                                    chosen_mt = Some(index);
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Gespeicherte Suche entfernen").clicked() {
                                        remove_mt = Some(index);
                                        ui.close();
                                    }
                                });
                            }
                            if let Some(index) = chosen_mt {
                                self.close_playback();
                                self.filter = self.profile.presets[index].1.clone();
                                self.filter.normalize();
                                self.go(Page::Library);
                                self.modified = true;
                                self.save();
                            }
                            if let Some(index) = remove_mt {
                                self.profile.presets.remove(index);
                                self.save();
                            }

                            let mut chosen_ia = None;
                            let mut remove_ia = None;
                            for (index, preset) in self.profile.archive_presets.iter().enumerate() {
                                let active = self.page == Page::International
                                    && self.selected.is_none()
                                    && self.archive.selected_item.is_none()
                                    && self.archive.mode == crate::archive::ArchiveMode::All
                                    && self.archive.matches_preset(preset);
                                let response = nav_row_with_badge(
                                    ui,
                                    p,
                                    Glyph::Search,
                                    &preset.name,
                                    Some("IA"),
                                    false,
                                    active,
                                );
                                if response.clicked() {
                                    chosen_ia = Some(index);
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Gespeicherte Suche entfernen").clicked() {
                                        remove_ia = Some(index);
                                        ui.close();
                                    }
                                });
                            }
                            if let Some(index) = chosen_ia {
                                let preset = self.profile.archive_presets[index].clone();
                                let ctx = ui.ctx().clone();
                                self.close_playback();
                                self.apply_archive_preset(&ctx, &preset);
                            }
                            if let Some(index) = remove_ia {
                                self.profile.archive_presets.remove(index);
                                self.save();
                            }

                            let on_archive = self.page == Page::International;
                            let save_tip = if on_archive {
                                "Aktuelle Internet-Archive-Suche und Filter unter einem Namen speichern"
                            } else {
                                "Aktuelle Mediathek-Suche und Filter unter einem Namen speichern"
                            };
                            if nav_row(ui, p, Glyph::Plus, "Suche speichern", false)
                                .on_hover_text(save_tip)
                                .clicked()
                            {
                                self.close_playback();
                                self.selected = None;
                                self.archive.selected_item = None;
                                if on_archive {
                                    if self.archive.mode == crate::archive::ArchiveMode::TvGuide {
                                        self.archive.mode = crate::archive::ArchiveMode::All;
                                    }
                                    self.archive.filters_open = true;
                                    ui.ctx().memory_mut(|m| {
                                        m.request_focus(egui::Id::unique("archive_preset_name"))
                                    });
                                } else {
                                    self.go(Page::Library);
                                    self.filters_open = true;
                                    ui.ctx().memory_mut(|m| {
                                        m.request_focus(egui::Id::unique("preset_name"))
                                    });
                                }
                            }
                        }
                        }
                        _ => {}
                    }
                }
                self.finish_nav_drag(ui, p);
            });

        let (line, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.), egui::Sense::hover());
        ui.painter().line_segment(
            [line.left_center(), line.right_center()],
            Stroke::new(1., p.line),
        );
        if self.show_news
            && nav_row(ui, p, Glyph::Info, "Was ist neu?", false)
                .on_hover_text(format!("Änderungen in Version {}", env!("CARGO_PKG_VERSION")))
                .clicked()
        {
            self.close_playback();
            self.go(Page::Settings);
            self.show_news = false;
            self.news_expanded = true;
        }
        if nav_row(ui, p, Glyph::Chat, "Feedback senden", self.report.open)
            .on_hover_text("Fehler melden oder eine Idee vorschlagen")
            .clicked()
        {
            self.close_playback();
            self.report.open = true;
            self.report.message.clear();
        }
        self.nav_item(ui, p, Page::Settings);
    }

    fn nav_downloads_item(&mut self, ui: &mut Ui, p: &Palette) {
        let active_count = self
            .downloads
            .iter()
            .filter(|d| {
                matches!(
                    d.state,
                    DownloadState::Queued | DownloadState::Downloading { .. }
                )
            })
            .count();
        let completed_count = self
            .downloads
            .iter()
            .filter(|d| d.state == DownloadState::Completed)
            .count();
        let (badge_str, badge_accent) = if active_count > 0 {
            (Some(format!("{active_count} ↓")), true)
        } else if completed_count > 0 {
            (Some(completed_count.to_string()), false)
        } else {
            (None, false)
        };
        let active = self.page == Page::Downloads && self.selected.is_none();
        if nav_row_with_badge(
            ui,
            p,
            Glyph::Download,
            Page::Downloads.label(),
            badge_str.as_deref(),
            badge_accent,
            active,
        )
        .clicked()
        {
            self.close_playback();
            self.go(Page::Downloads);
        }
        if active_count > 0 {
            let mut sum = 0.0f32;
            let mut known = 0usize;
            for d in &self.downloads {
                if let Some(frac) = d.state.fraction() {
                    sum += frac;
                    known += 1;
                }
            }
            let frac = if known > 0 { sum / known as f32 } else { 0.15 };
            ui.horizontal(|ui| {
                ui.add_space(12.);
                ui.add(
                    ProgressBar::new(frac)
                        .desired_width((ui.available_width() - 12.).max(40.))
                        .desired_height(3.)
                        .fill(p.accent),
                );
            });
            ui.add_space(2.);
        }
    }

    fn nav_item(&mut self, ui: &mut Ui, p: &Palette, page: Page) {
        let active = self.page == page && self.selected.is_none();
        let glyph = match page {
            Page::Discover => Glyph::Home,
            Page::Library => Glyph::Grid,
            Page::TvGuide => Glyph::Tv,
            Page::Saved => Glyph::Bookmark,
            Page::History => Glyph::Clock,
            Page::Follows => Glyph::Bell,
            Page::Downloads => Glyph::Download,
            Page::Personal => Glyph::Folder,
            Page::International => Glyph::Globe,
            Page::YouTube => Glyph::Play,
            Page::Channels => Glyph::Tv,
            Page::Settings => Glyph::Settings,
        };
        if nav_row(ui, p, glyph, page.label(), active).clicked() {
            self.close_playback();
            self.go(page);
        }
    }
}

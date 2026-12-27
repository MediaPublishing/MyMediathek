//! Downloads management view: live progress, cancellation, retry, search/filter/sort pills,
//! rich offline context metadata, direct local playback, and Reveal in Finder.

use crate::{
    art,
    downloads::{format_bytes, DownloadFilter, DownloadSort, DownloadState},
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{action, chip, collapse_whitespace, focus_ring, icon_action, round_icon},
    },
    App,
};
use egui::{
    Align, Align2, Button, Color32, FontId, Frame, Layout, Margin, ProgressBar, ScrollArea, Sense,
    Stroke, TextEdit, Ui, Vec2,
};
use std::sync::atomic::Ordering;

impl App {
    pub fn downloads_page(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let active_count = self.downloads.iter().filter(|d| d.state.is_active()).count();
        let completed_count = self
            .downloads
            .iter()
            .filter(|d| d.state == DownloadState::Completed)
            .count();
        let total_bytes: u64 = self
            .downloads
            .iter()
            .filter(|d| d.state == DownloadState::Completed)
            .map(|d| d.effective_size())
            .sum();

        // Header with live summary & bulk actions.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(text("Downloads", 24., p.text).family(art::heading()));
                let mut parts = Vec::new();
                if active_count > 0 {
                    parts.push(format!("{active_count} aktiv"));
                }
                if completed_count > 0 {
                    let mut s = format!("{completed_count} gespeichert");
                    if total_bytes > 0 {
                        s.push_str(&format!(" ({})", format_bytes(total_bytes)));
                    }
                    parts.push(s);
                }
                if parts.is_empty() {
                    parts.push("Keine Downloads vorhanden".into());
                }
                ui.label(text(parts.join("  ·  "), 12.5, p.muted));
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let has_finished = self.downloads.iter().any(|d| !d.state.is_active());
                if has_finished && action(ui, p, "Abgeschlossene entfernen", false).clicked() {
                    self.downloads.retain(|d| d.state.is_active());
                    self.sync_downloads_history();
                }
                if active_count > 0 && action(ui, p, "Alle abbrechen", false).clicked() {
                    for d in &mut self.downloads {
                        if d.state.is_active() {
                            d.cancel.store(true, Ordering::Relaxed);
                            if d.state == DownloadState::Queued {
                                d.state = DownloadState::Cancelled;
                            }
                        }
                    }
                }
            });
        });

        ui.add_space(10.);

        if self.downloads.is_empty() {
            p.panel_frame(14).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(text("Noch keine Downloads", 16., p.text).strong());
                ui.add_space(4.);
                ui.label(text(
                    "Klicke bei einer Sendung oder einem Film auf das Download-Symbol — laufende Downloads erscheinen sofort hier und bleiben nach dem Speichern direkt offline abspielbar.",
                    13.5,
                    p.muted,
                ));
            });
            return;
        }

        // Unified search bar + pill filter/sort bar (matches Mediathek & Internet Archive!).
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8., 8.);
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1., p.line))
                .corner_radius(17)
                .inner_margin(Margin::symmetric(12, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        let (icon, _) = ui.allocate_exact_size(Vec2::splat(20.), Sense::hover());
                        Glyph::Search.paint(ui.painter(), icon.center(), p.muted);
                        ui.add(
                            TextEdit::singleline(&mut self.downloads_ui.query)
                                .frame(Frame::NONE)
                                .font(FontId::proportional(13.5))
                                .align(Align2::LEFT_CENTER)
                                .desired_width(190.)
                                .hint_text(text("Downloads durchsuchen …", 13.5, p.muted)),
                        );
                        if !self.downloads_ui.query.is_empty() {
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::splat(22.), Sense::click());
                            if resp.hovered() {
                                ui.painter().circle_filled(r.center(), 10., p.surface_hover);
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            Glyph::Close.paint(ui.painter(), r.center(), p.muted);
                            if resp.on_hover_text("Suche leeren").clicked() {
                                self.downloads_ui.query.clear();
                            }
                        }
                    });
                });

            // Sort pill capsule.
            Frame::new()
                .fill(p.input_well)
                .stroke(Stroke::new(1., p.line))
                .corner_radius(19)
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    for (sort, label) in [
                        (DownloadSort::Newest, "Neueste"),
                        (DownloadSort::Title, "Titel A–Z"),
                        (DownloadSort::Size, "Größe"),
                        (DownloadSort::Status, "Status"),
                    ] {
                        let active = self.downloads_ui.sort == sort;
                        let resp = ui.add(
                            Button::new(
                                text(label, 13., if active { p.on_accent } else { p.muted })
                                    .strong(),
                            )
                            .fill(if active { p.text } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(16)
                            .min_size(Vec2::new(0., 30.)),
                        );
                        if resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        focus_ring(ui, p, &resp, 18);
                        if resp.clicked() {
                            self.downloads_ui.sort = sort;
                        }
                    }
                });

            // Status filter pills.
            for (flt, label) in [
                (DownloadFilter::All, "Alle"),
                (DownloadFilter::Active, "Aktiv"),
                (DownloadFilter::Completed, "Gespeichert"),
                (DownloadFilter::Stopped, "Abgebrochen"),
            ] {
                let active = self.downloads_ui.filter == flt;
                if chip(ui, p, label, active).clicked() {
                    self.downloads_ui.filter = flt;
                }
            }
        });

        ui.add_space(10.);

        // Filter and sort visible download indices.
        let q = self.downloads_ui.query.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .downloads
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                let status_ok = match self.downloads_ui.filter {
                    DownloadFilter::All => true,
                    DownloadFilter::Active => d.state.is_active(),
                    DownloadFilter::Completed => d.state == DownloadState::Completed,
                    DownloadFilter::Stopped => {
                        matches!(d.state, DownloadState::Cancelled | DownloadState::Failed(_))
                    }
                };
                if !status_ok {
                    return false;
                }
                if !q.is_empty() {
                    let hay = format!(
                        "{} {} {} {}",
                        d.title.to_lowercase(),
                        d.channel.to_lowercase(),
                        d.topic.to_lowercase(),
                        d.description.to_lowercase()
                    );
                    if !q.split_whitespace().all(|t| hay.contains(t)) {
                        return false;
                    }
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        match self.downloads_ui.sort {
            DownloadSort::Newest => indices.sort_by(|&a, &b| {
                self.downloads[b]
                    .added_unix
                    .cmp(&self.downloads[a].added_unix)
                    .then_with(|| self.downloads[b].id.cmp(&self.downloads[a].id))
            }),
            DownloadSort::Title => indices.sort_by(|&a, &b| {
                self.downloads[a]
                    .title
                    .to_lowercase()
                    .cmp(&self.downloads[b].title.to_lowercase())
            }),
            DownloadSort::Size => indices.sort_by(|&a, &b| {
                self.downloads[b]
                    .effective_size()
                    .cmp(&self.downloads[a].effective_size())
            }),
            DownloadSort::Status => indices.sort_by(|&a, &b| {
                self.downloads[a]
                    .state
                    .sort_rank()
                    .cmp(&self.downloads[b].state.sort_rank())
                    .then_with(|| self.downloads[b].id.cmp(&self.downloads[a].id))
            }),
        }

        if indices.is_empty() {
            ui.label(text(
                "Keine Downloads für diese Filterauswahl.",
                14.,
                p.muted,
            ));
            return;
        }

        let mut cancel_id = None;
        let mut retry_id = None;
        let mut remove_id = None;
        let mut play_idx = None;
        let mut toggle_expand = None;

        ScrollArea::vertical()
            .id_salt("downloads_list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for &idx in &indices {
                    let item = &self.downloads[idx];
                    let expanded = self.downloads_ui.expanded_id == Some(item.id);
                    let file_exists = item.state == DownloadState::Completed && item.file_exists;

                    p.panel_frame(14).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.;
                                // Title + channel/status pills row.
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(8., 4.);
                                    if !item.channel.is_empty() {
                                        Frame::new()
                                            .fill(p.surface_hover)
                                            .corner_radius(6)
                                            .inner_margin(Margin::symmetric(7, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    text(&item.channel, 11., p.text).strong(),
                                                );
                                            });
                                    }
                                    ui.label(text(&item.title, 16.5, p.text).family(art::heading()));
                                });

                                // Context metadata line: topic · date · duration · size · status.
                                let mut meta = Vec::new();
                                if !item.topic.is_empty() {
                                    meta.push(item.topic.clone());
                                }
                                if !item.date.is_empty() {
                                    meta.push(item.date.clone());
                                }
                                if item.seconds >= 60 {
                                    meta.push(format!("{} Min.", item.seconds / 60));
                                }
                                let sz = item.effective_size();
                                if sz > 0 && item.state == DownloadState::Completed {
                                    meta.push(format_bytes(sz));
                                }
                                if !meta.is_empty() {
                                    ui.label(text(meta.join("  ·  "), 12.5, p.muted));
                                }

                                // Status line + live progress bar when active.
                                let (status_text, state_color) = match &item.state {
                                    DownloadState::Failed(_) => (item.state.label(), p.warning),
                                    DownloadState::Cancelled => (item.state.label(), p.muted),
                                    DownloadState::Completed if !file_exists => (
                                        "Datei nicht mehr am Speicherort gefunden".into(),
                                        p.warning,
                                    ),
                                    DownloadState::Completed => {
                                        ("Offline verfügbar · Gespeichert".into(), p.accent)
                                    }
                                    _ => (item.state.label(), p.accent),
                                };
                                ui.label(text(status_text, 12.5, state_color).strong());

                                if item.state.is_active() {
                                    let frac = item.state.fraction().unwrap_or(0.08);
                                    ui.add(
                                        ProgressBar::new(frac)
                                            .desired_height(6.)
                                            .fill(p.accent),
                                    );
                                }

                                // Brief context description (2 lines collapsed, full + path when expanded).
                                if !item.description.is_empty() {
                                    let plain = collapse_whitespace(&item.description);
                                    let display = if expanded {
                                        plain
                                    } else {
                                        let mut s: String = plain.chars().take(190).collect();
                                        if plain.chars().count() > 190 {
                                            s.push_str(" …");
                                        }
                                        s
                                    };
                                    ui.label(text(display, 13., p.text.gamma_multiply(0.88)));
                                }

                                if expanded {
                                    ui.add_space(2.);
                                    ui.label(text(
                                        format!("Speicherort: {}", item.file.display()),
                                        11.5,
                                        p.muted,
                                    ));
                                }
                            });
                        });

                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8., 6.);
                            match &item.state {
                                DownloadState::Queued | DownloadState::Downloading { .. } => {
                                    if icon_action(ui, p, Glyph::Close, "Abbrechen", false, false)
                                        .clicked()
                                    {
                                        cancel_id = Some(item.id);
                                    }
                                }
                                DownloadState::Failed(_) | DownloadState::Cancelled => {
                                    if icon_action(
                                        ui,
                                        p,
                                        Glyph::Refresh,
                                        "Erneut versuchen",
                                        true,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        retry_id = Some(item.id);
                                    }
                                    if round_icon(
                                        ui,
                                        p,
                                        Glyph::Close,
                                        "Aus Liste entfernen",
                                        false,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        remove_id = Some(item.id);
                                    }
                                }
                                DownloadState::Completed => {
                                    if file_exists
                                        && icon_action(
                                            ui,
                                            p,
                                            Glyph::Play,
                                            "Offline abspielen",
                                            true,
                                            false,
                                        )
                                        .clicked()
                                    {
                                        play_idx = Some(idx);
                                    } else if !file_exists
                                        && !item.url.is_empty()
                                        && icon_action(
                                            ui,
                                            p,
                                            Glyph::Refresh,
                                            "Erneut laden",
                                            true,
                                            false,
                                        )
                                        .clicked()
                                    {
                                        retry_id = Some(item.id);
                                    }
                                    if icon_action(
                                        ui,
                                        p,
                                        Glyph::Info,
                                        if expanded { "Weniger" } else { "Infos" },
                                        false,
                                        expanded,
                                    )
                                    .clicked()
                                    {
                                        toggle_expand = Some(item.id);
                                    }
                                    #[cfg(target_os = "macos")]
                                    if file_exists
                                        && action(ui, p, "Im Finder zeigen", false).clicked()
                                    {
                                        let _ = std::process::Command::new("open")
                                            .arg("-R")
                                            .arg(&item.file)
                                            .spawn();
                                    }
                                    if !item.website.is_empty()
                                        && round_icon(
                                            ui,
                                            p,
                                            Glyph::External,
                                            "Originalseite im Browser öffnen",
                                            false,
                                            true,
                                        )
                                        .clicked()
                                    {
                                        ctx.open_url(egui::OpenUrl::new_tab(item.website.clone()));
                                    }
                                    if round_icon(
                                        ui,
                                        p,
                                        Glyph::Close,
                                        "Aus Download-Liste entfernen (Datei bleibt erhalten)",
                                        false,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        remove_id = Some(item.id);
                                    }
                                }
                            }
                        });
                    });
                    ui.add_space(8.);
                }
            });

        if let Some(id) = toggle_expand {
            self.downloads_ui.expanded_id = if self.downloads_ui.expanded_id == Some(id) {
                None
            } else {
                Some(id)
            };
        }
        if let Some(idx) = play_idx {
            if let Some(item) = self.downloads.get(idx) {
                let film = self.film_from_download(item);
                self.play_at(&film, Some(0.), None);
            }
        }
        if let Some(id) = cancel_id {
            if let Some(item) = self.downloads.iter_mut().find(|d| d.id == id) {
                item.cancel.store(true, Ordering::Relaxed);
                if item.state == DownloadState::Queued {
                    item.state = DownloadState::Cancelled;
                }
            }
            self.start_downloads(&ctx);
        }
        if let Some(id) = retry_id {
            if let Some(item) = self.downloads.iter_mut().find(|d| d.id == id) {
                item.cancel.store(false, Ordering::Relaxed);
                item.state = DownloadState::Queued;
            }
            self.start_downloads(&ctx);
        }
        if let Some(id) = remove_id {
            self.downloads.retain(|d| d.id != id);
            self.sync_downloads_history();
        }
    }
}

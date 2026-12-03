//! Downloads page with live progress bars, cancel, retry, clear completed, and Reveal in Finder.

use crate::{
    art,
    downloads::DownloadState,
    ui::{
        theme::{text, Palette},
        widgets::action,
    },
    App,
};
use egui::{Align, Layout, ProgressBar, ScrollArea, Ui};
use std::sync::atomic::Ordering;

impl App {
    pub fn downloads_page(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.label(text("Downloads", 29., p.text).family(art::heading()));
            let has_finished = self.downloads.iter().any(|d| {
                matches!(
                    d.state,
                    DownloadState::Completed | DownloadState::Cancelled | DownloadState::Failed(_)
                )
            });
            if has_finished {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action(ui, p, "Abgeschlossene entfernen", false).clicked() {
                        self.downloads.retain(|d| {
                            matches!(
                                d.state,
                                DownloadState::Queued | DownloadState::Downloading { .. }
                            )
                        });
                    }
                });
            }
        });
        ui.add_space(6.);
        if self.downloads.is_empty() {
            ui.label(text(
                "Hier findest du deine gespeicherten Sendungen und laufenden Downloads.",
                14.,
                p.muted,
            ));
            return;
        }
        let mut cancel_id = None;
        let mut retry_id = None;
        ScrollArea::vertical()
            .id_salt("downloads_list")
            .show(ui, |ui| {
                for item in &self.downloads {
                    p.panel_frame(14).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(text(&item.title, 17., p.text).strong());
                        let state_color = match item.state {
                            DownloadState::Failed(_) => p.warning,
                            DownloadState::Cancelled => p.muted,
                            _ => p.accent,
                        };
                        ui.label(text(item.state.label(), 13., state_color));
                        if let Some(fraction) = item.state.fraction() {
                            ui.add(ProgressBar::new(fraction).desired_height(6.).fill(p.accent));
                        }
                        ui.label(text(item.file.display().to_string(), 12., p.muted));
                        ui.add_space(4.);
                        ui.horizontal(|ui| match item.state {
                            DownloadState::Queued | DownloadState::Downloading { .. } => {
                                if action(ui, p, "Abbrechen", false).clicked() {
                                    cancel_id = Some(item.id);
                                }
                            }
                            DownloadState::Failed(_) | DownloadState::Cancelled => {
                                if action(ui, p, "Erneut versuchen", true).clicked() {
                                    retry_id = Some(item.id);
                                }
                            }
                            DownloadState::Completed => {
                                #[cfg(target_os = "macos")]
                                if action(ui, p, "Im Finder zeigen", false).clicked() {
                                    let _ = std::process::Command::new("open")
                                        .arg("-R")
                                        .arg(&item.file)
                                        .spawn();
                                }
                            }
                        });
                    });
                    ui.add_space(6.);
                }
            });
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
    }
}

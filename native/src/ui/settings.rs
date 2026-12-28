//! Settings view with cached MCP assistant states (zero per-frame disk I/O) and injection-safe OS file picker.

use crate::{
    geo,
    art,
    catalog::{Accent, Appearance},
    integrations,
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{action, chip, focus_ring, icon_action, round_icon},
    },
    App, Event, PickTarget,
};
use egui::{Align, Frame, Layout, Margin, Stroke, Ui, Vec2};
use std::{path::PathBuf, process::Command, thread};

/// Injection-safe OS file/folder picker using `osascript`'s `on run argv` on macOS.
pub fn native_pick(target: PickTarget, start: &str) -> Option<String> {
    pick_with_prompt(target, start, "Downloadordner auswählen")
}

pub fn pick_movie_folder() -> Option<String> {
    pick_with_prompt(PickTarget::Folder, "", "Filmordner auswählen")
}

fn pick_with_prompt(target: PickTarget, start: &str, folder_prompt: &str) -> Option<String> {
    let folder = target != PickTarget::Catalog;
    let start = PathBuf::from(start.trim());
    let start_dir = if start.is_dir() {
        Some(start)
    } else {
        start.parent().filter(|p| p.is_dir()).map(PathBuf::from)
    };
    let output = if cfg!(target_os = "macos") {
        let prompt = match target {
            PickTarget::Catalog => "Filmliste auswählen (.json oder .xz)",
            PickTarget::Folder => folder_prompt,
            PickTarget::Import => "Ordner mit den MediathekView-Einstellungen auswählen",
        };
        let invisibles = if target == PickTarget::Import {
            " with invisibles"
        } else {
            ""
        };
        let kind = if folder { "folder" } else { "file" };
        let script = if start_dir.is_some() {
            format!(
                "on run argv\n\
                 set p to item 1 of argv\n\
                 set d to POSIX file (item 2 of argv)\n\
                 return POSIX path of (choose {kind} with prompt p default location d{invisibles})\n\
                 end run"
            )
        } else {
            format!(
                "on run argv\n\
                 set p to item 1 of argv\n\
                 return POSIX path of (choose {kind} with prompt p{invisibles})\n\
                 end run"
            )
        };
        let mut cmd = Command::new("osascript");
        cmd.arg("-e").arg(script).arg("--").arg(prompt);
        if let Some(dir) = start_dir {
            cmd.arg(dir);
        }
        cmd.output()
    } else if cfg!(target_os = "windows") {
        let script = if folder {
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }"
        } else {
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Filter = 'Filmliste|*.json;*.xz|Alle Dateien|*.*'; if ($d.ShowDialog() -eq 'OK') { $d.FileName }"
        };
        Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .output()
    } else {
        let mut command = Command::new("zenity");
        command.arg("--file-selection");
        if folder {
            command.arg("--directory");
        }
        command.output()
    };
    let output = output.ok()?;
    let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !path.is_empty()).then_some(path)
}

impl App {
    pub fn pick_path(&mut self, ctx: &egui::Context, target: PickTarget) {
        self.picking = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let start = match target {
            PickTarget::Catalog => self.catalog_path.clone(),
            PickTarget::Folder => self.profile.folder.clone(),
            PickTarget::Import => self.import_dir.clone(),
        };
        thread::spawn(move || {
            let path = native_pick(target, &start);
            let _ = tx.send(Event::Picked(target, path));
            ctx.request_repaint();
        });
    }

    fn path_row(&mut self, ui: &mut Ui, p: &Palette, target: PickTarget, hint: &str) -> bool {
        let ctx = ui.ctx().clone();
        let mut confirmed = false;
        ui.horizontal(|ui| {
            let value = match target {
                PickTarget::Catalog => &mut self.catalog_path,
                PickTarget::Folder => &mut self.profile.folder,
                PickTarget::Import => &mut self.import_dir,
            };
            let edit = ui.add(
                egui::TextEdit::singleline(value)
                    .desired_width((ui.available_width() - 180.).max(120.))
                    .min_size(Vec2::new(0., 34.))
                    .align(egui::Align2::LEFT_CENTER)
                    .hint_text(hint),
            );
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                confirmed = true;
            }
            if target == PickTarget::Folder && edit.lost_focus() {
                confirmed = true;
            }
            let title = match target {
                PickTarget::Catalog => "Datei wählen …",
                _ => "Ordner wählen …",
            };
            if ui
                .add_enabled_ui(!self.picking, |ui| {
                    icon_action(ui, p, Glyph::Folder, title, false, false)
                })
                .inner
                .clicked()
            {
                self.pick_path(&ctx, target);
            }
        });
        confirmed
    }

    fn assistant_row(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        assistant: integrations::Assistant,
        state: integrations::DesktopState,
    ) {
        use integrations::DesktopState::*;
        let ctx = ui.ctx().clone();
        Frame::new()
            .fill(p.surface)
            .corner_radius(12)
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        ui.horizontal(|ui| {
                            ui.label(text(assistant.name(), 15., p.text).strong());
                            let (label_str, color) = match state {
                                Ready => ("Verbunden", p.accent),
                                Outdated => ("Neu verbinden nötig", p.warning),
                                NotSet => ("Nicht verbunden", p.muted),
                                Missing => ("Nicht installiert", p.muted),
                            };
                            ui.label(text(label_str, 12., color));
                        });
                        ui.label(text(assistant.hint(), 12., p.muted));
                        if let Some((who, note)) = &self.mcp_note {
                            if *who == assistant {
                                ui.label(text(note, 12., p.accent));
                            }
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if round_icon(
                            ui,
                            p,
                            Glyph::Copy,
                            &format!("Befehl für das Terminal kopieren:\n{}", assistant.command()),
                            false,
                            false,
                        )
                        .clicked()
                        {
                            ctx.copy_text(assistant.command());
                            self.mcp_note = Some((
                                assistant,
                                "Befehl kopiert. Im Terminal einfügen und Enter drücken.".into(),
                            ));
                        }
                        let result = match state {
                            Ready => {
                                let resp = ui
                                    .add(
                                        egui::Button::new(text("Trennen", 13., p.muted))
                                            .frame(false),
                                    )
                                    .on_hover_text(
                                        "MyMediathek wieder aus diesem Assistenten entfernen",
                                    );
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                resp.clicked().then(|| (assistant.set(false), "Getrennt."))
                            }
                            Missing => {
                                ui.add_enabled_ui(false, |ui| {
                                    icon_action(ui, p, Glyph::Plus, "Verbinden", true, false)
                                })
                                .response
                                .on_disabled_hover_text(
                                    "Auf diesem Computer nicht gefunden. Mit dem Befehl lässt es sich nach der Installation einrichten.",
                                );
                                None
                            }
                            NotSet | Outdated => icon_action(
                                ui,
                                p,
                                Glyph::Plus,
                                "Verbinden",
                                true,
                                false,
                            )
                            .on_hover_text(
                                "Trägt MyMediathek in die Einstellungen ein; die alte Datei bleibt als Sicherung daneben.",
                            )
                            .clicked()
                            .then(|| {
                                (
                                    assistant.set(true),
                                    "Verbunden. Den Assistenten einmal neu starten.",
                                )
                            }),
                        };
                        if let Some((result, done)) = result {
                            self.mcp_note = Some((
                                assistant,
                                match result {
                                    Ok(()) => done.to_owned(),
                                    Err(e) => format!("Hat nicht geklappt: {e}"),
                                },
                            ));
                            self.assistant_states = Some(integrations::AssistantStates::refresh());
                        }
                    });
                });
            });
        ui.add_space(6.);
    }

    pub fn settings(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        ui.set_max_width(ui.available_width().min(980.));
        ui.horizontal_wrapped(|ui| {
            ui.label(text("Einstellungen", 29., p.text).family(art::heading()));
            if ui.add(egui::Button::new(text(
                if self.news_expanded { "Versionsverlauf ausblenden" } else { "Versionsverlauf anzeigen" },
                13., p.muted,
            )).frame(false)).clicked() {
                self.news_expanded = !self.news_expanded;
            }
        });
        if self.news_expanded {
            self.news_history(ui, p);
        }
        ui.add_space(6.);

        if let Some(warning) = self.profile_warning.clone() {
            Frame::new()
                .fill(p.accent_tint)
                .stroke(Stroke::new(1., p.warning))
                .corner_radius(10)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(text("Hinweis zum gespeicherten Profil", 15., p.text).strong());
                    ui.label(text(&warning, 13., p.muted));
                    if self.profile_write_locked {
                        ui.add_space(6.);
                        if action(
                            ui,
                            p,
                            "Mit neuem Profil fortfahren (Speichern wieder aktivieren)",
                            true,
                        )
                        .clicked()
                        {
                            self.profile_write_locked = false;
                            self.profile_warning = None;
                            self.save();
                        }
                    }
                });
            ui.add_space(8.);
        }

        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Quellen", 17., p.text).strong());
            ui.label(text(
                "Ausgeschaltete Quellen verschwinden aus Navigation, Suche, Listen und eigenen Kanälen.",
                12.,
                p.muted,
            ));
            ui.add_space(4.);
            let before = self.profile.sources.clone();
            ui.horizontal_wrapped(|ui| {
                if chip(ui, p, "Mediathek (ARD, ZDF, ARTE …)", self.profile.sources.mediathek).clicked() {
                    self.profile.sources.mediathek = !self.profile.sources.mediathek;
                }
                if chip(ui, p, "Internet Archive", self.profile.sources.archive).clicked() {
                    self.profile.sources.archive = !self.profile.sources.archive;
                }
                if chip(ui, p, "YouTube (ausgewählte Kanäle)", self.profile.sources.youtube).clicked() {
                    self.profile.sources.youtube = !self.profile.sources.youtube;
                }
            });
            if before != self.profile.sources {
                self.save();
                if before.youtube != self.profile.sources.youtube {
                    if self.profile.sources.youtube && self.youtube.items.is_empty() {
                        self.youtube_refresh(&ctx);
                    } else {
                        self.youtube_sync_catalog(&ctx);
                    }
                }
                if self.profile.sources.archive && !before.archive {
                    self.ensure_archive_channel_loaded(&ctx, 0);
                }
            }
            if self.profile.sources.youtube {
                ui.add_space(8.);
                ui.label(text("Eigenes YouTube-Profil für „Meine Kanäle“", 13., p.text).strong());
                ui.label(text(
                    "Optional: yt-dlp liest beim Zusammenstellen die Anmeldung aus diesem Browser, um neue Videos deiner Abos zu finden. Die App speichert keine Zugangsdaten. macOS fragt beim ersten Mal nach der Schlüsselbund-Freigabe.",
                    12.,
                    p.muted,
                ));
                ui.horizontal_wrapped(|ui| {
                    for (code, label) in [
                        ("", "Nicht verwenden"),
                        ("safari", "Safari"),
                        ("chrome", "Chrome"),
                        ("firefox", "Firefox"),
                        ("brave", "Brave"),
                        ("edge", "Edge"),
                    ] {
                        if chip(ui, p, label, self.profile.youtube_browser == code).clicked() {
                            self.profile.youtube_browser = code.into();
                            self.save();
                        }
                    }
                });
                if self.youtube.tool.is_none() {
                    ui.label(text("yt-dlp fehlt. Im Terminal installieren: brew install yt-dlp", 12., p.warning));
                }
            }

            ui.add_space(10.);
            ui.label(text("Deutschland-Zugang (nur für diese App)", 13., p.text).strong());
            ui.label(text(
                "Für Sendungen und Videos, die an deinem Standort gesperrt sind. Trage den SOCKS5- oder HTTP-Zugang eines Servers in Deutschland ein, etwa von deinem VPN-Anbieter. Der Rest des Computers bleibt unverändert. Die Adresse wird im Profil dieser App gespeichert.",
                12.,
                p.muted,
            ));
            ui.horizontal_wrapped(|ui| {
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.profile.proxy_url)
                        .hint_text("socks5://benutzer:passwort@de.server.example:1080")
                        .password(!self.proxy_show)
                        .desired_width(330.),
                );
                if ui.small_button(if self.proxy_show { "Verbergen" } else { "Zeigen" }).clicked() {
                    self.proxy_show = !self.proxy_show;
                }
                let label = if self.proxy_testing { "Prüft …" } else { "Verbindung testen" };
                if action(ui, p, label, false).clicked() {
                    geo::configure(&self.profile.proxy_url, &self.profile.proxy_mode);
                    self.save();
                    self.test_proxy(&ctx);
                }
                if field.lost_focus() {
                    geo::configure(&self.profile.proxy_url, &self.profile.proxy_mode);
                    self.refresh_geo_filter();
                    self.save();
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (code, label) in [
                    ("off", "Aus"),
                    ("auto", "Automatisch (nur gesperrte Inhalte)"),
                    ("always", "Immer"),
                ] {
                    let current = if self.profile.proxy_mode.is_empty() { "auto" } else { self.profile.proxy_mode.as_str() };
                    if chip(ui, p, label, current == code).clicked() {
                        self.profile.proxy_mode = code.into();
                        geo::configure(&self.profile.proxy_url, &self.profile.proxy_mode);
                        self.refresh_geo_filter();
                        self.save();
                    }
                }
            });
            if let Some(note) = &self.proxy_note {
                ui.label(text(note, 12., p.muted));
            }
        });
        ui.add_space(8.);

        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Erscheinungsbild", 17., p.text).strong());
            ui.add_space(4.);
            let previous = (self.profile.appearance, self.profile.accent);
            ui.horizontal_wrapped(|ui| {
                for (mode, name) in [
                    (Appearance::System, "System"),
                    (Appearance::Light, "Hell"),
                    (Appearance::Dark, "Dunkel"),
                ] {
                    if chip(ui, p, name, self.profile.appearance == mode).clicked() {
                        self.profile.appearance = mode;
                    }
                }
            });
            ui.add_space(10.);
            ui.label(text("Akzentfarbe", 13., p.muted));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.;
                for (accent, name) in [
                    (Accent::Coral, "Koralle"),
                    (Accent::Turquoise, "Türkis"),
                    (Accent::Violet, "Violett"),
                    (Accent::Blue, "Blau"),
                    (Accent::Graphite, "Grau"),
                ] {
                    let selected = self.profile.accent == accent;
                    let (color, _) = accent.colors(p.is_light);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(64., 58.), egui::Sense::click());
                    let center = egui::pos2(rect.center().x, rect.top() + 18.);
                    if selected {
                        ui.painter()
                            .circle_stroke(center, 17., Stroke::new(2., p.text));
                    } else if response.hovered() {
                        ui.painter()
                            .circle_stroke(center, 17., Stroke::new(1., p.line));
                    }
                    ui.painter().circle_filled(center, 13., art::rgb(color));
                    if selected {
                        Glyph::Check.paint(
                            ui.painter(),
                            center,
                            if matches!(accent, Accent::Graphite) && !p.is_light {
                                egui::Color32::BLACK
                            } else {
                                egui::Color32::WHITE
                            },
                        );
                    }
                    ui.painter().text(
                        egui::pos2(rect.center().x, rect.bottom() - 8.),
                        egui::Align2::CENTER_CENTER,
                        name,
                        egui::FontId::proportional(12.),
                        if selected { p.text } else { p.muted },
                    );
                    if response.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    focus_ring(ui, p, &response, 10);
                    if response.clicked() {
                        self.profile.accent = accent;
                    }
                }
            });
            if previous != (self.profile.appearance, self.profile.accent) {
                Palette::apply(&ctx, self.profile.appearance, self.profile.accent);
                self.save();
            }
        });
        ui.add_space(4.);
        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Von MediathekView übernehmen", 17., p.text).strong());
            ui.label(text(
                "Übernimmt Filterprofile, Merkliste, Verlauf und den Downloadordner aus einer vorhandenen Installation.",
                13.,
                p.muted,
            ));
            ui.add_space(4.);
            if self.path_row(ui, p, PickTarget::Import, "Ordner mit den Einstellungen") {
                self.import(&ctx);
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(!self.importing, |ui| {
                        action(
                            ui,
                            p,
                            if self.importing {
                                "Import läuft …"
                            } else {
                                "Importieren"
                            },
                            true,
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.import(&ctx);
                }
                if ui
                    .add_enabled_ui(!self.importing, |ui| {
                        action(ui, p, "Nur Merkliste aktualisieren", false)
                    })
                    .inner
                    .clicked()
                {
                    self.import_bookmarks(&ctx);
                }
            });
        });
        ui.add_space(4.);
        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Filmliste und Wiedergabe", 17., p.text).strong());
            ui.add_space(4.);
            ui.label(text("Filmliste", 13., p.muted));
            if self.path_row(
                ui,
                p,
                PickTarget::Catalog,
                "Pfad zu einer Filmliste (.json oder .xz)",
            ) {
                self.profile.catalog_path = self.catalog_path.clone();
                self.save();
                self.load_catalog(&ctx, Some(PathBuf::from(self.catalog_path.trim())));
            }
            ui.add_space(8.);
            ui.label(text(
                "Qualität beim Abspielen und Herunterladen",
                13.,
                p.muted,
            ));
            ui.horizontal_wrapped(|ui| {
                for (i, name) in ["Standard", "HD", "Klein"].iter().enumerate() {
                    if chip(ui, p, name, self.profile.quality == i).clicked() {
                        self.profile.quality = i;
                        self.save();
                    }
                }
            });
            ui.add_space(8.);
            ui.label(text("Downloadordner", 13., p.muted));
            if self.path_row(ui, p, PickTarget::Folder, "Standard: Downloads") {
                self.save();
            }
            ui.add_space(8.);
            ui.label(text(
                "Standort & Länderfreigabe (Geoblocking)",
                13.,
                p.muted,
            ));
            ui.horizontal_wrapped(|ui| {
                if chip(
                    ui,
                    p,
                    "In meinem Land nicht abspielbare Sendungen ausblenden",
                    self.profile.hide_unplayable_geo,
                )
                .clicked()
                {
                    self.profile.hide_unplayable_geo = !self.profile.hide_unplayable_geo;
                    self.refresh_geo_filter();
                    self.save();
                }
            });
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                let detected_label = match &self.detected_country {
                    Some(code) => format!("Automatisch ({code})"),
                    None => "Automatisch".to_owned(),
                };
                for (code, name) in [
                    ("", detected_label.as_str()),
                    ("DE", "Deutschland (DE)"),
                    ("AT", "Österreich (AT)"),
                    ("CH", "Schweiz (CH)"),
                    ("ALL", "Alle Länder zeigen"),
                ] {
                    if chip(ui, p, name, self.profile.region_override == code).clicked() {
                        self.profile.region_override = code.to_owned();
                        self.refresh_geo_filter();
                        self.save();
                    }
                }
                if action(ui, p, "Standort neu erkennen", false)
                    .on_hover_text("Nach einem VPN-Wechsel den aktuellen Standort neu ermitteln")
                    .clicked()
                {
                    self.detect_country(&ctx);
                }
            });
            ui.add_space(8.);
            if chip(
                ui,
                p,
                "Autoplay (nächste Folge oder ähnliche Sendung automatisch starten)",
                self.profile.autoplay,
            )
            .clicked()
            {
                self.profile.autoplay = !self.profile.autoplay;
                self.save();
            }
            ui.add_space(8.);
            if chip(
                ui,
                p,
                "Importierte Sperrliste anwenden",
                self.profile.use_blacklist,
            )
            .clicked()
            {
                self.profile.use_blacklist = !self.profile.use_blacklist;
                self.modified = true;
                self.save();
            }
            ui.add_space(8.);
            ui.horizontal(|ui| {
                let count = self.profile.hidden.len();
                ui.label(text(
                    match count {
                        0 => "Keine Sendungen ausgeblendet.".to_owned(),
                        1 => "1 Sendung aus den Übersichten ausgeblendet.".to_owned(),
                        n => format!("{n} Sendungen aus den Übersichten ausgeblendet."),
                    },
                    13.,
                    p.muted,
                ));
                if count > 0 && action(ui, p, "Alle wieder einblenden", false).clicked() {
                    self.profile.hidden.clear();
                    self.modified = true;
                    self.save();
                }
            });
        });
        ui.add_space(4.);
        p.panel_frame(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Bevorzugte Sender", 17., p.text).strong());
            ui.label(text(
                "Deine bevorzugten Sender werden direkt als Standard-Filter für „Entdecken“, „Alle Sendungen“, „Im Fokus“ und den TV-Guide übernommen (im Filter jederzeit über „Alle Sender“ aufhebbar).",
                13.,
                p.muted,
            ));
            ui.horizontal(|ui| {
                let all = self
                    .channels
                    .iter()
                    .all(|c| self.profile.favorites.contains(c));
                if ui
                    .add_enabled_ui(!all, |ui| action(ui, p, "Alle auswählen", false))
                    .inner
                    .clicked()
                {
                    self.profile.favorites.extend(self.channels.iter().cloned());
                    self.sync_favorites_to_filter();
                }
                if ui
                    .add_enabled_ui(!self.profile.favorites.is_empty(), |ui| {
                        action(ui, p, "Keine", false)
                    })
                    .inner
                    .clicked()
                {
                    self.profile.favorites.clear();
                    self.sync_favorites_to_filter();
                }
                ui.label(text(
                    format!(
                        "{} von {} ausgewählt",
                        self.channels
                            .iter()
                            .filter(|c| self.profile.favorites.contains(*c))
                            .count(),
                        self.channels.len()
                    ),
                    12.,
                    p.muted,
                ));
            });
            ui.add_space(4.);
            let mut toggle_channel = None;
            ui.horizontal_wrapped(|ui| {
                for channel in &self.channels {
                    let favorite = self.profile.favorites.contains(channel);
                    if chip(ui, p, channel, favorite).clicked() {
                        toggle_channel = Some((channel.clone(), favorite));
                    }
                }
            });
            if let Some((channel, was_favorite)) = toggle_channel {
                if was_favorite {
                    self.profile.favorites.remove(&channel);
                } else {
                    self.profile.favorites.insert(channel);
                }
                self.sync_favorites_to_filter();
            }
        });
        ui.add_space(4.);
        // Populate assistant state snapshot once on entering Settings instead of every frame.
        let cached = self
            .assistant_states
            .get_or_insert_with(integrations::AssistantStates::refresh)
            .clone();
        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(text("KI-Zugang für ChatGPT, Claude und Gemini (MCP)", 17., p.text).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if round_icon(ui, p, Glyph::Refresh, "Status neu prüfen", false, false)
                        .clicked()
                    {
                        self.assistant_states = Some(integrations::AssistantStates::refresh());
                    }
                });
            });
            ui.label(text(
                "Dein KI-Assistent kann dann in deiner Filmliste suchen und deine Merkliste lesen. Läuft komplett auf deinem Computer, ohne Konto und ohne Server. Nur lesend.",
                13.,
                p.muted,
            ));
            ui.add_space(8.);
            if cached.temporary {
                ui.label(text(
                    "Hinweis: MyMediathek läuft gerade nicht aus dem Programme-Ordner. Zieh die App zuerst in „Programme“ und richte den Zugang dann von dort ein.",
                    13.,
                    p.warning,
                ));
                ui.add_space(6.);
            }
            for assistant in integrations::Assistant::ALL {
                self.assistant_row(ui, p, assistant, cached.get(assistant));
            }
            ui.add_space(4.);
            egui::CollapsingHeader::new(text(
                "Andere Programme (Cursor, Windsurf, LM Studio …)",
                13.,
                p.text,
            ))
            .id_salt("mcp_other")
            .show(ui, |ui| {
                let mut shown = cached.generic_json.clone();
                ui.add(
                    egui::TextEdit::multiline(&mut shown)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .interactive(false),
                );
                ui.horizontal(|ui| {
                    if icon_action(ui, p, Glyph::Copy, "Einstellung kopieren", false, false)
                        .clicked()
                    {
                        ctx.copy_text(cached.generic_json.clone());
                        self.status = "MCP-Einstellung kopiert".into();
                    }
                    ui.label(text(
                        "In die MCP-Einstellungen des Assistenten einfügen. Werkzeuge: Sendungen suchen, Sender, Reihen, Merkliste, Verlauf.",
                        12.,
                        p.muted,
                    ));
                });
            });
        });
        ui.add_space(4.);
        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Updates", 17., p.text).strong());
            ui.label(text(
                format!(
                    "Installierte Version: {}. Neue Versionen werden über GitHub Releases geprüft, per SHA-256 und Apple-Notarisierung verifiziert und auf Wunsch direkt installiert.",
                    env!("CARGO_PKG_VERSION")
                ),
                13.,
                p.muted,
            ));
            ui.add_space(6.);
            if chip(
                ui,
                p,
                "Beim Start automatisch nach Updates suchen",
                self.profile.auto_check_updates,
            )
            .clicked()
            {
                self.profile.auto_check_updates = !self.profile.auto_check_updates;
                self.save();
            }
            ui.add_space(6.);
            let status = self.update_status.clone();
            ui.horizontal_wrapped(|ui| match &status {
                crate::updater::UpdateStatus::Checking => {
                    ui.spinner();
                    ui.label(text("Suche nach neuen Versionen …", 13., p.muted));
                }
                crate::updater::UpdateStatus::Downloading { downloaded, total } => {
                    let msg = match total {
                        Some(t) if *t > 0 => format!(
                            "Update wird geladen … {:.0} % ({} / {})",
                            (*downloaded as f64 / *t as f64 * 100.).clamp(0., 100.),
                            crate::downloads::format_bytes(*downloaded),
                            crate::downloads::format_bytes(*t)
                        ),
                        _ => format!(
                            "Update wird geladen … {}",
                            crate::downloads::format_bytes(*downloaded)
                        ),
                    };
                    ui.spinner();
                    ui.label(text(msg, 13., p.accent));
                }
                crate::updater::UpdateStatus::Installing => {
                    ui.spinner();
                    ui.label(text("Update wird installiert und neu gestartet …", 13., p.accent));
                }
                crate::updater::UpdateStatus::Available(info) => {
                    let btn_label = if crate::updater::can_self_update(info) {
                        format!("Version {} jetzt installieren", info.version)
                    } else {
                        format!("Version {} herunterladen", info.version)
                    };
                    if action(ui, p, btn_label, true).clicked() {
                        self.install_update(&ctx, info.clone());
                    }
                    if action(ui, p, "Release-Hinweise", false).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(info.html_url.clone()));
                    }
                }
                crate::updater::UpdateStatus::UpToDate => {
                    if action(ui, p, "Nach Updates suchen", false).clicked() {
                        self.check_updates(&ctx, true);
                    }
                    ui.label(text("Du nutzt bereits die neueste Version.", 13., p.accent));
                }
                crate::updater::UpdateStatus::Error(err) => {
                    if action(ui, p, "Erneut prüfen", false).clicked() {
                        self.check_updates(&ctx, true);
                    }
                    ui.label(text(err, 13., p.warning));
                }
                crate::updater::UpdateStatus::Idle => {
                    if action(ui, p, "Nach Updates suchen", false).clicked() {
                        self.check_updates(&ctx, true);
                    }
                }
            });
        });
        ui.add_space(4.);
        p.panel_frame(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(text("Über MyMediathek", 17., p.text).strong());
            ui.label(text(
                format!(
                    "Version {}. Freie Software unter der GPL Version 3. Ein unabhängiges Projekt, nicht verbunden mit MediathekView oder den Sendern.",
                    env!("CARGO_PKG_VERSION")
                ),
                13.,
                p.muted,
            ));
            ui.add_space(6.);
            for (title, body) in [
                (
                    "Filmliste",
                    "Die Liste der Sendungen stammt vom MediathekView-Projekt (mediathekview.de).",
                ),
                (
                    "Vorbild",
                    "Funktionsumfang und Import orientieren sich an MediathekView (GPL Version 3). MyMediathek ist eigenständig neu geschrieben.",
                ),
                (
                    "Inhalte",
                    "Sendungen, Beschreibungen und Vorschaubilder gehören den jeweiligen Sendern und werden nur verlinkt und angezeigt.",
                ),
                (
                    "Bausteine",
                    "Gebaut mit Rust, egui und weiteren freien Bibliotheken; deren Lizenzen stehen in den Quellen.",
                ),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(title, 13., p.text).strong());
                    ui.label(text(body, 13., p.muted));
                });
            }
            ui.add_space(4.);
            ui.horizontal(|ui| {
                ui.hyperlink_to("MediathekView", "https://mediathekview.de/");
                ui.label(text("·", 13., p.muted));
                ui.hyperlink_to("Lizenz von MediathekView", "https://mediathekview.de/lizenz/");
            });
        });
    }

    /// Subtle banner at the top of the main view whenever a newer GitHub Release is available.
    pub fn update_banner(&mut self, ui: &mut Ui, p: &Palette) {
        if self.update_dismissed {
            return;
        }
        let ctx = ui.ctx().clone();
        match self.update_status.clone() {
            crate::updater::UpdateStatus::Available(info) => {
                Frame::new()
                    .fill(p.accent_tint)
                    .stroke(Stroke::new(1., p.accent))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                text(
                                    format!(
                                        "Neue Version {} von MyMediathek verfügbar",
                                        info.version
                                    ),
                                    13.,
                                    p.text,
                                )
                                .strong(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action(ui, p, "Später", false).clicked() {
                                    self.update_dismissed = true;
                                }
                                if action(ui, p, "Details", false).clicked() {
                                    ctx.open_url(egui::OpenUrl::new_tab(info.html_url.clone()));
                                }
                                let label = if crate::updater::can_self_update(&info) {
                                    "Jetzt aktualisieren"
                                } else {
                                    "Herunterladen"
                                };
                                if action(ui, p, label, true).clicked() {
                                    self.install_update(&ctx, info);
                                }
                            });
                        });
                    });
                ui.add_space(8.);
            }
            crate::updater::UpdateStatus::Downloading { downloaded, total } => {
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.line))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spinner();
                            let msg = match total {
                                Some(t) if t > 0 => format!(
                                    "MyMediathek-Update wird geladen … {:.0} % ({} / {})",
                                    (downloaded as f64 / t as f64 * 100.).clamp(0., 100.),
                                    crate::downloads::format_bytes(downloaded),
                                    crate::downloads::format_bytes(t)
                                ),
                                _ => format!(
                                    "MyMediathek-Update wird geladen … {}",
                                    crate::downloads::format_bytes(downloaded)
                                ),
                            };
                            ui.label(text(msg, 13., p.text));
                        });
                    });
                ui.add_space(8.);
            }
            crate::updater::UpdateStatus::Installing => {
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.accent))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(text(
                                "Update wird geprüft und installiert — die App startet gleich neu …",
                                13.,
                                p.text,
                            ));
                        });
                    });
                ui.add_space(8.);
            }
            _ => {}
        }
    }
}

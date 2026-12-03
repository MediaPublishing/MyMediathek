//! Feedback and bug reports: transparent preview, consent, resilient local queue,
//! CSPRNG UUIDs, and native Rust HTTP delivery to the collector service.

use crate::{
    art, net,
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{action, chip, glyph_button_sized, icon_action},
    },
    App, Event,
};
use egui::{Align, Context, Frame, Layout, Margin, ScrollArea, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const SCHEMA: &str = "mymediathek-report/v1";
pub const FEEDBACK_EMAIL: &str = "info@etraininghq.com";
const GITHUB_ISSUES_URL: &str = "https://github.com/MediaPublishing/MyMediathek/issues/new";
const MIN_DESCRIPTION_CHARS: usize = 10;

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// Builds a `mailto:` URL that opens a pre-filled draft in the user's default email app
/// (no GitHub account required).
pub fn mailto_url(report: &Report) -> String {
    let prefix = match report.kind {
        Kind::Bug => "Fehler",
        Kind::Idea => "Idee",
    };
    let subject = format!("[MyMediathek {prefix}] {}", report.title);
    let mut body = report.description.clone();
    if let Some(t) = &report.technical {
        body.push_str(&format!(
            "\n\n---\nTechnische Angaben:\nVersion: {}\nSystem: {} ({})\nSeite: {}\nSendungen in der Filmliste: {}\nVorschaubilder aus Videos möglich: {}",
            t.version,
            t.os,
            t.arch,
            t.page,
            t.catalog_programs,
            if t.previews { "ja" } else { "nein" }
        ));
    }
    if body.chars().count() > 2000 {
        body = body.chars().take(1999).collect();
        body.push('…');
    }
    format!(
        "mailto:{FEEDBACK_EMAIL}?subject={}&body={}",
        percent_encode(&subject),
        percent_encode(&body)
    )
}

/// Opens a `mailto:` URL using the operating system's default email handler.
///
/// We intentionally bypass `ctx.open_url` / `webbrowser::open`, because on macOS
/// `webbrowser` resolves the default `https://` web browser and forces `mailto:`
/// into that browser (which silently drops it when no webmail handler is set),
/// instead of using the system's configured `mailto:` app.
pub fn open_mailto(url: &str) -> Result<(), String> {
    if !url.starts_with("mailto:") {
        return Err("Ungültiger E-Mail-Link".into());
    }
    #[cfg(target_os = "macos")]
    let output = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .output()
        .map_err(|e| format!("Systemstart fehlgeschlagen: {e}"))?;

    #[cfg(target_os = "windows")]
    let output = std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .output()
        .map_err(|e| format!("Systemstart fehlgeschlagen: {e}"))?;

    #[cfg(all(unix, not(target_os = "macos")))]
    let output = std::process::Command::new("xdg-open")
        .arg(url)
        .output()
        .map_err(|e| format!("Systemstart fehlgeschlagen: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            Err("kein Standard-E-Mail-Programm gefunden".into())
        } else {
            Err(stderr)
        }
    }
}

/// Builds a pre-filled public GitHub issue URL for the draft report.
/// Never includes the optional `contact` field so private details cannot leak publicly.
pub fn github_issue_url(report: &Report) -> String {
    let prefix = match report.kind {
        Kind::Bug => "[Fehler]",
        Kind::Idea => "[Idee]",
    };
    let label = match report.kind {
        Kind::Bug => "bug",
        Kind::Idea => "enhancement",
    };
    let title = format!("{prefix} {}", report.title);
    let mut body = report.description.clone();
    if let Some(t) = &report.technical {
        body.push_str(&format!(
            "\n\n### Technik\n- Version: {}\n- System: {} ({})\n- Seite: {}\n- Sendungen in der Filmliste: {}\n- Vorschaubilder aus Videos möglich: {}",
            t.version,
            t.os,
            t.arch,
            t.page,
            t.catalog_programs,
            if t.previews { "ja" } else { "nein" }
        ));
    }
    let mut url = url::Url::parse(GITHUB_ISSUES_URL).expect("valid static URL");
    url.query_pairs_mut()
        .append_pair("title", &title)
        .append_pair("body", &body)
        .append_pair("labels", label);
    url.into()
}

/// The collector address: set at build time or by environment variable.
pub fn endpoint() -> Option<String> {
    std::env::var("MYMEDIATHEK_REPORT_ENDPOINT")
        .ok()
        .or_else(|| option_env!("MYMEDIATHEK_REPORT_ENDPOINT").map(str::to_owned))
        .map(|url| url.trim().to_owned())
        .filter(|url| url.starts_with("https://") || url.starts_with("http://127.0.0.1"))
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Bug,
    Idea,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Technical {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub page: String,
    pub catalog_programs: usize,
    pub previews: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema: String,
    #[serde(rename = "reportID")]
    pub report_id: String,
    pub kind: Kind,
    pub title: String,
    pub description: String,
    /// Optional; stays in the private collector, never in the ticket.
    pub contact: String,
    pub technical: Option<Technical>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Queued {
    pub report: Report,
    /// queued, sent or failed
    pub state: String,
    pub note: String,
    pub created: u64,
}

#[derive(Default)]
pub struct Draft {
    pub open: bool,
    pub kind: Kind,
    pub title: String,
    pub description: String,
    pub contact: String,
    pub technical: bool,
    pub sending: bool,
    pub message: String,
}

fn queue_path(storage: &Path) -> PathBuf {
    storage.join("reports.json")
}

/// Safely loads the local feedback queue, quarantining a corrupt file instead of silently wiping it.
pub fn load_queue(storage: &Path) -> Vec<Queued> {
    let path = queue_path(storage);
    let Ok(file) = fs::File::open(&path) else {
        return Vec::new();
    };
    match serde_json::from_reader(file) {
        Ok(queue) => queue,
        Err(_) => {
            let stamp = now_seconds();
            let _ = fs::copy(&path, storage.join(format!("reports.corrupt-{stamp}.json")));
            Vec::new()
        }
    }
}

pub fn save_queue(storage: &Path, queue: &[Queued]) {
    if storage.as_os_str().is_empty() {
        return;
    }
    let tmp = storage.join("reports.tmp");
    if let Ok(mut file) = fs::File::create(&tmp) {
        if serde_json::to_writer_pretty(&mut file, queue).is_ok()
            && file.flush().is_ok()
            && file.sync_all().is_ok()
        {
            let _ = fs::rename(tmp, queue_path(storage));
        }
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Cryptographically random UUID v4.
fn report_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Posts one report to the collector using our native Rust HTTP client.
pub fn deliver(endpoint: &str, report: &Report) -> Result<String, String> {
    let body = serde_json::to_vec(report).map_err(|e| e.to_string())?;
    let (status, text) = net::post_json(endpoint, &body, Duration::from_secs(15))?;
    let answer: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    if (200..300).contains(&status) && answer["accepted"] == true {
        Ok(answer["state"].as_str().unwrap_or("received").to_owned())
    } else if status == 0 {
        Err("Keine Verbindung zum Empfang".into())
    } else {
        Err(format!(
            "Empfang lehnte ab ({status}{})",
            answer["error"]
                .as_str()
                .map(|e| format!(", {e}"))
                .unwrap_or_default()
        ))
    }
}

impl App {
    fn technical(&self) -> Technical {
        Technical {
            version: env!("CARGO_PKG_VERSION").into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            page: self.page.label().into(),
            catalog_programs: if self.demo { 0 } else { self.films.len() },
            previews: self.previews.available(),
        }
    }

    fn draft_report(&self) -> Report {
        let d = &self.report;
        Report {
            schema: SCHEMA.into(),
            report_id: String::new(),
            kind: d.kind,
            title: d.title.trim().chars().take(120).collect(),
            description: d.description.trim().chars().take(4000).collect(),
            contact: d.contact.trim().chars().take(200).collect(),
            technical: d.technical.then(|| self.technical()),
        }
    }

    fn submit_report(&mut self, ctx: &Context) {
        let mut report = self.draft_report();
        report.report_id = report_id();
        self.reports.push(Queued {
            report,
            state: "queued".into(),
            note: String::new(),
            created: now_seconds(),
        });
        save_queue(&self.storage, &self.reports);
        self.report.title.clear();
        self.report.description.clear();
        self.send_reports(ctx);
    }

    pub fn send_reports(&mut self, ctx: &Context) {
        let Some(endpoint) = endpoint() else {
            self.report.message =
                "Gespeichert. Der Versand startet, sobald der Empfangsdienst eingerichtet ist."
                    .into();
            return;
        };
        let waiting: Vec<Report> = self
            .reports
            .iter()
            .filter(|q| q.state != "sent")
            .map(|q| q.report.clone())
            .collect();
        if waiting.is_empty() || self.report.sending {
            return;
        }
        self.report.sending = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let results = waiting
                .into_iter()
                .map(|report| {
                    let result = deliver(&endpoint, &report);
                    (report.report_id, result)
                })
                .collect();
            let _ = tx.send(Event::Reports(results));
            ctx.request_repaint();
        });
    }

    pub fn reports_delivered(&mut self, results: Vec<(String, Result<String, String>)>) {
        self.report.sending = false;
        let mut sent = 0;
        let mut failed = None;
        for (id, result) in results {
            if let Some(entry) = self.reports.iter_mut().find(|q| q.report.report_id == id) {
                match result {
                    Ok(state) => {
                        entry.state = "sent".into();
                        entry.note = state;
                        sent += 1;
                    }
                    Err(error) => {
                        entry.state = "failed".into();
                        entry.note = error.clone();
                        failed = Some(error);
                    }
                }
            }
        }
        save_queue(&self.storage, &self.reports);
        self.report.message = match (sent, failed) {
            (_, Some(error)) => {
                format!("Nicht gesendet: {error}. Die Meldung bleibt gespeichert.")
            }
            (1, None) => "Danke! Deine Meldung ist angekommen.".into(),
            (n, None) => format!("Danke! {n} Meldungen sind angekommen."),
        };
    }

    /// The feedback window.
    pub fn report_window(&mut self, ctx: &Context, p: &Palette) {
        if !self.report.open {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("report_window"))
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1., p.line))
                    .corner_radius(18)
                    .inner_margin(Margin::same(28)),
            )
            .show(ctx, |ui| {
                ui.set_width(540f32.min(ctx.content_rect().width() - 120.));
                ui.spacing_mut().item_spacing.y = 8.;
                ui.horizontal(|ui| {
                    ui.label(text("Feedback senden", 22., p.text).family(art::heading()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if glyph_button_sized(ui, p, Glyph::Close, "Schließen", false, 34.)
                            .clicked()
                        {
                            self.report.open = false;
                        }
                    });
                });
                let has_collector = endpoint().is_some();
                ui.label(text(
                    if has_collector {
                        "Melde einen Fehler oder schlag eine Verbesserung vor. Die Meldung landet direkt bei uns im Team und wird dort bearbeitet."
                    } else {
                        "Melde einen Fehler oder schlag eine Verbesserung vor — einfach per E-Mail (kein GitHub-Konto nötig) oder direkt auf GitHub."
                    },
                    13.,
                    p.muted,
                ));
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    if chip(ui, p, "Fehler melden", self.report.kind == Kind::Bug).clicked() {
                        self.report.kind = Kind::Bug;
                    }
                    if chip(ui, p, "Idee vorschlagen", self.report.kind == Kind::Idea).clicked() {
                        self.report.kind = Kind::Idea;
                    }
                });
                ui.add_space(8.);
                ui.label(text("Kurz zusammengefasst", 13., p.muted));
                ui.add(
                    egui::TextEdit::singleline(&mut self.report.title)
                        .desired_width(f32::INFINITY)
                        .min_size(Vec2::new(0., 34.))
                        .align(egui::Align2::LEFT_CENTER)
                        .char_limit(120)
                        .hint_text(if self.report.kind == Kind::Bug {
                            "z. B. Vorschaubild lädt nicht"
                        } else {
                            "z. B. Sendungen nach Sprache filtern"
                        }),
                );
                ui.add_space(6.);
                ui.label(text(
                    if self.report.kind == Kind::Bug {
                        "Was ist passiert, und was hättest du erwartet? (mind. 10 Zeichen)"
                    } else {
                        "Was wünschst du dir, und wofür? (mind. 10 Zeichen)"
                    },
                    13.,
                    p.muted,
                ));
                ui.add(
                    egui::TextEdit::multiline(&mut self.report.description)
                        .desired_width(f32::INFINITY)
                        .desired_rows(5)
                        .char_limit(4000),
                );
                if has_collector {
                    ui.add_space(6.);
                    ui.label(text("Kontakt für Rückfragen (freiwillig)", 13., p.muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.report.contact)
                            .desired_width(f32::INFINITY)
                            .min_size(Vec2::new(0., 32.))
                            .align(egui::Align2::LEFT_CENTER)
                            .char_limit(200)
                            .hint_text("E-Mail oder Name, bleibt intern"),
                    );
                }
                ui.add_space(8.);
                if chip(ui, p, "Technische Angaben mitsenden", self.report.technical).clicked() {
                    self.report.technical = !self.report.technical;
                }
                ui.label(text(
                    "Version, Betriebssystem, offene Seite und Größe der Filmliste. Keine Merkliste, kein Verlauf, keine Pfade.",
                    12.,
                    p.muted,
                ));
                ui.add_space(4.);
                let preview = self.draft_report();
                egui::CollapsingHeader::new(text("Das wird gesendet", 13., p.text))
                    .id_salt("report_payload")
                    .show(ui, |ui| {
                        let mut shown = serde_json::to_string_pretty(&preview).unwrap_or_default();
                        ScrollArea::vertical().max_height(160.).show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut shown)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .interactive(false),
                            );
                        });
                        ui.label(text(
                            if has_collector {
                                "Titel, Beschreibung und technische Angaben werden ein privates Ticket. Der Kontakt bleibt im internen Eingang und wird nach 30 Tagen gelöscht."
                            } else {
                                "Per E-Mail öffnet sich dein E-Mail-Programm mit einer vorausgefüllten Nachricht. Auf GitHub werden niemals persönliche Kontaktdaten vorausgefüllt."
                            },
                            12.,
                            p.muted,
                        ));
                    });
                ui.add_space(10.);
                let title_ok = !self.report.title.trim().is_empty();
                let desc_len = self.report.description.trim().chars().count();
                let desc_ok = desc_len >= MIN_DESCRIPTION_CHARS;
                let ready = title_ok && desc_ok && !self.report.sending;
                ui.horizontal_wrapped(|ui| {
                    if has_collector {
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                icon_action(
                                    ui,
                                    p,
                                    Glyph::Forward,
                                    if self.report.sending {
                                        "Wird gesendet …"
                                    } else {
                                        "Senden"
                                    },
                                    true,
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            self.submit_report(ctx);
                        }
                        let waiting = self.reports.iter().filter(|q| q.state != "sent").count();
                        if waiting > 0
                            && !self.report.sending
                            && action(ui, p, format!("{waiting} wartende erneut senden"), false)
                                .clicked()
                        {
                            self.send_reports(ctx);
                        }
                    } else {
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                icon_action(
                                    ui,
                                    p,
                                    Glyph::Chat,
                                    "Per E-Mail senden",
                                    true,
                                    false,
                                )
                            })
                            .inner
                            .on_hover_text(
                                "Öffnet dein Standard-E-Mail-Programm mit einer vorausgefüllten Nachricht",
                            )
                            .clicked()
                        {
                            let url = mailto_url(&preview);
                            match open_mailto(&url) {
                                Ok(()) => {
                                    self.report.message =
                                        "Dein E-Mail-Programm wurde mit einer vorausgefüllten Nachricht geöffnet — dort nur noch absenden."
                                            .into();
                                }
                                Err(err) => {
                                    self.report.message = format!(
                                        "E-Mail-Programm konnte nicht geöffnet werden ({err}). Nutze alternativ „Text kopieren“ oder „Auf GitHub melden“."
                                    );
                                }
                            }
                        }
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                icon_action(
                                    ui,
                                    p,
                                    Glyph::External,
                                    "Auf GitHub melden",
                                    false,
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            let url = github_issue_url(&preview);
                            ctx.open_url(egui::OpenUrl::new_tab(url));
                            self.report.message =
                                "GitHub-Formular wurde im Browser geöffnet — dort nur noch auf „Create“ klicken."
                                    .into();
                        }
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                icon_action(
                                    ui,
                                    p,
                                    Glyph::Copy,
                                    "Text kopieren",
                                    false,
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            let mut copied =
                                format!("{}\n\n{}", preview.title, preview.description);
                            if let Some(t) = &preview.technical {
                                copied.push_str(&format!(
                                    "\n\nVersion: {} ({} / {})",
                                    t.version, t.os, t.arch
                                ));
                            }
                            ctx.copy_text(copied);
                            self.report.message = "Text in die Zwischenablage kopiert.".into();
                        }
                    }
                });
                if !ready && !self.report.sending {
                    ui.add_space(4.);
                    let missing = if !title_ok {
                        "Bitte gib zuerst eine kurze Zusammenfassung ein.".to_owned()
                    } else {
                        let remaining = MIN_DESCRIPTION_CHARS.saturating_sub(desc_len);
                        format!(
                            "Bitte beschreibe dein Anliegen etwas genauer (noch {remaining} Zeichen)."
                        )
                    };
                    ui.label(text(missing, 12., p.warning));
                }
                if !self.report.message.is_empty() {
                    ui.add_space(6.);
                    ui.label(text(&self.report.message, 13., p.accent));
                }
                if !self.reports.is_empty() {
                    ui.add_space(10.);
                    ui.label(text("Deine Meldungen", 13., p.muted).strong());
                    for entry in self.reports.iter().rev().take(5) {
                        let state = match entry.state.as_str() {
                            "sent" => "angekommen",
                            "failed" => "nicht gesendet",
                            _ => "wartet auf Versand",
                        };
                        ui.horizontal(|ui| {
                            ui.label(text(&entry.report.title, 13., p.text));
                            ui.label(text(format!("· {state}"), 12., p.muted));
                        })
                        .response
                        .on_hover_text(format!("Meldungsnummer {}", entry.report.report_id));
                    }
                }
            });
        if modal.should_close() && !self.report.sending {
            self.report.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app's report must match reporting/schema.mjs exactly.
    #[test]
    fn report_matches_collector_schema() {
        let report = Report {
            schema: SCHEMA.into(),
            report_id: report_id(),
            kind: Kind::Idea,
            title: "Titel".into(),
            description: "Eine ausreichend lange Beschreibung.".into(),
            contact: String::new(),
            technical: Some(Technical {
                version: "0.1.0".into(),
                os: "macos".into(),
                arch: "aarch64".into(),
                page: "Entdecken".into(),
                catalog_programs: 3,
                previews: true,
            }),
        };
        let value = serde_json::to_value(&report).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "contact",
                "description",
                "kind",
                "reportID",
                "schema",
                "technical",
                "title"
            ]
        );
        let mut technical: Vec<_> = value["technical"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        technical.sort();
        assert_eq!(
            technical,
            [
                "arch",
                "catalogPrograms",
                "os",
                "page",
                "previews",
                "version"
            ]
        );
        assert_eq!(value["kind"], "idea");
        let id = regex::Regex::new(
            r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
        )
        .unwrap();
        for _ in 0..50 {
            assert!(id.is_match(&report_id()));
        }
        assert_ne!(report_id(), report_id());
    }

    #[test]
    fn github_issue_url_excludes_private_contact() {
        let report = Report {
            schema: SCHEMA.into(),
            report_id: report_id(),
            kind: Kind::Bug,
            title: "Vorschaubild fehlt".into(),
            description: "Bei ARD-Sendungen wird kein Bild angezeigt.".into(),
            contact: "privat@example.invalid".into(),
            technical: None,
        };
        let url = github_issue_url(&report);
        assert!(url.starts_with(GITHUB_ISSUES_URL));
        assert!(url.contains("Vorschaubild"));
        assert!(!url.contains("privat@example.invalid"));
    }

    #[test]
    fn mailto_url_encodes_german_text_and_targets_feedback_email() {
        let report = Report {
            schema: SCHEMA.into(),
            report_id: report_id(),
            kind: Kind::Idea,
            title: "Größere Schrift".into(),
            description: "Bitte eine größere Schrift für den Überblick.".into(),
            contact: String::new(),
            technical: None,
        };
        let url = mailto_url(&report);
        assert!(url.starts_with("mailto:info@etraininghq.com?subject="));
        assert!(url.contains("&body="));
        assert!(!url.contains(' '));
        assert!(open_mailto("https://example.com").is_err());
    }

    /// Run against the local test collector:
    /// `node reporting/local-server.mjs 8787` and then
    /// `MYMEDIATHEK_REPORT_ENDPOINT=http://127.0.0.1:8787/api/reports cargo test delivers -- --ignored`
    #[test]
    #[ignore]
    fn delivers_to_local_collector() {
        let endpoint = endpoint().expect("MYMEDIATHEK_REPORT_ENDPOINT");
        let report = Report {
            schema: SCHEMA.into(),
            report_id: report_id(),
            kind: Kind::Bug,
            title: "Testmeldung aus cargo test".into(),
            description: "Synthetische Meldung für den Ende-zu-Ende-Test.".into(),
            contact: String::new(),
            technical: None,
        };
        assert_eq!(deliver(&endpoint, &report).unwrap(), "received");
        assert!(deliver(&endpoint, &report).is_ok());
    }
}

//! Offline release notes. Keep this list newest first, using the GitHub release date (UTC).
use crate::{
    ui::theme::{text, Palette},
    App,
};
use egui::Ui;

const RELEASES: &[(&str, &str, &[&str])] = &[
    (
        "0.4.0",
        "28.12.2026",
        &[
            "Unter „Eigene Filme“ kannst du lokale Ordner, MEGA oder Google Drive hinzufügen. Serien und Unterordner erscheinen als Sammlungen.",
            "Ergänze Filmdaten über Cinemeta oder wähle mehrere Filme und Sammlungen für die optionale Websuche und Cover-Erstellung mit ChatGPT aus.",
            "Im Schwebefenster liegt die Deckkraft über dem Video. Ab 2× kannst du das Tempo in Viertelschritten bis 3× erhöhen.",
        ],
    ),
    (
        "0.3.0",
        "27.12.2026",
        &[
            "„Frisch“ zeigt die neuesten Sendungen passend zu deinen Filtern. Künftige Sendetermine findest du weiterhin unter „Alle Sendungen“.",
            "Autoplay wechselt auch im Schwebefenster zur nächsten Folge. Der Player merkt sich dein Tempo.",
            "Über das Auge neben der Folgenzahl blendest du bereits gesehene Sendungen aus und wieder ein.",
            "Im TV-Guide kannst du eigene Kanäle zusammenstellen. YouTube und das Internet Archive sind als weitere Quellen verfügbar.",
        ],
    ),
    ("0.2.2", "03.12.2026", &["Eine App für Apple Silicon und Intel. Die Senderfilter lassen sich leichter bedienen."]),
    ("0.2.1", "03.12.2026", &["Der Feedback-Link öffnet dein Mailprogramm wieder zuverlässig."]),
    ("0.2.0", "03.12.2026", &["Updates direkt aus der App installieren und Sendungen nach Verfügbarkeit im eigenen Land filtern."]),
    ("0.1.0", "03.12.2026", &["Erste Version mit Mediathekensuche, Mac-Player, Merkliste und Import aus MediathekView."]),
];

pub fn record_version(last: &mut String) -> bool {
    let version = env!("CARGO_PKG_VERSION");
    if RELEASES
        .first()
        .is_some_and(|r| r.0 == version && !r.2.is_empty())
        && (last.is_empty() || crate::updater::is_newer(version, last))
    {
        *last = version.into();
        true
    } else {
        false
    }
}

impl App {
    pub fn news_history(&self, ui: &mut Ui, p: &Palette) {
        ui.add_space(6.);
        p.panel_frame(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for (i, &(version, date, changes)) in RELEASES.iter().enumerate() {
                if i > 0 {
                    ui.add_space(5.);
                    ui.separator();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(format!("Version {version}"), 15., p.text).strong());
                    ui.label(text(date, 13., p.muted));
                });
                for change in changes {
                    ui.label(text(*change, 14., p.text));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_profile_gets_news_once_even_after_relaunch() {
        let mut profile: crate::Profile = serde_json::from_str(r#"{"seen":["demo:1"]}"#).unwrap();
        assert!(record_version(&mut profile.last_news_version));
        let bytes = serde_json::to_vec(&profile).unwrap();
        let mut restored: crate::Profile = serde_json::from_slice(&bytes).unwrap();
        assert!(!record_version(&mut restored.last_news_version));
        assert!(restored.seen.contains("demo:1"));
        assert_eq!(restored.last_news_version, env!("CARGO_PKG_VERSION"));
        assert!(RELEASES
            .windows(2)
            .all(|w| crate::updater::is_newer(w[0].0, w[1].0)));
    }

    #[test]
    fn downgrade_does_not_reannounce_or_overwrite_the_newer_version() {
        let mut newer = String::from("99.0.0");
        assert!(!record_version(&mut newer));
        assert_eq!(newer, "99.0.0");
    }
}

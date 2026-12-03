//! Left navigation sidebar: pages, saved search presets, feedback, and settings.

use crate::{
    art,
    ui::{
        icons::{rounded_triangle, Glyph},
        theme::{text, Palette},
        widgets::{nav_row, nav_section},
    },
    App, Page,
};
use egui::{Align, Layout, ScrollArea, Stroke, Ui, Vec2};

impl App {
    pub fn sidebar(&mut self, ui: &mut Ui, p: &Palette) {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.add_space(4.);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 34.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(4.);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.), egui::Sense::hover());
                let c = rect.center() + Vec2::new(1., 0.);
                rounded_triangle(
                    ui.painter(),
                    [
                        c + Vec2::new(-7., -10.),
                        c + Vec2::new(10., 0.),
                        c + Vec2::new(-7., 10.),
                    ],
                    3.,
                    p.accent,
                );
                ui.add_space(2.);
                let size = if ui.available_width() < 130. {
                    15.
                } else {
                    17.
                };
                ui.label(text("MyMediathek", size, p.text).family(art::heading()));
            },
        );
        ui.add_space(20.);
        let scroll_height = (ui.available_height() - 90.).max(0.);
        ScrollArea::vertical()
            .id_salt("sidebar")
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for page in [Page::Discover, Page::Library] {
                    self.nav_item(ui, p, page);
                }
                nav_section(ui, p, "MEINE MEDIATHEK");
                for page in [Page::Saved, Page::History, Page::Follows, Page::Downloads] {
                    self.nav_item(ui, p, page);
                }
                nav_section(ui, p, "GESPEICHERTE SUCHEN");
                let mut chosen = None;
                let mut remove = None;
                for (index, (name, preset)) in self.profile.presets.iter().enumerate() {
                    let active = self.page == Page::Library
                        && self.selected.is_none()
                        && self.filter == *preset;
                    let response = nav_row(ui, p, Glyph::Search, name, active);
                    if response.clicked() {
                        chosen = Some(index);
                    }
                    response.context_menu(|ui| {
                        if ui.button("Gespeicherte Suche entfernen").clicked() {
                            remove = Some(index);
                            ui.close();
                        }
                    });
                }
                if let Some(index) = chosen {
                    self.close_playback();
                    self.filter = self.profile.presets[index].1.clone();
                    self.filter.normalize();
                    self.go(Page::Library);
                    self.modified = true;
                    self.save();
                }
                if let Some(index) = remove {
                    self.profile.presets.remove(index);
                    self.save();
                }
                if nav_row(ui, p, Glyph::Plus, "Suche speichern", false)
                    .on_hover_text("Aktuelle Suche und Filter unter einem Namen speichern")
                    .clicked()
                {
                    self.close_playback();
                    self.go(Page::Library);
                    self.filters_open = true;
                    ui.ctx()
                        .memory_mut(|memory| memory.request_focus(egui::Id::unique("preset_name")));
                }
            });
        let (line, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.), egui::Sense::hover());
        ui.painter().line_segment(
            [line.left_center(), line.right_center()],
            Stroke::new(1., p.line),
        );
        if nav_row(ui, p, Glyph::Chat, "Feedback senden", self.report.open)
            .on_hover_text("Fehler melden oder eine Idee vorschlagen")
            .clicked()
        {
            self.report.open = true;
            self.report.message.clear();
        }
        self.nav_item(ui, p, Page::Settings);
    }

    fn nav_item(&mut self, ui: &mut Ui, p: &Palette, page: Page) {
        let active = self.page == page && self.selected.is_none();
        let glyph = match page {
            Page::Discover => Glyph::Home,
            Page::Library => Glyph::Grid,
            Page::Saved => Glyph::Bookmark,
            Page::History => Glyph::Clock,
            Page::Follows => Glyph::Bell,
            Page::Downloads => Glyph::Download,
            Page::Settings => Glyph::Settings,
        };
        if nav_row(ui, p, glyph, page.label(), active).clicked() {
            self.close_playback();
            self.go(page);
        }
    }
}

//! Search bar with keyboard-driven suggestions, backspace filter popping, and collapsible filter panel.

use crate::{
    art,
    catalog::Filter,
    query::Sort,
    ui::{
        icons::Glyph,
        theme::{text, Palette},
        widgets::{
            action, arrow_nav, chip, focus_ring, glyph_button, glyph_button_sized, icon_text_button,
        },
    },
    App, Page,
};
use egui::{
    pos2, Align, Align2, Button, Color32, Context, FontId, Frame, Id, Key, Layout, Margin,
    Modifiers, Order, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};

pub const SEARCH_ID: &str = "main_search";
const BAR_HEIGHT: f32 = 46.;

/// One-click filters shown as chips under the search bar and offered as
/// suggestions when their keyword is typed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    Unseen,
    Saved,
    Hd,
    Subtitles,
    Live,
    NoTrailers,
    Short,
    Medium,
    Long,
}

impl Quick {
    /// Shown in the always-visible chip row.
    pub const ROW: [Quick; 4] = [Quick::Unseen, Quick::Hd, Quick::Subtitles, Quick::Live];
    pub const TOGGLES: [Quick; 6] = [
        Quick::Unseen,
        Quick::Saved,
        Quick::Hd,
        Quick::Subtitles,
        Quick::Live,
        Quick::NoTrailers,
    ];
    pub const DURATIONS: [Quick; 3] = [Quick::Short, Quick::Medium, Quick::Long];

    pub fn label(self) -> &'static str {
        match self {
            Self::Unseen => "Ungesehen",
            Self::Saved => "Gemerkt",
            Self::Hd => "HD",
            Self::Subtitles => "Untertitel",
            Self::Live => "Live",
            Self::NoTrailers => "Ohne Trailer",
            Self::Short => "Bis 20 Min.",
            Self::Medium => "20–60 Min.",
            Self::Long => "Ab 60 Min.",
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Unseen => &["ungesehen", "neu"],
            Self::Saved => &["gemerkt", "merkliste"],
            Self::Hd => &["hd"],
            Self::Subtitles => &["untertitel", "ut"],
            Self::Live => &["live"],
            Self::NoTrailers => &["trailer", "ohne trailer"],
            Self::Short => &["kurz"],
            Self::Medium => &["mittel"],
            Self::Long => &["lang", "spielfilm"],
        }
    }

    fn range(self) -> Option<(u32, u32)> {
        match self {
            Self::Short => Some((0, 20)),
            Self::Medium => Some((20, 60)),
            Self::Long => Some((60, 0)),
            _ => None,
        }
    }

    pub fn active(self, f: &Filter) -> bool {
        match self {
            Self::Unseen => f.unseen,
            Self::Saved => f.saved,
            Self::Hd => f.hd,
            Self::Subtitles => f.subtitles,
            Self::Live => f.live,
            Self::NoTrailers => f.hide_trailers,
            _ => self.range() == Some((f.min, f.max)),
        }
    }

    pub fn toggle(self, f: &mut Filter) {
        let on = !self.active(f);
        match self {
            Self::Unseen => f.unseen = on,
            Self::Saved => f.saved = on,
            Self::Hd => f.hd = on,
            Self::Subtitles => f.subtitles = on,
            Self::Live => f.live = on,
            Self::NoTrailers => f.hide_trailers = on,
            _ => {
                (f.min, f.max) = if on {
                    self.range().unwrap_or((0, 0))
                } else {
                    (0, 0)
                }
            }
        }
    }
}

/// An active filter shown as a removable token.
#[derive(Clone)]
enum Token {
    Channel(String),
    Topic,
    Quick(Quick),
    Duration,
    Audio,
    Sign,
    Geo,
    Dedup,
    Regex,
}

#[derive(Clone)]
pub enum Suggestion {
    Channel(String),
    Topic(String, usize),
    Quick(Quick),
    Preset(usize),
    Film(usize),
}

impl Suggestion {
    fn section(&self) -> &'static str {
        match self {
            Self::Channel(_) => "SENDER",
            Self::Topic(..) => "THEMEN",
            Self::Quick(_) => "FILTER",
            Self::Preset(_) => "GESPEICHERTE SUCHEN",
            Self::Film(_) => "SENDUNGEN",
        }
    }
}

impl App {
    fn tokens(&self) -> Vec<(Token, String)> {
        let f = &self.filter;
        let mut tokens = Vec::new();
        for channel in &f.channels {
            tokens.push((Token::Channel(channel.clone()), channel.clone()));
        }
        if !f.topic.is_empty() {
            tokens.push((Token::Topic, format!("Thema: {}", f.topic)));
        }
        for quick in Quick::TOGGLES {
            if quick.active(f) {
                tokens.push((Token::Quick(quick), quick.label().into()));
            }
        }
        if let Some(quick) = Quick::DURATIONS.into_iter().find(|q| q.active(f)) {
            tokens.push((Token::Quick(quick), quick.label().into()));
        } else if f.min > 0 || f.max > 0 {
            let label = match (f.min, f.max) {
                (min, 0) => format!("Ab {min} Min."),
                (0, max) => format!("Bis {max} Min."),
                (min, max) => format!("{min}–{max} Min."),
            };
            tokens.push((Token::Duration, label));
        }
        if f.only_audio {
            tokens.push((Token::Audio, "Nur Hörfassung".into()));
        } else if !f.hide_audio {
            tokens.push((Token::Audio, "Mit Hörfassung".into()));
        }
        if f.only_sign {
            tokens.push((Token::Sign, "Nur Gebärdensprache".into()));
        } else if !f.hide_sign {
            tokens.push((Token::Sign, "Mit Gebärdensprache".into()));
        }
        if f.hide_geo {
            tokens.push((Token::Geo, "Ohne Länderangabe".into()));
        }
        if !f.dedup {
            tokens.push((Token::Dedup, "Mit Doppelten".into()));
        }
        if f.regex {
            tokens.push((Token::Regex, "Regulärer Ausdruck".into()));
        }
        tokens
    }

    fn remove_token(&mut self, token: Token) {
        let is_channel = matches!(token, Token::Channel(_));
        let f = &mut self.filter;
        match token {
            Token::Channel(name) => f.channels.retain(|c| c != &name),
            Token::Topic => f.topic.clear(),
            Token::Quick(quick) => quick.toggle(f),
            Token::Duration => (f.min, f.max) = (0, 0),
            Token::Audio => (f.hide_audio, f.only_audio) = (true, false),
            Token::Sign => (f.hide_sign, f.only_sign) = (true, false),
            Token::Geo => f.hide_geo = false,
            Token::Dedup => f.dedup = true,
            Token::Regex => f.regex = false,
        }
        if is_channel {
            self.refresh_highlights();
        }
        self.modified = true;
        self.save();
    }

    fn channel_active(&self, channel: &str) -> bool {
        self.filter
            .channels
            .iter()
            .any(|c| c.eq_ignore_ascii_case(channel))
    }

    fn toggle_channel(&mut self, channel: &str) {
        if self.filter.channels.iter().any(|c| c == channel) {
            self.filter.channels.retain(|c| c != channel);
        } else {
            self.filter.channels.push(channel.to_owned());
        }
    }

    pub fn suggestions(&self) -> Vec<Suggestion> {
        let query = self.filter.query.trim().to_lowercase();
        let mut out = Vec::new();
        if query.is_empty() {
            out.extend(
                Quick::TOGGLES
                    .into_iter()
                    .filter(|q| !q.active(&self.filter))
                    .take(4)
                    .map(Suggestion::Quick),
            );
            out.extend(
                (0..self.profile.presets.len())
                    .take(4)
                    .map(Suggestion::Preset),
            );
            return out;
        }
        if self.filter.regex {
            return out;
        }
        out.extend(
            self.channels
                .iter()
                .filter(|c| c.to_lowercase().contains(&query) && !self.channel_active(c))
                .take(3)
                .map(|c| Suggestion::Channel(c.clone())),
        );
        let mut topics: Vec<_> = self
            .topics
            .iter()
            .filter(|(_, lower, _)| lower.starts_with(&query))
            .take(4)
            .collect();
        if topics.len() < 4 {
            topics.extend(
                self.topics
                    .iter()
                    .filter(|(_, lower, _)| !lower.starts_with(&query) && lower.contains(&query))
                    .take(4 - topics.len()),
            );
        }
        out.extend(
            topics
                .into_iter()
                .filter(|(topic, ..)| *topic != self.filter.topic)
                .map(|(topic, _, count)| Suggestion::Topic(topic.clone(), *count)),
        );
        if query.chars().count() >= 2 {
            out.extend(
                Quick::TOGGLES
                    .into_iter()
                    .chain(Quick::DURATIONS)
                    .filter(|q| q.keywords().iter().any(|k| k.starts_with(&query)))
                    .map(Suggestion::Quick),
            );
        }
        if !self.searching {
            out.extend((0..self.results.len().min(5)).map(Suggestion::Film));
        }
        out
    }

    fn apply_suggestion(&mut self, ctx: &Context, suggestion: Suggestion) {
        self.highlight = None;
        match suggestion {
            Suggestion::Channel(channel) => {
                if !self.channel_active(&channel) {
                    self.toggle_channel(&channel);
                }
                self.filter.query.clear();
            }
            Suggestion::Topic(topic, _) => {
                self.filter.topic = topic;
                self.filter.query.clear();
            }
            Suggestion::Quick(quick) => {
                quick.toggle(&mut self.filter);
                self.filter.query.clear();
            }
            Suggestion::Preset(index) => {
                if let Some((_, preset)) = self.profile.presets.get(index) {
                    self.filter = preset.clone();
                    self.filter.normalize();
                }
            }
            Suggestion::Film(row) => {
                if row < self.results.len() {
                    self.open_details(row);
                }
                self.suggest_closed = true;
                ctx.memory_mut(|m| m.surrender_focus(Id::unique(SEARCH_ID)));
                return;
            }
        }
        if !matches!(self.page, Page::Saved | Page::History | Page::Follows) {
            self.go(Page::Library);
        }
        self.modified = true;
        self.save();
        ctx.memory_mut(|m| m.request_focus(Id::unique(SEARCH_ID)));
    }

    pub fn toolbar(&mut self, ui: &mut Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let search_id = Id::unique(SEARCH_ID);
        let cmd_f = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F));
        let slash = !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::Slash) {
                    i.events
                        .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
                    true
                } else {
                    false
                }
            });
        if cmd_f || slash {
            ctx.memory_mut(|m| m.request_focus(search_id));
        }
        let focused = ctx.memory(|m| m.has_focus(search_id));
        let over_popup = self
            .popup_rect
            .zip(ctx.pointer_hover_pos())
            .is_some_and(|(rect, pos)| rect.contains(pos));
        let suggestions = if (focused || over_popup) && !self.suggest_closed {
            self.suggestions()
        } else {
            Vec::new()
        };
        if self.highlight.is_some_and(|h| h >= suggestions.len()) {
            self.highlight = None;
        }
        let tokens = self.tokens();
        let mut apply = None;
        let mut focus_to = None;
        let mut leave = false;
        let mut pop_last_token = false;
        if focused {
            let count = suggestions.len();
            let empty_query = self.filter.query.is_empty();
            ctx.input_mut(|input| {
                // Backspace in an empty search field removes the most recently added filter token.
                if empty_query
                    && !tokens.is_empty()
                    && input.consume_key(Modifiers::NONE, Key::Backspace)
                {
                    pop_last_token = true;
                }
                if count > 0 {
                    if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                        self.highlight = Some(self.highlight.map_or(0, |h| (h + 1) % count));
                    }
                    if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                        self.highlight = Some(
                            self.highlight
                                .map_or(count - 1, |h| (h + count - 1) % count),
                        );
                    }
                    if let Some(h) = self.highlight {
                        if input.consume_key(Modifiers::NONE, Key::Enter)
                            || input.consume_key(Modifiers::NONE, Key::Tab)
                        {
                            apply = suggestions.get(h).cloned();
                        }
                    }
                } else if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    focus_to = self.first_chip;
                }
                if input.consume_key(Modifiers::NONE, Key::Escape) {
                    if count > 0 {
                        self.suggest_closed = true;
                        self.highlight = None;
                    } else if !self.filter.query.is_empty() {
                        self.filter.query.clear();
                        self.schedule_search();
                    } else {
                        leave = true;
                    }
                }
            });
        }
        if pop_last_token {
            if let Some((last, _)) = tokens.last() {
                self.remove_token(last.clone());
            }
        }
        if let Some(id) = focus_to {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if leave {
            ctx.memory_mut(|m| m.surrender_focus(search_id));
        }
        let tokens = if pop_last_token {
            self.tokens()
        } else {
            tokens
        };

        let filters_active = tokens.len();
        let mut bar_rect = Rect::NOTHING;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            let narrow = ui.available_width() < 640.;
            let filter_width = if narrow { BAR_HEIGHT } else { 128. };
            let right = filter_width + 10. + BAR_HEIGHT + 10.;
            let bar_width = (ui.available_width() - right).max(220.);
            let stroke = if focused {
                Stroke::new(1.5, p.accent)
            } else {
                Stroke::new(1., p.line)
            };
            let bar = Frame::new()
                .fill(p.surface)
                .stroke(stroke)
                .corner_radius(14)
                .inner_margin(Margin::symmetric(12, 0))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(bar_width - 24., BAR_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_size(Vec2::new(bar_width - 24., BAR_HEIGHT));
                            ui.spacing_mut().item_spacing.x = 6.;
                            let (icon, _) =
                                ui.allocate_exact_size(Vec2::new(24., 24.), Sense::hover());
                            Glyph::Search.paint(
                                ui.painter(),
                                icon.center(),
                                if focused { p.accent } else { p.muted },
                            );
                            ui.add_space(2.);
                            let tail = if self.filter.query.is_empty() {
                                52.
                            } else {
                                86.
                            };
                            let width = (ui.available_width() - tail).max(60.);
                            let hint = if width < 230. {
                                "Suchen"
                            } else if tokens.is_empty() {
                                "Titel, Sender oder Thema suchen"
                            } else {
                                "In dieser Auswahl suchen"
                            };
                            let edit = ui.add(
                                TextEdit::singleline(&mut self.filter.query)
                                    .id(search_id)
                                    .frame(Frame::NONE)
                                    .font(FontId::proportional(15.))
                                    .align(Align2::LEFT_CENTER)
                                    .min_size(Vec2::new(width, BAR_HEIGHT - 8.))
                                    .desired_width(width)
                                    .hint_text(text(hint, 15., p.muted)),
                            );
                            if edit.gained_focus() {
                                self.suggest_closed = false;
                            }
                            if edit.changed() {
                                if !matches!(self.page, Page::Saved | Page::History | Page::Follows)
                                {
                                    self.go(Page::Library);
                                }
                                self.schedule_search();
                                self.highlight = None;
                                self.suggest_closed = false;
                            }
                            if !self.filter.query.is_empty() {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(28.), Sense::click());
                                if response.hovered() {
                                    ui.painter()
                                        .circle_filled(rect.center(), 13., p.surface_hover);
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                Glyph::Close.paint(ui.painter(), rect.center(), p.muted);
                                if response.on_hover_text("Suche leeren").clicked() {
                                    self.filter.query.clear();
                                    self.modified = true;
                                    self.save();
                                    ctx.memory_mut(|m| m.request_focus(search_id));
                                }
                            }
                            let key = if cfg!(target_os = "macos") {
                                "⌘ F"
                            } else {
                                "Strg F"
                            };
                            ui.label(text(key, 12., p.muted));
                        },
                    );
                });
            bar_rect = bar.response.rect;
            if bar.response.interact(Sense::click()).clicked() {
                ctx.memory_mut(|m| m.request_focus(search_id));
            }

            let size = Vec2::new(filter_width, BAR_HEIGHT);
            let filter_hint = if filters_active > 0 {
                format!("Alle Filter anzeigen ({filters_active} aktiv)")
            } else {
                "Alle Filter anzeigen".to_owned()
            };
            let filter_button = if narrow {
                glyph_button_sized(
                    ui,
                    p,
                    Glyph::Filter,
                    &filter_hint,
                    self.filters_open || filters_active > 0,
                    BAR_HEIGHT,
                )
            } else {
                icon_text_button(
                    ui,
                    p,
                    Glyph::Filter,
                    "Filter",
                    self.filters_open || filters_active > 0,
                    size,
                )
                .on_hover_text(filter_hint)
            };
            if filter_button.clicked() {
                self.filters_open = !self.filters_open;
            }
            if self.busy {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(BAR_HEIGHT), Sense::hover());
                egui::Spinner::new()
                    .size(22.)
                    .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(22.)));
            } else if glyph_button_sized(
                ui,
                p,
                Glyph::Refresh,
                "Filmliste aktualisieren",
                false,
                BAR_HEIGHT,
            )
            .clicked()
            {
                self.load_catalog(&ctx, None);
            }
        });

        if !suggestions.is_empty() && bar_rect.is_positive() {
            let area = egui::Area::new(Id::unique("search_suggestions"))
                .order(Order::Foreground)
                .fixed_pos(bar_rect.left_bottom() + Vec2::new(0., 6.))
                .show(&ctx, |ui| {
                    Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1., p.line))
                        .corner_radius(14)
                        .shadow(egui::Shadow {
                            offset: [0, 10],
                            blur: 28,
                            spread: 0,
                            color: Color32::from_black_alpha(110),
                        })
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            let width = bar_rect.width().min(720.) - 16.;
                            ui.set_width(width);
                            ui.spacing_mut().item_spacing.y = 2.;
                            let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
                            let mut section_name = "";
                            for (index, suggestion) in suggestions.iter().enumerate() {
                                if suggestion.section() != section_name {
                                    section_name = suggestion.section();
                                    ui.add_space(if index == 0 { 2. } else { 6. });
                                    ui.horizontal(|ui| {
                                        ui.add_space(10.);
                                        ui.label(text(section_name, 11., p.muted).strong());
                                    });
                                }
                                let response = self.suggestion_row(
                                    ui,
                                    p,
                                    width,
                                    suggestion,
                                    self.highlight == Some(index),
                                );
                                if response.hovered() && moved {
                                    self.highlight = Some(index);
                                }
                                if response.clicked() {
                                    apply = Some(suggestion.clone());
                                }
                            }
                            ui.add_space(6.);
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.add_space(10.);
                                ui.label(text(
                                    "↑ ↓  auswählen    ·    Enter  übernehmen    ·    Esc  schließen",
                                    11.,
                                    p.muted,
                                ));
                            });
                        });
                });
            self.popup_rect = Some(area.response.rect);
        } else {
            self.popup_rect = None;
        }
        if let Some(suggestion) = apply {
            self.apply_suggestion(&ctx, suggestion);
        }

        ui.add_space(8.);
        self.quick_bar(ui, p, &tokens);
        if self.filters_open {
            ui.add_space(8.);
            self.filter_panel(ui, p);
        }
    }

    fn suggestion_row(
        &self,
        ui: &mut Ui,
        p: &Palette,
        width: f32,
        suggestion: &Suggestion,
        highlighted: bool,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 40.), Sense::click());
        let painter = ui.painter();
        if highlighted {
            painter.rect_filled(rect, 9, p.accent_tint);
            painter.rect_filled(
                Rect::from_min_size(rect.left_top() + Vec2::new(0., 8.), Vec2::new(3., 24.)),
                2,
                p.accent,
            );
        } else if response.hovered() {
            painter.rect_filled(rect, 9, p.surface);
        }
        let icon =
            Rect::from_center_size(pos2(rect.left() + 26., rect.center().y), Vec2::splat(28.));
        let (title, detail) = match suggestion {
            Suggestion::Channel(channel) => {
                art::channel_background(painter, icon, channel);
                painter.text(
                    icon.center(),
                    Align2::CENTER_CENTER,
                    channel.chars().take(2).collect::<String>(),
                    FontId::proportional(11.),
                    Color32::WHITE,
                );
                (channel.clone(), "Nach Sender filtern".to_owned())
            }
            Suggestion::Topic(topic, count) => {
                painter.rect_filled(icon, 7, p.surface);
                painter.text(
                    icon.center(),
                    Align2::CENTER_CENTER,
                    "#",
                    FontId::proportional(15.),
                    p.accent,
                );
                (topic.clone(), format!("Thema · {count} Sendungen"))
            }
            Suggestion::Quick(quick) => {
                painter.rect_filled(icon, 7, p.surface);
                Glyph::Filter.paint(painter, icon.center(), p.accent);
                let state = if quick.active(&self.filter) {
                    "Filter entfernen"
                } else {
                    "Filter hinzufügen"
                };
                (quick.label().to_owned(), state.to_owned())
            }
            Suggestion::Preset(index) => {
                painter.rect_filled(icon, 7, p.surface);
                Glyph::Bookmark.paint(painter, icon.center(), p.accent);
                let name = self
                    .profile
                    .presets
                    .get(*index)
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default();
                (name, "Gespeicherte Suche öffnen".to_owned())
            }
            Suggestion::Film(row) => {
                let film = &self.films[self.results[*row]];
                painter.rect_filled(icon, 7, p.surface);
                Glyph::Play.paint(painter, icon.center(), p.accent);
                let minutes = if film.seconds >= 60 {
                    format!(" · {} Min.", film.seconds / 60)
                } else {
                    String::new()
                };
                (film.title.clone(), format!("{}{minutes}", film.channel))
            }
        };
        let right_space = if highlighted { 150. } else { 12. };
        let detail_galley = painter.layout_no_wrap(detail, FontId::proportional(12.), p.muted);
        let title_width = (width - 56. - detail_galley.size().x - right_space - 16.).max(60.);
        let mut job =
            egui::text::LayoutJob::simple_singleline(title, FontId::proportional(14.), p.text);
        job.wrap = egui::text::TextWrapping::truncate_at_width(title_width);
        let galley = painter.layout_job(job);
        painter.galley(
            pos2(rect.left() + 50., rect.center().y - galley.size().y / 2.),
            galley,
            p.text,
        );
        let detail_x = rect.right() - right_space - detail_galley.size().x;
        painter.galley(
            pos2(detail_x, rect.center().y - detail_galley.size().y / 2.),
            detail_galley,
            p.muted,
        );
        if highlighted {
            let hint = Rect::from_min_size(
                pos2(rect.right() - 136., rect.center().y - 11.),
                Vec2::new(124., 22.),
            );
            painter.rect_stroke(hint, 6, Stroke::new(1., p.accent), StrokeKind::Inside);
            painter.text(
                hint.center(),
                Align2::CENTER_CENTER,
                "Enter  übernehmen",
                FontId::proportional(11.),
                p.accent,
            );
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        response
    }

    fn quick_bar(&mut self, ui: &mut Ui, p: &Palette, tokens: &[(Token, String)]) {
        let open = !self.profile.collapsed.contains("quick");
        let mut toggle = false;
        let mut clear = false;
        ui.horizontal(|ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
            if response.hovered() {
                ui.painter().circle_filled(rect.center(), 15., p.surface);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            (if open { Glyph::Down } else { Glyph::Forward }).paint(
                ui.painter(),
                rect.center(),
                p.muted,
            );
            focus_ring(ui, p, &response, 15);
            toggle |= response
                .on_hover_text(if open {
                    "Schnellfilter einklappen"
                } else {
                    "Schnellfilter ausklappen"
                })
                .clicked();
            if open {
                self.quick_row(ui, p);
            } else {
                let mut parts = vec![format!("Sortiert: {}", self.sort.label())];
                if tokens.is_empty() {
                    parts.push("keine Filter".into());
                } else {
                    let names: Vec<_> = tokens.iter().map(|(_, label)| label.as_str()).collect();
                    let mut list = names.iter().take(4).copied().collect::<Vec<_>>().join(", ");
                    if names.len() > 4 {
                        list.push_str(&format!(" und {} weitere", names.len() - 4));
                    }
                    parts.push(list);
                }
                let summary = ui.add(
                    egui::Label::new(text(parts.join("  ·  "), 13., p.muted))
                        .truncate()
                        .sense(Sense::click()),
                );
                if summary.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                toggle |= summary.on_hover_text("Schnellfilter ausklappen").clicked();
                if !tokens.is_empty() && ui.link(text("Alle löschen", 13., p.accent)).clicked() {
                    clear = true;
                }
            }
        });
        if toggle {
            if !self.profile.collapsed.remove("quick") {
                self.profile.collapsed.insert("quick".into());
            }
            self.save();
        }
        if clear {
            let query = std::mem::take(&mut self.filter.query);
            self.filter = Filter {
                query,
                ..Filter::default()
            };
            self.refresh_highlights();
            self.modified = true;
            self.save();
        }
    }

    fn quick_row(&mut self, ui: &mut Ui, p: &Palette) {
        let mut ids = Vec::new();
        let mut sort_changed = false;
        let mut filter_changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8., 6.);
            Frame::new()
                .fill(p.input_well)
                .stroke(Stroke::new(1., p.line))
                .corner_radius(19)
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    for sort in [Sort::Recent, Sort::Title, Sort::Short, Sort::Personal] {
                        let active = self.sort == sort;
                        let response = ui.add(
                            Button::new(
                                text(
                                    sort.label(),
                                    13.,
                                    if active { p.on_accent } else { p.muted },
                                )
                                .strong(),
                            )
                            .fill(if active { p.text } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(16)
                            .min_size(Vec2::new(0., 30.)),
                        );
                        if response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                focus_ring(ui, p, &response, 18);
                        ids.push(response.id);
                        if response.on_hover_text("Sortierung").clicked() && self.sort != sort {
                            self.sort = sort;
                            sort_changed = true;
                        }
                    }
                });
            ui.add_space(4.);
            for quick in Quick::ROW.into_iter().chain(Quick::DURATIONS) {
                let response = chip(ui, p, quick.label(), quick.active(&self.filter));
                ids.push(response.id);
                if response.clicked() {
                    quick.toggle(&mut self.filter);
                    filter_changed = true;
                }
            }
        });
        if sort_changed {
            self.modified = true;
        }
        if filter_changed {
            self.modified = true;
            self.save();
        }
        self.first_chip = ids.first().copied();
        arrow_nav(ui, &ids);
    }

    fn filter_panel(&mut self, ui: &mut Ui, p: &Palette) {
        let mut filter_changed = false;
        let max_height = (ui.available_height() * 0.72).max(200.);
        p.panel_frame(16).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(text("Alle Filter", 18., p.text).family(art::heading()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if glyph_button(ui, p, Glyph::Close, "Filter schließen", false).clicked() {
                        self.filters_open = false;
                    }
                    if action(ui, p, "Alles zurücksetzen", false).clicked() {
                        self.filter = Filter::default();
                        let valid_favs = self.valid_favorite_channels();
                        if !valid_favs.is_empty() && valid_favs.len() < self.channels.len() {
                            self.filter.channels = valid_favs;
                        }
                        self.sort = Sort::Recent;
                        self.refresh_highlights();
                        filter_changed = true;
                    }
                });
            });
            ui.add_space(4.);
            ScrollArea::vertical()
                .id_salt("filter_panel")
                .max_height(max_height)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8., 8.);
                    let tokens = self.tokens();
                    ui.push_id("active_tokens", |ui| {
                        if !tokens.is_empty() {
                            section(ui, p, "Aktiv");
                            let mut remove = None;
                            ui.horizontal_wrapped(|ui| {
                                for (token, label) in &tokens {
                                    if token_chip(ui, p, label) {
                                        remove = Some(token.clone());
                                    }
                                }
                            });
                            if let Some(token) = remove {
                                self.remove_token(token);
                            }
                        }
                    });
                    section(ui, p, "Sender");
                    let mut ids = Vec::new();
                    let mut toggle_channel = None;
                    let mut clear_channels = false;
                    let mut apply_favorites = false;
                    let valid_favs = self.valid_favorite_channels();
                    let favs_active = !valid_favs.is_empty()
                        && self.filter.channels.len() == valid_favs.len()
                        && self.filter.channels.iter().all(|c| {
                            valid_favs.iter().any(|fav| fav.eq_ignore_ascii_case(c))
                        });
                    ui.horizontal_wrapped(|ui| {
                        let all = self.filter.channels.is_empty();
                        let response = chip(ui, p, "Alle Sender", all);
                        ids.push(response.id);
                        if response.clicked() && !all {
                            clear_channels = true;
                        }
                        if !valid_favs.is_empty() {
                            let fav_resp = chip(ui, p, "★ Bevorzugte", favs_active);
                            ids.push(fav_resp.id);
                            if fav_resp
                                .on_hover_text("Bevorzugte Sender aus den Einstellungen auswählen")
                                .clicked()
                                && !favs_active
                            {
                                apply_favorites = true;
                            }
                        }
                        for channel in &self.channels {
                            let response = chip(ui, p, channel, self.channel_active(channel));
                            ids.push(response.id);
                            if response.clicked() {
                                toggle_channel = Some(channel.clone());
                            }
                        }
                    });
                    if clear_channels {
                        self.filter.channels.clear();
                        self.refresh_highlights();
                        filter_changed = true;
                    } else if apply_favorites {
                        self.filter.channels = valid_favs;
                        self.refresh_highlights();
                        filter_changed = true;
                    } else if let Some(ch) = toggle_channel {
                        self.toggle_channel(&ch);
                        self.refresh_highlights();
                        filter_changed = true;
                    }
                    arrow_nav(ui, &ids);

                    section(ui, p, "Dauer");
                    let mut ids = Vec::new();
                    ui.horizontal_wrapped(|ui| {
                        let response = chip(
                            ui,
                            p,
                            "Jede Länge",
                            self.filter.min == 0 && self.filter.max == 0,
                        );
                        ids.push(response.id);
                        if response.clicked() && (self.filter.min != 0 || self.filter.max != 0) {
                            (self.filter.min, self.filter.max) = (0, 0);
                            filter_changed = true;
                        }
                        for quick in Quick::DURATIONS {
                            let response = chip(ui, p, quick.label(), quick.active(&self.filter));
                            ids.push(response.id);
                            if response.clicked() {
                                quick.toggle(&mut self.filter);
                                filter_changed = true;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        ui.label(text("Eigene Dauer", 13., p.muted));
                        filter_changed |= duration_input(
                            ui,
                            p,
                            Id::unique("filter_min_minutes"),
                            "ab",
                            &mut self.min_input,
                            &mut self.filter.min,
                        );
                        ui.add_space(4.);
                        filter_changed |= duration_input(
                            ui,
                            p,
                            Id::unique("filter_max_minutes"),
                            "bis",
                            &mut self.max_input,
                            &mut self.filter.max,
                        );
                    });
                    arrow_nav(ui, &ids);

                    section(ui, p, "Thema");
                    if ui
                        .add(
                            TextEdit::singleline(&mut self.filter.topic)
                                .desired_width(320.)
                                .min_size(Vec2::new(0., 32.))
                                .align(Align2::LEFT_CENTER)
                                .hint_text("z. B. Tatort, Natur, Nachrichten"),
                        )
                        .changed()
                    {
                        filter_changed = true;
                    }

                    section(ui, p, "Status und Format");
                    let mut ids = Vec::new();
                    ui.horizontal_wrapped(|ui| {
                        for quick in Quick::TOGGLES {
                            let response = chip(ui, p, quick.label(), quick.active(&self.filter));
                            ids.push(response.id);
                            if response.clicked() {
                                quick.toggle(&mut self.filter);
                                filter_changed = true;
                            }
                        }
                    });
                    arrow_nav(ui, &ids);

                    section(ui, p, "Barrierefreiheit");
                    let width = ui.available_width();
                    for (name, hide, only) in [
                        (
                            "Hörfassung",
                            &mut self.filter.hide_audio,
                            &mut self.filter.only_audio,
                        ),
                        (
                            "Gebärdensprache",
                            &mut self.filter.hide_sign,
                            &mut self.filter.only_sign,
                        ),
                    ] {
                        let changed = ui
                            .allocate_ui_with_layout(
                                Vec2::new(width, 38.),
                                Layout::left_to_right(Align::Center),
                                |ui| tri_state(ui, p, name, hide, only),
                            )
                            .inner;
                        filter_changed |= changed;
                    }

                    section(ui, p, "Weitere Optionen");
                    let mut ids = Vec::new();
                    ui.horizontal_wrapped(|ui| {
                        for (label, value) in [
                            ("Ohne Länderangabe", &mut self.filter.hide_geo),
                            ("Doppelte ausblenden", &mut self.filter.dedup),
                            ("Regulärer Ausdruck", &mut self.filter.regex),
                        ] {
                            let response = chip(ui, p, label, *value);
                            ids.push(response.id);
                            if response.clicked() {
                                *value = !*value;
                                filter_changed = true;
                            }
                        }
                    });
                    arrow_nav(ui, &ids);

                    section(ui, p, "Diese Suche speichern");
                    ui.horizontal_wrapped(|ui| {
                        let edit = ui.add(
                            TextEdit::singleline(&mut self.preset_name)
                                .id(Id::unique("preset_name"))
                                .desired_width(220.)
                                .min_size(Vec2::new(0., 32.))
                                .align(Align2::LEFT_CENTER)
                                .hint_text("Name, z. B. Doku-Abend"),
                        );
                        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        let can_save = !self.preset_name.trim().is_empty();
                        if ui
                            .add_enabled_ui(can_save, |ui| action(ui, p, "Speichern", true))
                            .inner
                            .clicked()
                            || (enter && can_save)
                        {
                            let name = std::mem::take(&mut self.preset_name).trim().to_owned();
                            let preset = self.filter.clone();
                            self.profile.presets.retain(|(n, _)| n != &name);
                            self.profile.presets.push((name, preset));
                            self.status = format!("Suche „{}“ gespeichert", self.profile.presets.last().map_or("", |(n, _)| n.as_str()));
                            self.save();
                        }
                    });
                });
        });
        if filter_changed {
            self.modified = true;
            self.save();
        }
    }
}

fn duration_input(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    prefix: &str,
    buf: &mut String,
    value: &mut u32,
) -> bool {
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    if !focused {
        let expected = if *value == 0 {
            String::new()
        } else {
            value.to_string()
        };
        if *buf != expected {
            *buf = expected;
        }
    }
    ui.label(text(prefix, 13., p.muted));
    let edit = ui.add(
        TextEdit::singleline(buf)
            .id(id)
            .desired_width(54.)
            .min_size(Vec2::new(54., 30.))
            .align(Align2::RIGHT_CENTER)
            .char_limit(3)
            .hint_text("0"),
    );
    ui.label(text("Min.", 13., p.muted));
    if edit.changed() {
        buf.retain(|c| c.is_ascii_digit());
        let parsed = buf.parse::<u32>().unwrap_or(0).min(999);
        if parsed != *value {
            *value = parsed;
            return true;
        }
    }
    false
}

fn section(ui: &mut Ui, p: &Palette, title: &str) {
    ui.add_space(6.);
    ui.label(text(title, 13., p.muted).strong());
}

/// A removable filter pill. Returns true when removed.
fn token_chip(ui: &mut Ui, p: &Palette, label: &str) -> bool {
    let font = FontId::proportional(13.);
    let galley = ui.painter().layout_no_wrap(label.into(), font, p.on_accent);
    let size = Vec2::new(galley.size().x + 12. + 26., 28.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(rect, 14, p.accent);
    ui.painter().galley(
        pos2(rect.left() + 12., rect.center().y - galley.size().y / 2.),
        galley,
        p.on_accent,
    );
    let close = pos2(rect.right() - 14., rect.center().y);
    if hovered {
        ui.painter()
            .circle_filled(close, 9., Color32::from_black_alpha(50));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let s = Stroke::new(1.8, p.on_accent);
    ui.painter().line_segment(
        [close + Vec2::new(-3.5, -3.5), close + Vec2::new(3.5, 3.5)],
        s,
    );
    ui.painter().line_segment(
        [close + Vec2::new(3.5, -3.5), close + Vec2::new(-3.5, 3.5)],
        s,
    );
    response
        .on_hover_text(format!("„{label}“ entfernen"))
        .clicked()
}

/// "Egal / Nur mit / Ohne" segmented control. Returns true if changed.
fn tri_state(ui: &mut Ui, p: &Palette, name: &str, hide: &mut bool, only: &mut bool) -> bool {
    let mut changed = false;
    ui.allocate_ui_with_layout(
        Vec2::new(128., 30.),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(128.);
            ui.label(text(name, 13., p.text));
        },
    );
    let mut ids = Vec::new();
    Frame::new()
        .fill(p.input_well)
        .stroke(Stroke::new(1., p.line))
        .corner_radius(19)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            for (value, label) in [
                ((false, false), "Egal"),
                ((false, true), "Nur mit"),
                ((true, false), "Ohne"),
            ] {
                let active = (*hide, *only) == value;
                let response = ui.add(
                    Button::new(
                        text(label, 13., if active { p.on_accent } else { p.muted }).strong(),
                    )
                    .fill(if active { p.text } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(16)
                    .min_size(Vec2::new(0., 28.)),
                );
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                focus_ring(ui, p, &response, 18);
                ids.push(response.id);
                if response.clicked() && (*hide, *only) != value {
                    (*hide, *only) = value;
                    changed = true;
                }
            }
        });
    arrow_nav(ui, &ids);
    changed
}

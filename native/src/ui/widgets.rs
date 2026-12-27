//! Reusable UI widgets: buttons, chips, navigation rows, cards, list rows, and metadata formatters.

use crate::{
    art,
    catalog::Film,
    preview,
    ui::{
        icons::Glyph,
        theme::{text, Palette, LIST_ROW},
    },
};
use egui::{
    pos2, Align2, Button, Color32, FontFamily, FontId, Id, Key, Modifiers, Pos2, Rect, Response,
    Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};

pub fn focus_ring(ui: &Ui, p: &Palette, response: &Response, radius: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.),
            radius,
            Stroke::new(2., p.text),
            StrokeKind::Outside,
        );
    }
}

/// Left/right arrows move keyboard focus along a row of chips.
pub fn arrow_nav(ui: &Ui, ids: &[Id]) {
    let Some(position) = ids.iter().position(|id| ui.memory(|m| m.has_focus(*id))) else {
        return;
    };
    let next = ui.input_mut(|input| {
        if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
            Some((position + 1).min(ids.len() - 1))
        } else if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
            Some(position.saturating_sub(1))
        } else {
            None
        }
    });
    if let Some(next) = next {
        ui.memory_mut(|m| m.request_focus(ids[next]));
    }
}

/// A rounded pill used for every filter.
pub fn chip(ui: &mut Ui, p: &Palette, label_text: &str, active: bool) -> Response {
    let response = ui.add(
        Button::new(text(label_text, 13., if active { p.on_accent } else { p.text }).strong())
            .fill(if active { p.accent } else { p.surface })
            .stroke(Stroke::new(1., if active { p.accent } else { p.line }))
            .corner_radius(16)
            .min_size(Vec2::new(0., 32.)),
    );
    if ui.is_enabled() && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &response, 18);
    response
}

pub fn action(ui: &mut Ui, p: &Palette, s: impl Into<String>, primary: bool) -> Response {
    let response = ui.add(
        Button::new(text(s, 13., if primary { p.on_accent } else { p.text }).strong())
            .fill(if primary { p.accent } else { p.surface })
            .stroke(Stroke::new(1., if primary { p.accent } else { p.line }))
            .corner_radius(8),
    );
    if ui.is_enabled() && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &response, 10);
    response
}

/// A labelled button with an icon, sized to its text.
pub fn icon_action(
    ui: &mut Ui,
    p: &Palette,
    glyph: Glyph,
    label_text: &str,
    primary: bool,
    active: bool,
) -> Response {
    let font = FontId::proportional(14.);
    let text_width = ui
        .painter()
        .layout_no_wrap(label_text.into(), font.clone(), p.text)
        .size()
        .x;
    let size = Vec2::new(text_width + 58., 40.);
    let (fill, stroke, color) = if primary {
        (p.accent, p.accent, p.on_accent)
    } else if active {
        (p.accent_tint, p.accent, p.accent)
    } else {
        (p.surface, p.line, p.text)
    };
    let response = ui.add(
        Button::new(())
            .min_size(size)
            .fill(fill)
            .stroke(Stroke::new(1., stroke))
            .corner_radius(10),
    );
    let enabled = ui.is_enabled();
    // egui already applies disabled_alpha to the widget; avoid double-fading the foreground text.
    let fg = if enabled {
        color
    } else {
        color.gamma_multiply(0.85)
    };
    let rect = response.rect;
    let left = rect.center().x - (text_width + 28.) / 2.;
    glyph.paint(ui.painter(), pos2(left + 10., rect.center().y), fg);
    ui.painter().text(
        pos2(left + 28., rect.center().y),
        Align2::LEFT_CENTER,
        label_text,
        font,
        fg,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label_text));
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &response, 12);
    response
}

/// A button with a drawn icon and a text label of fixed `size`.
pub fn icon_text_button(
    ui: &mut Ui,
    p: &Palette,
    glyph: Glyph,
    label_text: &str,
    active: bool,
    size: Vec2,
) -> Response {
    let response = ui.add(
        Button::new(())
            .min_size(size)
            .fill(if active { p.accent_tint } else { p.surface })
            .stroke(Stroke::new(1., if active { p.accent } else { p.line }))
            .corner_radius(10),
    );
    let color = if active { p.accent } else { p.text };
    let enabled = ui.is_enabled();
    let color = if enabled {
        color
    } else {
        color.gamma_multiply(0.85)
    };
    let rect = response.rect;
    let content = 20.
        + 8.
        + ui.fonts_mut(|f| {
            f.layout_no_wrap(label_text.into(), FontId::proportional(14.), color)
                .size()
                .x
        });
    let left = (rect.center().x - content / 2.).max(rect.left() + 10.);
    glyph.paint(ui.painter(), pos2(left + 10., rect.center().y), color);
    ui.painter().text(
        pos2(left + 28., rect.center().y),
        Align2::LEFT_CENTER,
        label_text,
        FontId::proportional(14.),
        color,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label_text));
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &response, 12);
    response
}

pub fn glyph_button(ui: &mut Ui, p: &Palette, glyph: Glyph, title: &str, active: bool) -> Response {
    glyph_button_sized(ui, p, glyph, title, active, 40.)
}

pub fn glyph_button_sized(
    ui: &mut Ui,
    p: &Palette,
    glyph: Glyph,
    title: &str,
    active: bool,
    size: f32,
) -> Response {
    let response = ui.add(
        Button::new(())
            .min_size(Vec2::splat(size))
            .fill(if active { p.accent_tint } else { p.surface })
            .stroke(Stroke::new(1., if active { p.accent } else { p.line }))
            .corner_radius(10),
    );
    if ui.is_enabled() && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &response, 12);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title));
    glyph.paint(
        ui.painter(),
        response.rect.center(),
        if active { p.accent } else { p.text },
    );
    response.on_hover_text(title)
}

/// A quiet round icon button; the label is in the tooltip.
pub fn round_icon(
    ui: &mut Ui,
    p: &Palette,
    glyph: Glyph,
    title: &str,
    active: bool,
    filled: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.), Sense::click());
    let enabled = ui.is_enabled();
    let painter = ui.painter();
    let hovered = enabled && response.hovered();
    let fill = if active {
        p.accent_tint
    } else if hovered {
        p.surface_hover
    } else if filled {
        p.surface
    } else {
        Color32::TRANSPARENT
    };
    painter.circle_filled(rect.center(), 20., fill);
    if active {
        painter.circle_stroke(rect.center(), 19.5, Stroke::new(1., p.accent));
    }
    let color = if active { p.accent } else { p.text };
    glyph.paint(
        painter,
        rect.center(),
        if enabled {
            color
        } else {
            color.gamma_multiply(0.3)
        },
    );
    if response.has_focus() {
        painter.circle_stroke(rect.center(), 21.5, Stroke::new(2., p.text));
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, title));
    response.on_hover_text(title)
}

/// One row of the left navigation: fixed height, icon and label, optional right-hand pill badge.
pub fn nav_row(ui: &mut Ui, p: &Palette, glyph: Glyph, label_text: &str, active: bool) -> Response {
    nav_row_with_badge(ui, p, glyph, label_text, None, false, active)
}

pub fn nav_row_with_badge(
    ui: &mut Ui,
    p: &Palette,
    glyph: Glyph,
    label_text: &str,
    badge: Option<&str>,
    badge_accent: bool,
    active: bool,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.), Sense::click());
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 8, p.accent_tint);
    } else if response.hovered() {
        painter.rect_filled(rect, 8, p.surface);
    }
    let color = if active {
        p.accent
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    glyph.paint(painter, pos2(rect.left() + 20., rect.center().y), color);
    let badge_reserve = if let Some(b) = badge {
        let bgal = painter.layout_no_wrap(
            b.to_owned(),
            FontId::new(10.5, art::heading()),
            if badge_accent { p.on_accent } else { p.muted },
        );
        let bw = (bgal.size().x + 12.).max(22.);
        let brect = Rect::from_center_size(
            pos2(rect.right() - 8. - bw / 2., rect.center().y),
            Vec2::new(bw, 18.),
        );
        painter.rect_filled(
            brect,
            9,
            if badge_accent { p.accent } else { p.surface_hover },
        );
        painter.galley(
            brect.center() - bgal.size() / 2.,
            bgal,
            if badge_accent { p.on_accent } else { p.muted },
        );
        bw + 14.
    } else {
        8.
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        label_text.to_owned(),
        FontId::proportional(14.),
        if active { p.accent } else { p.text },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 44. - badge_reserve).max(10.));
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(rect.left() + 42., rect.center().y - galley.size().y / 2.),
        galley,
        p.text,
    );
    if response.has_focus() {
        painter.rect_stroke(rect, 8, Stroke::new(1.5, p.accent), StrokeKind::Inside);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label_text));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Clickable collapsible section header in the left navigation sidebar.
pub fn nav_section_toggle(ui: &mut Ui, p: &Palette, title: &str, open: bool) -> Response {
    ui.add_space(10.);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.), Sense::click_and_drag());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 6, p.surface.gamma_multiply(0.6));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        // Grip dots: the section can be dragged to another position.
        for row in 0..3 {
            for col in 0..2 {
                ui.painter().circle_filled(
                    pos2(rect.right() - 30. + col as f32 * 4., rect.center().y - 4. + row as f32 * 4.),
                    1.2,
                    p.muted,
                );
            }
        }
    }
    let col = if hovered { p.text } else { p.muted };
    ui.painter().text(
        pos2(rect.left() + 8., rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(11., art::heading()),
        col,
    );
    let chev_center = pos2(rect.right() - 12., rect.center().y);
    let stroke = Stroke::new(1.4, col.gamma_multiply(0.8));
    if open {
        ui.painter().line_segment(
            [chev_center + Vec2::new(-3.5, -1.5), chev_center + Vec2::new(0., 2.)],
            stroke,
        );
        ui.painter().line_segment(
            [chev_center + Vec2::new(0., 2.), chev_center + Vec2::new(3.5, -1.5)],
            stroke,
        );
    } else {
        ui.painter().line_segment(
            [chev_center + Vec2::new(-1.5, -3.5), chev_center + Vec2::new(2., 0.)],
            stroke,
        );
        ui.painter().line_segment(
            [chev_center + Vec2::new(2., 0.), chev_center + Vec2::new(-1.5, 3.5)],
            stroke,
        );
    }
    response.on_hover_text(if open {
        format!("Bereich „{title}“ zuklappen · ziehen oder Rechtsklick zum Verschieben")
    } else {
        format!("Bereich „{title}“ aufklappen · ziehen oder Rechtsklick zum Verschieben")
    })
}

/// 716802 -> "716 802"
pub fn group_digits(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

pub fn download_label(name: &str, size: &str) -> String {
    match size.trim().parse::<f64>() {
        Ok(mb) if mb.is_finite() && mb >= 1000. => {
            format!("{name} · {:.1} GB", mb / 1000.).replace('.', ",")
        }
        Ok(mb) if mb.is_finite() && mb > 0. => format!("{name} · {mb} MB"),
        _ => name.to_owned(),
    }
}

pub fn program_metadata(film: &Film) -> String {
    let mut fields = vec![film.channel.to_string(), film.date.clone()];
    if film.seconds > 0 {
        fields.push(if film.seconds < 60 {
            format!("{} Sek.", film.seconds)
        } else {
            format!("{} Min.", film.seconds / 60)
        });
    }
    for (available, name) in [
        (film.live(), "Live"),
        (film.has_hd(), "HD"),
        (film.has_subtitles(), "UT"),
        (film.audio_description(), "Hörfassung"),
        (film.sign_language(), "Gebärdensprache"),
    ] {
        if available {
            fields.push(name.into());
        }
    }
    fields.retain(|field| !field.is_empty());
    fields.join("  ·  ")
}

pub fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(700));
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

pub fn program_text(
    ui: &mut Ui,
    value: &str,
    size: f32,
    color: Color32,
    rows: usize,
    family: FontFamily,
) {
    if value.is_empty() {
        return;
    }
    let plain = collapse_whitespace(value);
    let mut job = egui::text::LayoutJob::simple(
        plain.clone(),
        FontId::new(size, family),
        color,
        ui.available_width().max(1.),
    );
    job.wrap.max_rows = rows;
    let elided = ui.painter().layout_job(job.clone()).elided;
    let response = ui.add(egui::Label::new(job).show_tooltip_when_elided(false));
    if elided {
        let tooltip_color = ui.visuals().text_color();
        response.on_hover_ui(|ui| {
            ui.set_max_width(420.);
            ui.label(text(&plain, 13., tooltip_color));
        });
    }
}

/// Percent-encode a search term for a web address.
fn encode(term: &str) -> String {
    term.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Searches on well-known film and knowledge sites (no account or key needed).
pub fn more_links(film: &Film) -> Vec<(&'static str, String)> {
    let title = film
        .title
        .split(['|', '('])
        .next()
        .unwrap_or(&film.title)
        .trim()
        .to_owned();
    let series = (!film.topic.is_empty() && film.topic.as_ref() != film.title)
        .then(|| film.topic.to_string());
    let main = series.clone().unwrap_or_else(|| title.clone());
    let mut links = vec![
        (
            "Wikipedia",
            format!(
                "https://de.wikipedia.org/w/index.php?search={}",
                encode(&title)
            ),
        ),
        (
            "IMDb (Besetzung, Bewertung)",
            format!("https://www.imdb.com/find/?q={}", encode(&title)),
        ),
        (
            "TMDB (deutsche Film- und Seriendaten)",
            format!(
                "https://www.themoviedb.org/search?language=de-DE&query={}",
                encode(&title)
            ),
        ),
        (
            "Filmstarts (Kritiken)",
            format!("https://www.filmstarts.de/suche/?q={}", encode(&title)),
        ),
    ];
    if series.is_some() {
        links.push((
            "fernsehserien.de (Staffeln, Folgen)",
            format!("https://www.fernsehserien.de/suche/{}", encode(&main)),
        ));
    }
    links.push((
        "Rotten Tomatoes",
        format!(
            "https://www.rottentomatoes.com/search?search={}",
            encode(&title)
        ),
    ));
    links
}

pub fn card_image_height(width: f32) -> f32 {
    (width * 9. / 16.).clamp(75., 150.)
}

pub fn card_height(width: f32) -> f32 {
    card_image_height(width) + 63.
}

fn card_play_center(rect: Rect, width: f32) -> Pos2 {
    pos2(
        rect.left() + width - 24.,
        rect.top() + card_image_height(width) - 22.,
    )
}

fn card_close_center(rect: Rect, width: f32) -> Pos2 {
    pos2(rect.left() + width - 18., rect.top() + 18.)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CardAction {
    None,
    Open,
    Play,
    Download,
    Bookmark,
    Remove,
}

fn hover_card(ui: &mut Ui, p: &Palette, film: &Film) {
    ui.set_max_width(360.);
    ui.spacing_mut().item_spacing.y = 6.;
    program_text(ui, &film.title, 17., p.text, 2, art::heading());
    let mut facts = vec![film.channel.to_string()];
    if !film.topic.is_empty() && film.topic.as_ref() != film.title {
        facts.push(film.topic.to_string());
    }
    facts.push(film.date.clone());
    if film.seconds >= 60 {
        facts.push(format!("{} Min.", film.seconds / 60));
    }
    for (available, tag) in [(film.has_hd(), "HD"), (film.has_subtitles(), "UT")] {
        if available {
            facts.push(tag.into());
        }
    }
    facts.retain(|fact| !fact.is_empty());
    ui.label(text(facts.join("  ·  "), 12., p.muted));
    let description = collapse_whitespace(&film.description);
    let mut short: String = description.chars().take(650).collect();
    if description.chars().count() > 650 {
        short.push_str(" …");
    }
    program_text(ui, &short, 13., p.text, 12, FontFamily::Proportional);
    ui.label(text(
        "Klicken für Details  ·  ▶ Abspielen  ·  Download-Symbol speichert lokal",
        11.,
        p.muted,
    ));
}

#[allow(clippy::too_many_arguments)]
pub fn card(
    ui: &mut Ui,
    p: &Palette,
    film: &Film,
    width: f32,
    preview: Option<&TextureHandle>,
    saved: bool,
    progress: Option<f32>,
    remove_hint: &str,
    force_hover: bool,
) -> CardAction {
    let height = card_height(width);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("{} — {}", film.title, film.channel),
        )
    });

    let painter = ui.painter().with_clip_rect(rect);
    let image = Rect::from_min_size(rect.min, Vec2::new(width, height - 63.));
    painter.rect_filled(
        rect,
        6,
        if response.hovered() {
            p.surface
        } else {
            p.panel
        },
    );
    if let Some(texture) = preview {
        preview::paint(&painter, image, texture);
    } else {
        art::channel_cover(&painter, image, &film.channel, &film.topic);
    }

    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered() || response.has_focus() || force_hover,
        0.15,
    );
    let close_center = card_close_center(rect, width);
    let bookmark_center = close_center + Vec2::new(-28., 0.);
    let play_center = card_play_center(rect, width);
    let download_center = play_center + Vec2::new(-34., 0.);
    let over_close = response
        .hover_pos()
        .is_some_and(|pos| pos.distance(close_center) < 14.);
    let over_bookmark = response
        .hover_pos()
        .is_some_and(|pos| pos.distance(bookmark_center) < 14.);
    let over_download = response
        .hover_pos()
        .is_some_and(|pos| pos.distance(download_center) < 15.);
    let over_play = response
        .hover_pos()
        .is_some_and(|pos| pos.distance(play_center) < 18.);

    if hover > 0. {
        painter.rect_filled(image, 0, Color32::from_black_alpha((190. * hover) as u8));
        let text_color = Color32::from_white_alpha((235. * hover) as u8);
        let mut lines = Vec::new();
        if !film.topic.is_empty() && film.topic.as_ref() != film.title {
            lines.push(film.topic.as_ref());
        }
        if !film.date.is_empty() {
            lines.push(film.date.as_str());
        }
        let mut job = egui::text::LayoutJob::default();
        job.append(
            &lines.join("  ·  "),
            0.,
            egui::TextFormat::simple(
                FontId::proportional(11.),
                Color32::from_white_alpha((170. * hover) as u8),
            ),
        );
        job.wrap.max_width = (width - 96.).max(20.);
        job.wrap.max_rows = 1;
        let galley = painter.layout_job(job);
        painter.galley(
            pos2(image.left() + 10., image.bottom() - 10. - galley.size().y),
            galley,
            text_color,
        );
        painter.circle_filled(
            close_center,
            11.,
            Color32::from_black_alpha(if over_close { 230 } else { 150 }).gamma_multiply(hover),
        );
        let x = Stroke::new(1.8, Color32::WHITE.gamma_multiply(hover));
        painter.line_segment(
            [
                close_center + Vec2::new(-4., -4.),
                close_center + Vec2::new(4., 4.),
            ],
            x,
        );
        painter.line_segment(
            [
                close_center + Vec2::new(4., -4.),
                close_center + Vec2::new(-4., 4.),
            ],
            x,
        );
        if over_close {
            response.clone().on_hover_text(remove_hint);
        }
        // Interactive bookmark (+ / ✓) button on EVERY card (Mediathek & Internet Archive).
        if !saved {
            painter.circle_filled(
                bookmark_center,
                if over_bookmark { 12. } else { 11. },
                if over_bookmark {
                    p.accent.gamma_multiply(hover)
                } else {
                    Color32::from_black_alpha(155).gamma_multiply(hover)
                },
            );
            let plus = Stroke::new(
                1.8,
                if over_bookmark {
                    p.on_accent.gamma_multiply(hover)
                } else {
                    Color32::WHITE.gamma_multiply(hover)
                },
            );
            painter.line_segment(
                [
                    bookmark_center + Vec2::new(-4.2, 0.),
                    bookmark_center + Vec2::new(4.2, 0.),
                ],
                plus,
            );
            painter.line_segment(
                [
                    bookmark_center + Vec2::new(0., -4.2),
                    bookmark_center + Vec2::new(0., 4.2),
                ],
                plus,
            );
            if over_bookmark {
                response.clone().on_hover_text("Merken");
            }
        }
        painter.circle_filled(
            download_center,
            if over_download { 15. } else { 13.5 },
            if over_download {
                p.accent.gamma_multiply(hover)
            } else {
                Color32::from_black_alpha(185).gamma_multiply(hover)
            },
        );
        Glyph::Download.paint(
            &painter,
            download_center,
            if over_download {
                p.on_accent.gamma_multiply(hover)
            } else {
                Color32::WHITE.gamma_multiply(hover)
            },
        );
        if over_download {
            response.clone().on_hover_text("Herunterladen");
        }
        painter.circle_filled(
            play_center,
            if over_play { 16. } else { 14. },
            p.accent.gamma_multiply(hover),
        );
        Glyph::Play.paint(
            &painter,
            play_center + Vec2::new(1., 0.),
            p.on_accent.gamma_multiply(hover),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    // Always paint the channel/category badge pill so cards with or without thumbnails look uniform.
    art::channel_badge(&painter, image.min + Vec2::new(8., 8.), &film.channel, 20.);
    if saved {
        let idle_pos = image.right_top() + Vec2::new(-14., 14.);
        let marker = pos2(
            egui::lerp(idle_pos.x..=bookmark_center.x, hover),
            egui::lerp(idle_pos.y..=bookmark_center.y, hover),
        );
        let radius = if over_bookmark && hover > 0.2 { 12. } else { 11. };
        painter.circle_filled(marker, radius, p.accent);
        Glyph::Check.paint(&painter, marker, p.on_accent);
        if over_bookmark && hover > 0.2 {
            response
                .clone()
                .on_hover_text("Gemerkt · von der Merkliste entfernen");
        }
    } else if progress == Some(1.) && hover < 0.8 {
        let idle_pos = image.right_top() + Vec2::new(-14., 14.);
        let alpha = 1. - hover;
        painter.circle_filled(idle_pos, 10., p.image_base.gamma_multiply(alpha));
        painter.text(
            idle_pos,
            Align2::CENTER_CENTER,
            "✓",
            FontId::proportional(12.),
            p.accent_dark.gamma_multiply(alpha),
        );
    }
    if let Some(fraction) = progress.filter(|&fraction| fraction < 1.) {
        let track = Rect::from_min_size(
            image.left_bottom() - Vec2::new(0., 4.),
            Vec2::new(width, 4.),
        );
        painter.rect_filled(track, 0, Color32::from_black_alpha(180));
        painter.rect_filled(
            Rect::from_min_size(track.min, Vec2::new(width * fraction, track.height())),
            0,
            p.accent,
        );
    }

    let mut title = egui::text::LayoutJob::simple(
        film.title.clone(),
        FontId::new(15., art::heading()),
        p.text,
        (width - 20.).max(12.),
    );
    title.wrap.max_rows = 2;
    let title_clip = Rect::from_min_max(
        image.left_bottom() + Vec2::new(10., 5.),
        rect.right_bottom() - Vec2::new(9., 18.),
    );
    painter
        .with_clip_rect(title_clip)
        .galley(title_clip.min, painter.layout_job(title), p.text);

    let mut meta = Vec::new();
    if film.seconds > 0 {
        meta.push(format!("{} Min.", film.seconds / 60));
    }
    if film.has_hd() {
        meta.push("HD".into());
    }
    if film.has_subtitles() {
        meta.push("UT".into());
    }
    if film.live() {
        meta.push("LIVE".into());
    }
    painter.text(
        rect.left_bottom() + Vec2::new(10., -7.),
        Align2::LEFT_BOTTOM,
        meta.join("  ·  "),
        FontId::proportional(11.),
        p.muted,
    );
    painter.rect_stroke(
        rect,
        6,
        if response.hovered() || response.has_focus() {
            Stroke::new(2., p.accent)
        } else {
            Stroke::new(1., p.line)
        },
        StrokeKind::Inside,
    );

    let mut result = CardAction::None;
    if response.clicked() {
        if response
            .interact_pointer_pos()
            .is_some_and(|pos| pos.distance(close_center) < 14.)
        {
            result = CardAction::Remove;
        } else if response
            .interact_pointer_pos()
            .is_some_and(|pos| pos.distance(bookmark_center) < 14.)
        {
            result = CardAction::Bookmark;
        } else if response
            .interact_pointer_pos()
            .is_some_and(|pos| pos.distance(download_center) < 15.)
        {
            result = CardAction::Download;
        } else if response
            .interact_pointer_pos()
            .is_some_and(|pos| pos.distance(play_center) < 18.)
        {
            result = CardAction::Play;
        } else {
            result = CardAction::Open;
        }
    } else if response.has_focus() {
        ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::Space) {
                result = CardAction::Play;
            } else if input.consume_key(Modifiers::NONE, Key::Delete)
                || input.consume_key(Modifiers::NONE, Key::Backspace)
            {
                result = CardAction::Remove;
            }
        });
    }

    // Context menu gives keyboard/mouse users an accessible way to play, bookmark, download or hide.
    response.context_menu(|ui| {
        if ui.button("Details öffnen").clicked() {
            result = CardAction::Open;
            ui.close();
        }
        if ui.button("Direkt abspielen").clicked() {
            result = CardAction::Play;
            ui.close();
        }
        if ui
            .button(if saved {
                "Von der Merkliste entfernen"
            } else {
                "Merken"
            })
            .clicked()
        {
            result = CardAction::Bookmark;
            ui.close();
        }
        if ui.button("Herunterladen").clicked() {
            result = CardAction::Download;
            ui.close();
        }
        if ui.button(remove_hint).clicked() {
            result = CardAction::Remove;
            ui.close();
        }
    });

    if over_play && film.description.is_empty() {
        response.on_hover_text("Direkt abspielen");
    } else if !film.description.is_empty() && !over_close && !over_bookmark && !over_download {
        response.on_hover_ui(|ui| hover_card(ui, p, film));
    }

    result
}

pub fn list_row(
    ui: &mut Ui,
    p: &Palette,
    film: &Film,
    width: f32,
    preview: Option<&TextureHandle>,
    saved: bool,
    progress: Option<f32>,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, LIST_ROW - 6.), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("{} — {}", film.title, film.channel),
        )
    });
    let painter = ui.painter().with_clip_rect(rect);
    let hovered = response.hovered();
    if hovered || response.has_focus() {
        painter.rect_filled(rect, 8, p.surface);
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    let thumb = Rect::from_min_size(
        rect.min + Vec2::new(6., 6.),
        Vec2::new((rect.height() - 12.) * 16. / 9., rect.height() - 12.),
    );
    if let Some(texture) = preview {
        preview::paint(&painter.with_clip_rect(thumb), thumb, texture);
    } else {
        art::channel_cover(&painter, thumb, &film.channel, "");
    }
    if let Some(fraction) = progress.filter(|f| *f < 1.) {
        let track = Rect::from_min_size(
            thumb.left_bottom() - Vec2::new(0., 3.),
            Vec2::new(thumb.width(), 3.),
        );
        painter.rect_filled(track, 0, Color32::from_black_alpha(180));
        painter.rect_filled(
            Rect::from_min_size(track.min, Vec2::new(track.width() * fraction, 3.)),
            0,
            p.accent,
        );
    }
    let wide = width > 720.;
    let right_columns = if wide { 250. } else { 90. };
    let text_left = thumb.right() + 14.;
    let badge = art::channel_badge(
        &painter,
        pos2(text_left, rect.top() + 11.),
        &film.channel,
        18.,
    );
    let text_width = (rect.right() - right_columns - text_left - 16.).max(40.);
    let mut title = egui::text::LayoutJob::simple_singleline(
        film.title.clone(),
        FontId::new(15., art::heading()),
        p.text,
    );
    title.wrap =
        egui::text::TextWrapping::truncate_at_width((text_width - badge.width() - 10.).max(20.));
    let galley = painter.layout_job(title);
    painter.galley(
        pos2(badge.right() + 10., badge.center().y - galley.size().y / 2.),
        galley,
        p.text,
    );
    let mut second = Vec::new();
    if !film.topic.is_empty() && film.topic.as_ref() != film.title {
        second.push(film.topic.to_string());
    }
    if !film.description.is_empty() {
        second.push(collapse_whitespace(&film.description));
    }
    let mut sub = egui::text::LayoutJob::simple_singleline(
        second.join("  ·  "),
        FontId::proportional(12.),
        p.muted,
    );
    sub.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
    let galley = painter.layout_job(sub);
    painter.galley(
        pos2(text_left, rect.bottom() - 13. - galley.size().y),
        galley,
        p.muted,
    );
    let y = rect.center().y;
    let minutes = if film.seconds >= 60 {
        format!("{} Min.", film.seconds / 60)
    } else {
        String::new()
    };
    painter.text(
        pos2(rect.right() - 16., y),
        Align2::RIGHT_CENTER,
        &minutes,
        FontId::proportional(13.),
        p.muted,
    );
    if wide {
        painter.text(
            pos2(rect.right() - 92., y),
            Align2::RIGHT_CENTER,
            &film.date,
            FontId::proportional(13.),
            p.muted,
        );
        let mut x = rect.right() - 186.;
        for (available, tag) in [
            (film.has_subtitles(), "UT"),
            (film.has_hd(), "HD"),
            (film.live(), "LIVE"),
        ] {
            if available {
                let galley = painter.layout_no_wrap(tag.into(), FontId::proportional(10.), p.muted);
                let tag_rect = Rect::from_min_size(
                    pos2(x - galley.size().x - 10., y - 9.),
                    Vec2::new(galley.size().x + 10., 18.),
                );
                painter.rect_stroke(tag_rect, 4, Stroke::new(1., p.line), StrokeKind::Inside);
                painter.galley(tag_rect.center() - galley.size() / 2., galley, p.muted);
                x = tag_rect.left() - 6.;
            }
        }
    }
    if saved {
        Glyph::Bookmark.paint(
            &painter,
            pos2(rect.right() - right_columns - 4., y),
            p.accent,
        );
    }
    if film.description.is_empty() {
        response
    } else {
        response.on_hover_text(film.description.chars().take(400).collect::<String>())
    }
}

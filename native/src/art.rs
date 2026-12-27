use egui::{
    pos2, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Mesh, Painter, Rect,
};
use std::sync::Arc;

pub fn rgb(n: u32) -> Color32 {
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

pub fn heading() -> FontFamily {
    FontFamily::Name("Heading".into())
}

pub fn load_heading_font(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let mut family = fonts.families[&FontFamily::Proportional].clone();
    let bold = [
        "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf",
        "C:/Windows/Fonts/arialbd.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
    ]
    .iter()
    .find_map(|path| std::fs::read(path).ok());

    if let Some(bytes) = bold {
        fonts
            .font_data
            .insert("System Bold".into(), Arc::new(FontData::from_owned(bytes)));
        family.insert(0, "System Bold".into());
    }
    fonts.families.insert(heading(), family);
    // Body text: a clean UI face that renders crisply at small sizes.
    let body = [
        "/System/Library/Fonts/HelveticaNeue.ttc",
        "/System/Library/Fonts/Supplemental/Trebuchet MS.ttf",
        "C:/Windows/Fonts/segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]
    .iter()
    .find_map(|path| std::fs::read(path).ok());
    if let Some(bytes) = body {
        fonts
            .font_data
            .insert("Body".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "Body".into());
    }
    // Symbols such as the command key and arrows.
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Apple Symbols.ttf") {
        fonts
            .font_data
            .insert("Symbols".into(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, heading()] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("Symbols".into());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn shade(painter: &Painter, rect: Rect, horizontal: bool, stops: &[(f32, Color32)]) {
    let mut mesh = Mesh::default();
    for &(offset, color) in stops {
        if horizontal {
            let x = rect.left() + rect.width() * offset;
            mesh.colored_vertex(pos2(x, rect.top()), color);
            mesh.colored_vertex(pos2(x, rect.bottom()), color);
        } else {
            let y = rect.top() + rect.height() * offset;
            mesh.colored_vertex(pos2(rect.left(), y), color);
            mesh.colored_vertex(pos2(rect.right(), y), color);
        }
    }
    for i in (0..(stops.len().saturating_sub(1) as u32 * 2)).step_by(2) {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 2, i + 1, i + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
}

pub fn channel_background(painter: &Painter, rect: Rect, channel: &str) {
    let hash = channel.bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(usize::from(byte))
    });
    let colors = [
        (0x1c4140, 0x32625e),
        (0x29364b, 0x455e78),
        (0x3f3031, 0x714b43),
        (0x343047, 0x534668),
    ];
    let (base, highlight) = colors[hash % colors.len()];
    let painter = painter.with_clip_rect(rect);
    shade(
        &painter,
        rect,
        true,
        &[(0., rgb(base)), (1., rgb(highlight))],
    );
    let center = pos2(rect.right() - rect.height() * 0.1, rect.bottom() + 5.);
    for scale in [0.95, 0.73, 0.51] {
        painter.circle_stroke(
            center,
            rect.height() * scale,
            egui::Stroke::new(1., Color32::from_white_alpha(37)),
        );
    }
}

pub fn channel_cover(painter: &Painter, rect: Rect, channel: &str, topic: &str) {
    channel_background(painter, rect, channel);
    // YouTube titles: the YouTube channel name is the useful headline, the platform the small line.
    let (channel, topic) = if channel == "YouTube" && !topic.is_empty() {
        (topic, channel)
    } else {
        (channel, topic)
    };
    let painter = painter.with_clip_rect(rect);
    let max_w = (rect.width() - 24.).max(20.);
    // Step down font size for longer collection/channel names so text never clips mid-letter.
    let mut chosen_size = 24.;
    for size in [24., 19., 16., 14.] {
        chosen_size = size;
        let measured = painter
            .layout_no_wrap(channel.to_owned(), FontId::new(size, heading()), rgb(0xf3f5f4))
            .size()
            .x;
        if measured <= max_w {
            break;
        }
    }
    let mut title_job = egui::text::LayoutJob::simple_singleline(
        channel.to_owned(),
        FontId::new(chosen_size, heading()),
        rgb(0xf3f5f4),
    );
    title_job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
    let title_galley = painter.layout_job(title_job);
    let title_y = (rect.center().y - title_galley.size().y / 2. + 4.).max(rect.top() + 32.);
    painter.galley(
        pos2(rect.left() + 12., title_y),
        title_galley.clone(),
        rgb(0xf3f5f4),
    );
    let mut topic_job = egui::text::LayoutJob::simple_singleline(
        topic.to_owned(),
        FontId::proportional(12.),
        rgb(0xd9e6e5),
    );
    topic_job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
    painter.galley(
        pos2(rect.left() + 12., title_y + title_galley.size().y + 3.),
        painter.layout_job(topic_job),
        rgb(0xd9e6e5),
    );
}

/// A colour that stands for a broadcaster. These are neutral tiles in each
/// channel's familiar colour family, not the broadcasters' logos.
pub fn channel_color(channel: &str) -> Color32 {
    let name = channel.to_lowercase();
    let known = [
        ("zdf", 0xd8641e),
        ("3sat", 0x2b5f8f),
        ("ard", 0x1f4e8c),
        ("das erste", 0x1f4e8c),
        ("arte", 0xd9452b),
        ("kika", 0x4f9a2c),
        ("srf", 0xb3122b),
        ("orf", 0xc0172d),
        ("br", 0x1d6fb8),
        ("wdr", 0x0b5fa5),
        ("ndr", 0x153f7a),
        ("mdr", 0x1b5aa3),
        ("swr", 0x2d4e9e),
        ("hr", 0x1a62a6),
        ("rbb", 0xc4262e),
        ("sr", 0x2a6db0),
        ("phoenix", 0x2b7fb8),
        ("dw", 0x0d4f8b),
        ("funk", 0xe08a1e),
        ("radio bremen", 0x2b9a6a),
        ("ard-alpha", 0x3c7fb3),
        ("tagesschau", 0x14365f),
    ];
    if let Some((_, color)) = known
        .iter()
        .filter(|(key, _)| {
            name == *key
                || name.starts_with(&format!("{key}."))
                || name.starts_with(&format!("{key}-"))
                || name.starts_with(&format!("{key} "))
        })
        .max_by_key(|(key, _)| key.len())
    {
        return rgb(*color);
    }
    let hash = channel.bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(usize::from(byte))
    });
    let palette = [0x5b4b8a, 0x2f6f6a, 0x8a4b5b, 0x4b6a8a, 0x7a5b2f, 0x3f7a4b];
    rgb(palette[hash % palette.len()])
}

/// A rounded channel tile with the channel's short name, used like a logo.
pub fn channel_badge(painter: &Painter, min: egui::Pos2, channel: &str, height: f32) -> Rect {
    let short: String = channel
        .split(['.', ' '])
        .next()
        .unwrap_or(channel)
        .to_owned();
    let galley = painter.layout_no_wrap(
        short,
        FontId::new((height * 0.52).round(), heading()),
        Color32::WHITE,
    );
    let rect = Rect::from_min_size(min, egui::vec2(galley.size().x + height * 0.75, height));
    painter.rect_filled(rect, (height * 0.24) as u8, channel_color(channel));
    painter.galley(rect.center() - galley.size() / 2., galley, Color32::WHITE);
    rect
}

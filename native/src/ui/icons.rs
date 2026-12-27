//! Vector UI glyphs painted directly via egui's Painter.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

/// A filled triangle whose corners are true circular arcs (clean at any size).
pub fn rounded_triangle(painter: &Painter, corners: [Pos2; 3], radius: f32, color: Color32) {
    let mut points = Vec::with_capacity(27);
    for i in 0..3 {
        let corner = corners[i];
        let previous = corners[(i + 2) % 3];
        let next = corners[(i + 1) % 3];
        let a = (previous - corner).normalized();
        let b = (next - corner).normalized();
        let half = a.angle().max(b.angle()) - a.angle().min(b.angle());
        let half = if half > std::f32::consts::PI {
            std::f32::consts::TAU - half
        } else {
            half
        } / 2.;
        let distance = radius / half.tan();
        let start = corner + a * distance;
        let end = corner + b * distance;
        let center = corner + (a + b).normalized() * (radius / half.sin());
        let from = (start - center).angle();
        let to = (end - center).angle();
        let mut sweep = to - from;
        while sweep > std::f32::consts::PI {
            sweep -= std::f32::consts::TAU;
        }
        while sweep < -std::f32::consts::PI {
            sweep += std::f32::consts::TAU;
        }
        let to = from + sweep;
        for step in 0..=8 {
            let angle = from + (to - from) * step as f32 / 8.;
            points.push(center + Vec2::angled(angle) * radius);
        }
    }
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

#[derive(Clone, Copy)]
pub enum Glyph {
    Play,
    Pause,
    Bookmark,
    Download,
    Eye,
    EyeOff,
    Copy,
    External,
    Settings,
    Search,
    Close,
    Back,
    Forward,
    Refresh,
    Filter,
    Grid,
    List,
    Plus,
    Check,
    Info,
    Home,
    Clock,
    Bell,
    Subtitles,
    Down,
    Folder,
    Chat,
    Tv,
    Globe,
}

impl Glyph {
    pub fn paint(self, painter: &Painter, center: Pos2, color: Color32) {
        let point = |x, y| center + Vec2::new(x, y);
        let stroke = Stroke::new(1.9, color);
        let line = |coordinates: &[(f32, f32)]| {
            painter.add(Shape::line(
                coordinates.iter().map(|&(x, y)| point(x, y)).collect(),
                stroke,
            ));
        };
        let rect = |x, y, w, h| {
            painter.rect_stroke(
                Rect::from_min_size(point(x, y), Vec2::new(w, h)),
                2,
                stroke,
                StrokeKind::Middle,
            );
        };
        match self {
            Self::Play => {
                rounded_triangle(
                    painter,
                    [point(-5., -7.), point(7., 0.), point(-5., 7.)],
                    1.6,
                    color,
                );
            }
            Self::Pause => {
                painter.rect_filled(
                    Rect::from_min_size(point(-5.5, -6.5), Vec2::new(3.6, 13.)),
                    1.2,
                    color,
                );
                painter.rect_filled(
                    Rect::from_min_size(point(1.9, -6.5), Vec2::new(3.6, 13.)),
                    1.2,
                    color,
                );
            }
            Self::Bookmark => line(&[
                (-5., 7.),
                (-5., -7.),
                (5., -7.),
                (5., 7.),
                (0., 3.),
                (-5., 7.),
            ]),
            Self::Download => {
                line(&[(0., -8.), (0., 2.)]);
                line(&[(-3.5, -1.5), (0., 2.), (3.5, -1.5)]);
                line(&[(-7., 2.), (-7., 7.), (7., 7.), (7., 2.)]);
            }
            Self::Eye | Self::EyeOff => {
                line(&[
                    (-8., 0.),
                    (-5., -3.),
                    (-2., -5.),
                    (2., -5.),
                    (5., -3.),
                    (8., 0.),
                    (5., 3.),
                    (2., 5.),
                    (-2., 5.),
                    (-5., 3.),
                    (-8., 0.),
                ]);
                painter.circle_filled(center, 2.1, color);
                if matches!(self, Self::EyeOff) {
                    line(&[(-7., -7.), (7., 7.)]);
                }
            }
            Self::Copy => {
                rect(-2., -3., 9., 10.);
                line(&[(-5., 3.), (-6.5, 3.), (-6.5, -7.), (2.5, -7.), (2.5, -5.)]);
            }
            Self::External => {
                line(&[
                    (-1.5, -6.5),
                    (-6.5, -6.5),
                    (-6.5, 6.5),
                    (6.5, 6.5),
                    (6.5, 1.5),
                ]);
                line(&[(2., -7.5), (7.5, -7.5), (7.5, -2.)]);
                line(&[(7.5, -7.5), (0., 0.)]);
            }
            Self::Search => {
                painter.circle_stroke(point(-1.5, -1.5), 6., Stroke::new(2., color));
                painter.line_segment([point(3., 3.), point(8., 8.)], Stroke::new(2.4, color));
            }
            Self::Close => {
                let thick = Stroke::new(2.2, color);
                painter.line_segment([point(-6., -6.), point(6., 6.)], thick);
                painter.line_segment([point(6., -6.), point(-6., 6.)], thick);
            }
            Self::Back | Self::Forward => {
                let side = if matches!(self, Self::Back) { 1. } else { -1. };
                painter.add(Shape::line(
                    vec![
                        point(4. * side, -8.),
                        point(-4. * side, 0.),
                        point(4. * side, 8.),
                    ],
                    Stroke::new(2.6, color),
                ));
            }
            Self::Refresh => {
                let radius = 7.;
                let start = 40f32;
                let end = 320f32;
                let arc: Vec<_> = (0..=28)
                    .map(|step| {
                        let angle = (start + (end - start) * step as f32 / 28.).to_radians();
                        center + Vec2::angled(angle) * radius
                    })
                    .collect();
                painter.add(Shape::line(arc, Stroke::new(2., color)));
                let angle = end.to_radians();
                let tip_base = center + Vec2::angled(angle) * radius;
                let tangent = Vec2::new(-angle.sin(), angle.cos());
                let normal = Vec2::angled(angle);
                painter.add(Shape::convex_polygon(
                    vec![
                        tip_base + tangent * 3.6,
                        tip_base - tangent * 1.2 + normal * 3.6,
                        tip_base - tangent * 1.2 - normal * 3.6,
                    ],
                    color,
                    Stroke::NONE,
                ));
            }
            Self::Filter => {
                for (y, knob) in [(-5., 3.), (0., -3.), (5., 1.)] {
                    painter.line_segment([point(-8., y), point(8., y)], stroke);
                    painter.circle_filled(point(knob, y), 2.8, color);
                }
            }
            Self::Grid => {
                for (x, y) in [(-7., -7.), (1., -7.), (-7., 1.), (1., 1.)] {
                    rect(x, y, 6., 6.);
                }
            }
            Self::List => {
                for y in [-6., 0., 6.] {
                    painter.circle_filled(point(-7., y), 1.6, color);
                    painter.line_segment([point(-3., y), point(8., y)], stroke);
                }
            }
            Self::Chat => {
                line(&[
                    (-7., -6.),
                    (7., -6.),
                    (7., 4.),
                    (-1., 4.),
                    (-5., 8.),
                    (-5., 4.),
                    (-7., 4.),
                    (-7., -6.),
                ]);
                painter.circle_filled(point(-3., -1.), 1.2, color);
                painter.circle_filled(point(0., -1.), 1.2, color);
                painter.circle_filled(point(3., -1.), 1.2, color);
            }
            Self::Folder => {
                line(&[
                    (-8., -5.),
                    (-8., 6.5),
                    (8., 6.5),
                    (8., -2.5),
                    (-0.5, -2.5),
                    (-2.5, -5.5),
                    (-8., -5.5),
                    (-8., -5.),
                ]);
            }
            Self::Down => {
                painter.add(Shape::line(
                    vec![point(-6., -3.), point(0., 3.), point(6., -3.)],
                    Stroke::new(2.2, color),
                ));
            }
            Self::Subtitles => {
                rect(-8., -6., 16., 12.);
                line(&[(-5., 1.), (-1., 1.)]);
                line(&[(1., 1.), (5., 1.)]);
                line(&[(-5., 3.5), (3., 3.5)]);
            }
            Self::Home => {
                line(&[(-7., -1.), (0., -7.5), (7., -1.)]);
                line(&[(-5., -2.5), (-5., 7.), (5., 7.), (5., -2.5)]);
            }
            Self::Clock => {
                painter.circle_stroke(center, 7.5, stroke);
                line(&[(0., -4.5), (0., 0.), (3.5, 2.5)]);
            }
            Self::Bell => {
                line(&[
                    (-6., 4.),
                    (-5., 2.),
                    (-5., -2.),
                    (-3., -5.5),
                    (0., -6.5),
                    (3., -5.5),
                    (5., -2.),
                    (5., 2.),
                    (6., 4.),
                    (-6., 4.),
                ]);
                line(&[(-2., 6.5), (2., 6.5)]);
            }
            Self::Plus => {
                let thick = Stroke::new(2.2, color);
                painter.line_segment([point(0., -7.), point(0., 7.)], thick);
                painter.line_segment([point(-7., 0.), point(7., 0.)], thick);
            }
            Self::Check => {
                painter.add(Shape::line(
                    vec![point(-7., 0.), point(-2., 5.), point(7., -6.)],
                    Stroke::new(2.4, color),
                ));
            }
            Self::Info => {
                painter.circle_stroke(center, 8., stroke);
                painter.line_segment([point(0., -1.), point(0., 4.5)], Stroke::new(2.2, color));
                painter.circle_filled(point(0., -4.5), 1.4, color);
            }
            Self::Settings => {
                painter.circle_stroke(center, 5.5, stroke);
                painter.circle_stroke(center, 2.2, stroke);
                for index in 0..8 {
                    let angle = index as f32 * std::f32::consts::TAU / 8.;
                    let ray = Vec2::angled(angle);
                    painter.line_segment(
                        [center + ray * 5.5, center + ray * 8.],
                        Stroke::new(2.8, color),
                    );
                }
            }
            Self::Tv => {
                rect(-8., -4., 16., 11.);
                line(&[(-3.5, -7.5), (0., -4.), (3.5, -7.5)]);
                line(&[(-4., 9.), (4., 9.)]);
            }
            Self::Globe => {
                painter.circle_stroke(center, 7.5, stroke);
                painter.line_segment([point(-7.5, 0.), point(7.5, 0.)], Stroke::new(1.4, color));
                line(&[(0., -7.5), (-3., -3.5), (-3., 3.5), (0., 7.5)]);
                line(&[(0., -7.5), (3., -3.5), (3., 3.5), (0., 7.5)]);
            }
        }
    }
}

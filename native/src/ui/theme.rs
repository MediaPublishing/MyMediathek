//! Semantic theme palette without thread-local global state or magic hex remapping.

use crate::art;
use crate::catalog::{Accent, Appearance};
use egui::{Color32, Context, Frame, Margin, RichText, Stroke, Vec2};

pub const LIST_ROW: f32 = 72.;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub input_well: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_dark: Color32,
    pub accent_tint: Color32,
    pub on_accent: Color32,
    pub warning: Color32,
    pub image_base: Color32,
    pub is_light: bool,
}

impl Accent {
    pub fn colors(self, light: bool) -> (u32, u32) {
        match (self, light) {
            (Self::Coral, false) => (0xffa18c, 0x442a2e),
            (Self::Coral, true) => (0xa2362a, 0xffe2da),
            (Self::Turquoise, false) => (0x74e8cf, 0x203a36),
            (Self::Turquoise, true) => (0x006b5a, 0xd3ede6),
            (Self::Violet, false) => (0xc8b3ff, 0x362c50),
            (Self::Violet, true) => (0x633da8, 0xeee5ff),
            (Self::Blue, false) => (0x8ab4ff, 0x23304d),
            (Self::Blue, true) => (0x1f5bc4, 0xdde8ff),
            (Self::Graphite, false) => (0xd4d6de, 0x34363f),
            (Self::Graphite, true) => (0x3d424d, 0xe2e4e9),
        }
    }
}

impl Palette {
    pub fn resolve(light: bool, accent: Accent) -> Self {
        let (acc, tint) = accent.colors(light);
        let (acc_dark, _) = accent.colors(false);
        if light {
            Self {
                bg: art::rgb(0xf4f5f7),
                sidebar: art::rgb(0xe8ebef),
                panel: art::rgb(0xffffff),
                surface: art::rgb(0xe9ecf0),
                surface_hover: art::rgb(0xd9e0e8),
                input_well: art::rgb(0xe4e8ee),
                line: art::rgb(0xcbd2db),
                text: art::rgb(0x17202c),
                muted: art::rgb(0x4c5b6c),
                accent: art::rgb(acc),
                accent_dark: art::rgb(acc_dark),
                accent_tint: art::rgb(tint),
                on_accent: Color32::WHITE,
                warning: art::rgb(0x9b3523),
                image_base: art::rgb(0x191821),
                is_light: true,
            }
        } else {
            Self {
                bg: art::rgb(0x111218),
                sidebar: art::rgb(0x171923),
                panel: art::rgb(0x1b1d27),
                surface: art::rgb(0x252835),
                surface_hover: art::rgb(0x34384a),
                input_well: art::rgb(0x13151e),
                line: art::rgb(0x383c4e),
                text: art::rgb(0xf6f4f9),
                muted: art::rgb(0xb2b4c6),
                accent: art::rgb(acc),
                accent_dark: art::rgb(acc_dark),
                accent_tint: art::rgb(tint),
                on_accent: art::rgb(0x18121f),
                warning: art::rgb(0xff997c),
                image_base: art::rgb(0x191821),
                is_light: false,
            }
        }
    }

    pub fn apply(ctx: &Context, appearance: Appearance, accent: Accent) {
        ctx.set_theme(match appearance {
            Appearance::System => egui::ThemePreference::System,
            Appearance::Light => egui::ThemePreference::Light,
            Appearance::Dark => egui::ThemePreference::Dark,
        });
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let p = Self::resolve(theme == egui::Theme::Light, accent);
            ctx.style_mut_of(theme, |style| {
                style.visuals.override_text_color = Some(p.text);
                style.visuals.panel_fill = p.bg;
                style.visuals.window_fill = p.panel;
                style.visuals.extreme_bg_color = p.input_well;
                style.visuals.text_edit_bg_color = Some(p.surface);
                style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1., p.line);
                style.visuals.widgets.inactive.bg_fill = p.surface;
                style.visuals.widgets.inactive.weak_bg_fill = p.surface;
                style.visuals.widgets.hovered.bg_fill = p.surface_hover;
                style.visuals.widgets.hovered.weak_bg_fill = p.surface_hover;
                style.visuals.selection.bg_fill = p.accent_tint;
                style.visuals.selection.stroke = Stroke::new(1., p.text);
                for widget in [
                    &mut style.visuals.widgets.noninteractive,
                    &mut style.visuals.widgets.inactive,
                    &mut style.visuals.widgets.hovered,
                    &mut style.visuals.widgets.active,
                    &mut style.visuals.widgets.open,
                ] {
                    widget.expansion = 0.;
                }
                style.spacing.item_spacing = Vec2::new(9., 8.);
                style.spacing.button_padding = Vec2::new(12., 7.);
                // Native macOS-style overlay scrollbars: completely invisible at rest so no thin
                // vertical line ever clings to cards or hero banners, appearing softly only while scrolling.
                let mut scroll = egui::style::ScrollStyle::floating();
                scroll.bar_width = 6.;
                scroll.bar_inner_margin = 6.;
                scroll.bar_outer_margin = 2.;
                scroll.floating_width = 6.;
                scroll.floating_allocated_width = 0.;
                scroll.dormant_background_opacity = 0.;
                scroll.dormant_handle_opacity = 0.;
                scroll.active_background_opacity = 0.;
                scroll.active_handle_opacity = 0.45;
                scroll.interact_background_opacity = 0.12;
                scroll.interact_handle_opacity = 0.72;
                scroll.foreground_color = false;
                scroll.handle_min_length = 28.;
                style.spacing.scroll = scroll;
            });
        }
    }

    pub fn panel_frame(&self, margin: i8) -> Frame {
        Frame::new()
            .fill(self.panel)
            .inner_margin(Margin::same(margin))
            .corner_radius(10)
            .stroke(Stroke::new(1., self.line))
    }
}

pub fn text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s.into()).size(size).color(color)
}

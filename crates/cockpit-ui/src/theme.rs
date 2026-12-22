use cockpit_proto::{Rgb, Theme};

use crate::canvas::Color;

pub const RED: Color = Color::hex(0xff5a4f);
pub const GREEN: Color = Color::hex(0x63d17a);

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Rgb,
    pub panel: Color,
    pub raised: Color,
    pub pressed: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub secondary: Color,
    pub radius: f32,
}

fn mix(from: Rgb, to: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| {
        let (from, to) = (f32::from(from[i]), f32::from(to[i]));
        (from + (to - from) * amount).round() as u8
    })
}

impl From<&Theme> for Palette {
    fn from(theme: &Theme) -> Self {
        Self {
            background: theme.background,
            panel: Color::rgb(theme.panel),
            raised: Color::rgb(theme.raised),
            pressed: Color::rgb(mix(theme.raised, theme.text, 0.13)),
            text: Color::rgb(theme.text),
            muted: Color::rgb(theme.muted),
            accent: Color::rgb(theme.accent),
            secondary: Color::rgb(theme.secondary),
            radius: theme.radius,
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::from(&Theme::default())
    }
}

use std::borrow::Cow;

use gpui::{App, Rgba, WindowAppearance, px, rgb};
use gpui_component::{Theme, ThemeMode};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Appearance {
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) background: Rgba,
    pub(crate) surface: Rgba,
    pub(crate) card: Rgba,
    pub(crate) hover: Rgba,
    pub(crate) border: Rgba,
    pub(crate) text: Rgba,
    pub(crate) muted: Rgba,
    pub(crate) danger: Rgba,
}

impl Appearance {
    pub(crate) fn from_window(value: WindowAppearance) -> Self {
        match value {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
            _ => Self::Light,
        }
    }

    pub(crate) fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub(crate) fn palette(self) -> Palette {
        match self {
            Self::Light => Palette {
                background: rgb(0xfafafa),
                surface: rgb(0xf9f9f9),
                card: rgb(0xffffff),
                hover: rgb(0xebebeb),
                border: rgb(0xebebeb),
                text: rgb(0x171717),
                muted: rgb(0x666666),
                danger: rgb(0xb42318),
            },
            Self::Dark => Palette {
                background: rgb(0x0b0b0e),
                surface: rgb(0x111114),
                card: rgb(0x17171b),
                hover: rgb(0x1e1e23),
                border: rgb(0x212126),
                text: rgb(0xf4f4f5),
                muted: rgb(0xa1a1aa),
                danger: rgb(0xfda29b),
            },
        }
    }

    /// Give downstream GPUI components the same fonts, neutral colors, and rem.
    pub(crate) fn apply(self, zoom: Zoom, cx: &mut App) {
        let mode = match self {
            Self::Light => ThemeMode::Light,
            Self::Dark => ThemeMode::Dark,
        };
        if Theme::global(cx).mode != mode {
            Theme::change(mode, None, cx);
        }
        let palette = self.palette();
        let theme = Theme::global_mut(cx);
        theme.font_family = "Inter".into();
        theme.mono_font_family = "JetBrains Mono".into();
        theme.font_size = px(16. * zoom.factor());
        theme.mono_font_size = px(13. * zoom.factor());
        theme.background = palette.background.into();
        theme.foreground = palette.text.into();
        theme.border = palette.border.into();
        theme.muted = palette.surface.into();
        theme.muted_foreground = palette.muted.into();
        theme.secondary = palette.card.into();
        theme.secondary_foreground = palette.text.into();
        theme.secondary_hover = palette.hover.into();
        cx.refresh_windows();
    }
}

/// Integer steps avoid floating-point drift over repeated shortcut presses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Zoom(u8);

impl Default for Zoom {
    fn default() -> Self {
        Self(10)
    }
}

impl Zoom {
    pub(crate) fn step(self, delta: i8) -> Self {
        Self(self.0.saturating_add_signed(delta).clamp(5, 20))
    }

    pub(crate) fn factor(self) -> f32 {
        f32::from(self.0) / 10.
    }

    pub(crate) fn percent(self) -> u16 {
        u16::from(self.0) * 10
    }
}

pub(crate) fn load_fonts(cx: &App) -> anyhow::Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono.ttf")),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_clamps_and_resets_to_exact_percentages() {
        let zoom = Zoom::default();
        assert_eq!(zoom.step(1).percent(), 110);
        assert_eq!(zoom.step(-1).percent(), 90);
        assert_eq!(zoom.step(-100).percent(), 50);
        assert_eq!(zoom.step(100).percent(), 200);
        assert_eq!(zoom.percent(), 100);
    }
}

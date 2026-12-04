//! The applet's look in one place: Ledger's flat monochrome palette and the
//! mockup's monospace type. View code takes every color from here, so the
//! palette can change (or move to a shared crate) without touching layout.

use cosmic::iced::font::Weight;
use cosmic::iced::{Color, Font};
use cosmic::widget::text;

/// Primary text, as Ledger draws it: near-white on the dark popup.
pub const TEXT: Color = Color::from_rgb(0.95, 0.95, 0.95);
/// Labels and secondary lines.
pub const MUTED: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.45);
/// The empty part of a bar.
pub const TRACK: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.10);
/// Ledger's amber, used only when the battery runs low.
pub const WARN: Color = Color::from_rgb(0.92, 0.82, 0.55);
/// Ledger's red, used only when the battery is nearly empty.
pub const DANGER: Color = Color::from_rgb(0.95, 0.45, 0.45);

/// Ledger's square-ish corners.
pub const RADIUS: f32 = 2.0;

/// Below these levels the bar and icons turn amber, then red.
const WARN_BELOW: f32 = 0.20;
const DANGER_BELOW: f32 = 0.10;

/// The fill color for a charge level (0.0 to 1.0): `normal` until the battery
/// runs low, then Ledger's amber and red.
pub fn level_color(level: f32, normal: Color) -> Color {
    if level < DANGER_BELOW {
        DANGER
    } else if level < WARN_BELOW {
        WARN
    } else {
        normal
    }
}

/// The popup's own background: the desktop's dark base color, always opaque.
/// A transparent COSMIC theme would otherwise let windows show through the
/// text, which the mockup's solid panel never does.
pub fn surface(theme: &cosmic::Theme) -> cosmic::widget::container::Style {
    let cosmic = theme.cosmic();
    let mut base: Color = cosmic.background(false).base.into();
    base.a = 1.0;
    cosmic::widget::container::Style {
        background: Some(cosmic::iced::Background::Color(base)),
        border: cosmic::iced::Border {
            radius: cosmic.corner_radii.radius_m.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn mono() -> Font {
    cosmic::font::mono()
}

pub fn mono_bold() -> Font {
    Font {
        weight: Weight::Bold,
        ..cosmic::font::mono()
    }
}

/// Monospace text at a size and color: every string in the popup goes
/// through this, so the type stays consistent.
pub fn label<'a>(
    content: impl Into<std::borrow::Cow<'a, str>> + 'a,
    size: u16,
    color: Color,
) -> cosmic::widget::Text<'a, cosmic::Theme, cosmic::Renderer> {
    text(content)
        .size(size)
        .font(mono())
        .class(cosmic::theme::Text::Color(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_color_turns_amber_then_red() {
        assert_eq!(level_color(0.50, TEXT), TEXT);
        assert_eq!(level_color(0.20, TEXT), TEXT);
        assert_eq!(level_color(0.15, TEXT), WARN);
        assert_eq!(level_color(0.05, TEXT), DANGER);
    }
}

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
/// History bars for hours when the level sat still (on AC at a limit, or
/// asleep).
pub const DIM: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.22);
/// Hairline between sections.
pub const DIVIDER: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.08);
/// Outline of an inactive control.
pub const BORDER: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.25);
/// Outline of the active control, and of any control under the pointer.
pub const BORDER_ACTIVE: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.50);
/// Fills for a control at rest, under the pointer, active and pressed.
const FILL_REST: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.02);
const FILL_HOVER: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.08);
const FILL_ACTIVE: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.14);
const FILL_PRESSED: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.20);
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

/// The popup's background in a light desktop theme. Every text and control
/// color above is near-white, so the popup stays dark the way the Omarchy
/// mockup is, whatever the theme.
const LIGHT_THEME_SURFACE: Color = Color::from_rgb(0.11, 0.11, 0.12);

/// The popup's own background: the desktop's dark base color, always opaque,
/// or a fixed dark one under a light theme.
/// A transparent COSMIC theme would otherwise let windows show through the
/// text, which the mockup's solid panel never does.
pub fn surface(theme: &cosmic::Theme) -> cosmic::widget::container::Style {
    let cosmic = theme.cosmic();
    cosmic::widget::container::Style {
        background: Some(cosmic::iced::Background::Color(surface_color(
            cosmic.background(false).base.into(),
            cosmic.is_dark,
        ))),
        border: cosmic::iced::Border {
            radius: cosmic.corner_radii.radius_m.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn surface_color(theme_base: Color, is_dark: bool) -> Color {
    if is_dark {
        Color {
            a: 1.0,
            ..theme_base
        }
    } else {
        LIGHT_THEME_SURFACE
    }
}

fn control(background: Color, border: Color) -> cosmic::widget::button::Style {
    cosmic::widget::button::Style {
        background: Some(cosmic::iced::Background::Color(background)),
        border_radius: RADIUS.into(),
        border_width: 1.0,
        border_color: border,
        text_color: Some(TEXT),
        icon_color: Some(TEXT),
        ..Default::default()
    }
}

/// Ledger's square outline control: a faint fill at rest, filled when
/// `active`, brighter under the pointer, dimmed while disabled.
pub fn outline_button(active: bool) -> cosmic::theme::Button {
    let rest = if active {
        (FILL_ACTIVE, BORDER_ACTIVE)
    } else {
        (FILL_REST, BORDER)
    };
    cosmic::theme::Button::Custom {
        active: Box::new(move |_, _| control(rest.0, rest.1)),
        disabled: Box::new(move |_| {
            let mut style = control(rest.0, rest.1);
            style.text_color = Some(MUTED);
            style.icon_color = Some(MUTED);
            style
        }),
        hovered: Box::new(move |_, _| {
            control(if active { FILL_ACTIVE } else { FILL_HOVER }, BORDER_ACTIVE)
        }),
        pressed: Box::new(|_, _| control(FILL_PRESSED, BORDER_ACTIVE)),
    }
}

/// A 1 px hairline across the popup.
pub fn divider<'a, M: 'a>() -> cosmic::Element<'a, M> {
    cosmic::widget::container(cosmic::widget::Space::new())
        .width(cosmic::iced::Length::Fill)
        .height(cosmic::iced::Length::Fixed(1.0))
        .class(cosmic::theme::Container::custom(|_| {
            cosmic::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(DIVIDER)),
                ..Default::default()
            }
        }))
        .into()
}

/// A solid square, for the toggle's knob.
pub fn block<'a, M: 'a>(size: f32, color: Color) -> cosmic::Element<'a, M> {
    cosmic::widget::container(cosmic::widget::Space::new())
        .width(cosmic::iced::Length::Fixed(size))
        .height(cosmic::iced::Length::Fixed(size))
        .class(cosmic::theme::Container::custom(move |_| {
            cosmic::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(color)),
                border: cosmic::iced::Border {
                    radius: 1.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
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

/// The mockup sets the top-up option in italics, as a sub-option of the limit.
pub fn mono_italic() -> Font {
    Font {
        style: cosmic::iced::font::Style::Italic,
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

    /// WCAG relative luminance, enough to compare text with its background.
    fn luminance(c: Color) -> f32 {
        let lin = |v: f32| {
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    #[test]
    fn popup_stays_dark_and_readable_under_a_light_theme() {
        let light_base = Color::from_rgb(0.95, 0.95, 0.95);
        let surface = surface_color(light_base, false);
        assert_eq!(surface, LIGHT_THEME_SURFACE);
        let contrast = (luminance(TEXT) + 0.05) / (luminance(surface) + 0.05);
        assert!(contrast > 7.0, "text contrast {contrast:.1}:1");
    }

    #[test]
    fn dark_theme_keeps_its_own_base_but_opaque() {
        let dark_base = Color::from_rgba(0.1, 0.1, 0.15, 0.6);
        assert_eq!(
            surface_color(dark_base, true),
            Color::from_rgb(0.1, 0.1, 0.15)
        );
    }
}

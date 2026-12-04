use cosmic::app::Core;
use cosmic::iced::platform_specific::shell::commands::popup::{destroy_popup, get_popup};
use cosmic::iced::window::Id;
use cosmic::iced::{mouse, Alignment, Color, Length, Limits, Point, Rectangle, Size, Subscription};
use cosmic::widget::{button, canvas, column, container, row, Space};
use cosmic::{Action, Element, Task, Theme};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::battery::{self, BatteryData};
use crate::fl;
use crate::style;

const ID: &str = "io.github.chefn3ff.cosmic-applet-power";

/// The popup shows live watts, so it polls fast while open. The panel glyph
/// only shows the charge level, which moves slowly, so a closed popup polls
/// lazily and saves the wakeups.
const FAST_POLL_MS: u64 = 250;
const SLOW_POLL_MS: u64 = 5_000;

/// Read fresh by the subscription on every tick, so opening or closing the
/// popup changes the cadence without rebuilding the subscription.
static POLL_MS: AtomicU64 = AtomicU64::new(SLOW_POLL_MS);

/// libcosmic's `popup_container` pins applet popups at 360 px wide.
const POPUP_WIDTH: f32 = 360.0;

fn poll_interval_ms(popup_open: bool) -> u64 {
    if popup_open {
        FAST_POLL_MS
    } else {
        SLOW_POLL_MS
    }
}

#[derive(Default)]
pub struct PowerMonitor {
    core: Core,
    popup: Option<Id>,
    /// The last good reading; `None` until the first poll, and whenever no
    /// battery can be read.
    battery: Option<BatteryData>,
}

#[derive(Clone, Debug)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    Update(BatteryData),
    NoBattery,
}

impl PowerMonitor {
    fn apply_poll_interval(&self) {
        POLL_MS.store(poll_interval_ms(self.popup.is_some()), Ordering::Relaxed);
    }

    fn popup_body(&self) -> Element<'_, Message> {
        let Some(data) = &self.battery else {
            return container(
                column![
                    style::label(fl!("no-battery"), 16, style::TEXT),
                    style::label(fl!("no-battery-caption"), 12, style::MUTED),
                ]
                .spacing(6),
            )
            .padding(20)
            .width(Length::Fill)
            .class(cosmic::theme::Container::custom(style::surface))
            .into();
        };

        let level = (data.percentage / 100.0) as f32;
        let charging = data.status == "Charging";

        let header = row![
            canvas::Canvas::<HeaderIcon, Message, Theme>::new(HeaderIcon { level, charging })
                .width(Length::Fixed(34.0))
                .height(Length::Fixed(30.0)),
            column![
                style::label(fl!("title"), 18, style::TEXT).font(style::mono_bold()),
                style::label(status_line(&data.status), 12, style::MUTED),
            ]
            .spacing(2),
            Space::new().width(Length::Fill),
            style::label(format!("{:.0}%", data.percentage), 40, style::TEXT)
                .font(style::mono_bold()),
        ]
        .spacing(14)
        .align_y(Alignment::Center);

        let bar = canvas::Canvas::<ChargeBar, Message, Theme>::new(ChargeBar {
            level,
            limit: data.charge_end_threshold,
        })
        .width(Length::Fill)
        .height(Length::Fixed(12.0));

        let (left, right) = stat_pairs(data);

        container(
            column![header, bar, stat_grid(left, right)]
                .spacing(18)
                .width(Length::Fill),
        )
        .padding([22, 20])
        .width(Length::Fill)
        .class(cosmic::theme::Container::custom(style::surface))
        .into()
    }
}

/// The uppercase line under the title. Unknown kernel states pass through so
/// they still show.
fn status_line(status: &str) -> String {
    let words = match status {
        "Charging" => fl!("status-charging"),
        "Discharging" => fl!("status-discharging"),
        "Full" | "Fully Charged" => fl!("status-full"),
        "Not charging" => fl!("status-not-charging"),
        other => other.to_string(),
    };
    words.to_uppercase()
}

/// The two grid columns: battery facts on the left, what it is doing right
/// now on the right. A value the kernel doesn't report is left out rather
/// than guessed.
/// One label/value row of the stat grid.
type Stat = (String, String);

fn stat_pairs(data: &BatteryData) -> (Vec<Stat>, Vec<Stat>) {
    let mut left = Vec::new();
    if data.energy_full > 0.0 {
        left.push((fl!("battery-size"), format!("{:.0}Wh", data.energy_full)));
    }
    if let Some(health) = health_percentage(data.energy_full, data.energy_full_design) {
        left.push((fl!("battery-health"), format!("{health:.0}%")));
    }

    let mut right = Vec::new();
    match data.status.as_str() {
        "Charging" => {
            if data.time_to_full > 0 {
                right.push((fl!("time-to-full"), format_time(data.time_to_full)));
            }
            if data.energy_rate > 0.0 {
                right.push((fl!("rate-charging"), format_watts(data.energy_rate)));
            }
        }
        "Discharging" => {
            if data.time_to_empty > 0 {
                right.push((fl!("time-to-empty"), format_time(data.time_to_empty)));
            }
            if data.energy_rate > 0.0 {
                right.push((fl!("rate-discharging"), format_watts(data.energy_rate)));
            }
        }
        _ => {}
    }
    (left, right)
}

fn stat_grid<'a>(left: Vec<Stat>, right: Vec<Stat>) -> Element<'a, Message> {
    fn stat_column<'a>(pairs: Vec<Stat>) -> Element<'a, Message> {
        column::with_children(
            pairs
                .into_iter()
                .map(|(name, value)| {
                    row![
                        style::label(name, 13, style::MUTED).width(Length::Fill),
                        style::label(value, 13, style::TEXT),
                    ]
                    .into()
                })
                .collect::<Vec<_>>(),
        )
        .spacing(10)
        .width(Length::FillPortion(1))
        .into()
    }

    row![stat_column(left), stat_column(right)]
        .spacing(20)
        .into()
}

/// Capacity-based health: the kernel's `full` over `full_design`. A missing or
/// zero design capacity is unknown, never a division by zero.
fn health_percentage(energy_full: f64, design: Option<f64>) -> Option<f64> {
    let design = design?;
    if design <= 0.0 || energy_full <= 0.0 {
        return None;
    }
    Some(energy_full / design * 100.0)
}

/// Tenths above 1 W, hundredths below, so an idle battery doesn't read 0.0W.
fn format_watts(watts: f64) -> String {
    if watts >= 1.0 {
        format!("{watts:.1}W")
    } else {
        format!("{watts:.2}W")
    }
}

fn format_time(seconds: i64) -> String {
    if seconds <= 0 {
        return String::new();
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        format!("{}{} {}{}", hours, fl!("hours"), minutes, fl!("minutes"))
    } else {
        format!("{}{}", minutes.max(1), fl!("minutes"))
    }
}

/// Where the charge-limit tick sits on a bar of `width`, or `None` when there
/// is no limit below 100%.
fn limit_tick_x(width: f32, limit: Option<u8>) -> Option<f32> {
    match limit {
        Some(limit) if limit > 0 && limit < 100 => Some(width * f32::from(limit) / 100.0),
        _ => None,
    }
}

/// Width of the fill inside a glyph body of `inner_width` at `level` (0 to 1).
fn glyph_fill_width(inner_width: f32, level: f32) -> f32 {
    inner_width * level.clamp(0.0, 1.0)
}

fn rounded(frame: &mut canvas::Frame, at: Point, size: Size, radius: f32, color: Color) {
    let path = canvas::Path::new(|b| {
        b.rounded_rectangle(at, size, cosmic::iced::border::Radius::from(radius))
    });
    frame.fill(&path, color);
}

fn bolt(frame: &mut canvas::Frame, origin: Point, scale: f32, fill: Color, edge: Option<Color>) {
    let p = |x: f32, y: f32| Point::new(origin.x + x * scale, origin.y + y * scale);
    let path = canvas::Path::new(|b| {
        b.move_to(p(6.0, 0.0));
        b.line_to(p(0.0, 9.0));
        b.line_to(p(4.5, 9.0));
        b.line_to(p(3.5, 16.0));
        b.line_to(p(10.0, 6.0));
        b.line_to(p(5.5, 6.0));
        b.close();
    });
    frame.fill(&path, fill);
    if let Some(edge) = edge {
        frame.stroke(
            &path,
            canvas::Stroke::default()
                .with_width(1.0)
                .with_color(edge)
                .with_line_join(canvas::LineJoin::Round),
        );
    }
}

/// The popup's charge bar: a rounded track, the fill, and a tick at the
/// charge limit.
struct ChargeBar {
    level: f32,
    limit: Option<u8>,
}

impl canvas::Program<Message, Theme> for ChargeBar {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let bar_height = 8.0;
        let top = (bounds.height - bar_height) / 2.0;
        let radius = bar_height / 2.0;

        rounded(
            &mut frame,
            Point::new(0.0, top),
            Size::new(bounds.width, bar_height),
            radius,
            style::TRACK,
        );

        let fill = glyph_fill_width(bounds.width, self.level);
        if fill > 0.0 {
            rounded(
                &mut frame,
                Point::new(0.0, top),
                Size::new(fill, bar_height),
                radius.min(fill / 2.0),
                style::level_color(self.level, style::TEXT),
            );
        }

        if let Some(x) = limit_tick_x(bounds.width, self.limit) {
            rounded(
                &mut frame,
                Point::new(x - 1.0, 0.0),
                Size::new(2.0, bounds.height),
                1.0,
                style::MUTED,
            );
        }

        vec![frame.into_geometry()]
    }
}

/// The popup header's upright battery, with a bolt beside it while charging.
struct HeaderIcon {
    level: f32,
    charging: bool,
}

impl canvas::Program<Message, Theme> for HeaderIcon {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::iced::Renderer,
        _theme: &Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, Size::new(34.0, 30.0));
        let color = style::level_color(self.level, style::TEXT);

        // Terminal cap, then the body outline.
        rounded(
            &mut frame,
            Point::new(6.0, 0.0),
            Size::new(8.0, 3.0),
            1.0,
            color,
        );
        let body = canvas::Path::new(|b| {
            b.rounded_rectangle(
                Point::new(1.0, 3.5),
                Size::new(18.0, 25.5),
                cosmic::iced::border::Radius::from(style::RADIUS),
            )
        });
        frame.stroke(
            &body,
            canvas::Stroke::default().with_width(2.0).with_color(color),
        );

        // Fill rises from the bottom with the charge.
        let inner = 21.5;
        let fill = glyph_fill_width(inner, self.level);
        if fill > 0.0 {
            rounded(
                &mut frame,
                Point::new(4.0, 6.0 + inner - fill),
                Size::new(12.0, fill),
                1.0,
                color,
            );
        }

        if self.charging {
            bolt(&mut frame, Point::new(22.0, 7.0), 1.0, color, None);
        }

        vec![frame.into_geometry()]
    }
}

/// The panel entry: a horizontal battery that fills with the charge, with a
/// bolt while charging. Colors come from the panel theme so it sits among the
/// other panel icons; only a low battery turns it amber or red.
struct PanelGlyph {
    level: f32,
    charging: bool,
}

impl canvas::Program<Message, Theme> for PanelGlyph {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::iced::Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let surface = theme.cosmic().background(theme.transparent);
        let on: Color = surface.on.into();
        let base: Color = surface.base.into();
        let fill_color = style::level_color(self.level, on);

        let width = bounds.width;
        let height = bounds.height;
        let body_width = width - 3.0;

        let body = canvas::Path::new(|b| {
            b.rounded_rectangle(
                Point::new(0.5, 0.5),
                Size::new(body_width - 1.0, height - 1.0),
                cosmic::iced::border::Radius::from(style::RADIUS),
            )
        });
        frame.stroke(
            &body,
            canvas::Stroke::default().with_width(1.0).with_color(on),
        );

        // Terminal nub on the right.
        rounded(
            &mut frame,
            Point::new(body_width, height / 2.0 - 2.0),
            Size::new(2.0, 4.0),
            1.0,
            on,
        );

        let inner = body_width - 5.0;
        let fill = glyph_fill_width(inner, self.level);
        if fill > 0.0 {
            rounded(
                &mut frame,
                Point::new(2.5, 2.5),
                Size::new(fill, height - 5.0),
                1.0,
                fill_color,
            );
        }

        if self.charging {
            // Edged in the panel color, so the bolt reads over the fill and
            // over the empty part alike.
            let scale = (height - 2.0) / 16.0;
            let x = (body_width - 10.0 * scale) / 2.0;
            bolt(&mut frame, Point::new(x, 1.0), scale, on, Some(base));
        }

        vec![frame.into_geometry()]
    }
}

fn poll_task() -> Task<Action<Message>> {
    Task::perform(battery::poll_batteries(), |result| match result {
        Ok(data) => Message::Update(data),
        Err(e) => {
            log::debug!("battery poll failed: {e}");
            Message::NoBattery
        }
    })
    .map(Action::App)
}

impl cosmic::Application for PowerMonitor {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Action<Self::Message>>) {
        log::info!("Starting Power applet");
        let app = PowerMonitor {
            core,
            ..Default::default()
        };
        app.apply_poll_interval();
        (app, poll_task())
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn update(&mut self, message: Self::Message) -> Task<Action<Self::Message>> {
        match message {
            Message::TogglePopup => {
                return if let Some(popup_id) = self.popup.take() {
                    self.apply_poll_interval();
                    destroy_popup(popup_id)
                } else {
                    let new_id = Id::unique();
                    self.popup.replace(new_id);

                    let mut popup_settings = self.core.applet.get_popup_settings(
                        self.core.main_window_id().unwrap(),
                        new_id,
                        None,
                        None,
                        None,
                    );
                    popup_settings.positioner.size_limits = Limits::NONE
                        .min_width(POPUP_WIDTH)
                        .max_width(POPUP_WIDTH)
                        .min_height(120.0)
                        .max_height(1080.0);

                    self.apply_poll_interval();
                    Task::batch([get_popup(popup_settings), poll_task()])
                };
            }
            Message::PopupClosed(popup_id) => {
                if self.popup.as_ref() == Some(&popup_id) {
                    self.popup = None;
                    self.apply_poll_interval();
                }
            }
            Message::Update(data) => {
                log::debug!(
                    "battery update: {:.1}% {} {:.3}W {:.2}/{:.2}Wh from [{}]",
                    data.percentage,
                    data.status,
                    data.energy_rate,
                    data.energy,
                    data.energy_full,
                    data.batteries
                        .iter()
                        .map(|b| b.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                self.battery = Some(data);
            }
            Message::NoBattery => {
                if self.battery.is_some() {
                    log::warn!("No battery detected");
                }
                self.battery = None;
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let (level, charging) = self.battery.as_ref().map_or((0.0, false), |data| {
            ((data.percentage / 100.0) as f32, data.status == "Charging")
        });
        let glyph =
            canvas::Canvas::<PanelGlyph, Message, Theme>::new(PanelGlyph { level, charging })
                .width(Length::Fixed(24.0))
                .height(Length::Fixed(13.0));

        // AppletIcon draws no background at rest, just a hover highlight, and
        // sizing comes from the panel, like the desktop's own applets.
        let (_, height) = self.core.applet.suggested_size(true);
        let (major, minor) = self.core.applet.suggested_padding(true);
        let (horizontal, vertical) = if self.core.applet.is_horizontal() {
            (major, minor)
        } else {
            (minor, major)
        };
        let content_height = f32::from(height + 2 * vertical);

        let btn = button::custom(container(glyph).center_y(Length::Fixed(content_height)))
            .class(cosmic::theme::Button::AppletIcon)
            .on_press_down(Message::TogglePopup)
            .padding([0, horizontal]);

        self.core.applet.autosize_window(btn).into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        self.core.applet.popup_container(self.popup_body()).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let poll = Subscription::run_with(std::any::TypeId::of::<()>(), |_state| {
            futures_util::stream::unfold((), |_| async move {
                // Sleep first, then read: a reading taken before a long sleep
                // would land late and roll back the fresh one the popup just
                // fetched on open. The first reading comes from `init`.
                tokio::time::sleep(Duration::from_millis(POLL_MS.load(Ordering::Relaxed))).await;
                match battery::poll_batteries().await {
                    Ok(data) => Some((Message::Update(data), ())),
                    Err(e) => {
                        log::debug!("poll_battery failed: {e}");
                        Some((Message::NoBattery, ()))
                    }
                }
            })
        });

        Subscription::batch([poll, popup_signal()])
    }
}

/// SIGUSR1 toggles the popup, so a script can open it without a pointer:
/// `kill -USR1 <pid>`. The harness uses this to screenshot the popup.
fn popup_signal() -> Subscription<Message> {
    struct PopupSignal;
    Subscription::run_with(std::any::TypeId::of::<PopupSignal>(), |_state| {
        use tokio::signal::unix::{signal, SignalKind};
        let listener = signal(SignalKind::user_defined1())
            .inspect_err(|e| log::warn!("SIGUSR1 listener unavailable: {e}"))
            .ok();
        futures_util::stream::unfold(listener, |listener| async move {
            let mut listener = listener?;
            listener.recv().await?;
            Some((Message::TogglePopup, Some(listener)))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_is_one_hundred_when_full_matches_design() {
        assert_eq!(health_percentage(49.815, Some(49.815)), Some(100.0));
    }

    #[test]
    fn health_scales_down_with_capacity_loss() {
        let h = health_percentage(39.83, Some(49.815)).unwrap();
        assert!((h - 79.955).abs() < 0.01, "got {h}");
    }

    #[test]
    fn health_is_none_without_a_usable_design_capacity() {
        assert_eq!(health_percentage(49.815, None), None);
        assert_eq!(health_percentage(49.815, Some(0.0)), None);
        assert_eq!(health_percentage(0.0, Some(49.815)), None);
    }

    #[test]
    fn limit_tick_sits_at_the_limit() {
        assert_eq!(limit_tick_x(200.0, Some(80)), Some(160.0));
        assert_eq!(limit_tick_x(200.0, Some(100)), None);
        assert_eq!(limit_tick_x(200.0, None), None);
    }

    #[test]
    fn panel_glyph_fill_follows_the_level() {
        assert_eq!(glyph_fill_width(20.0, 0.5), 10.0);
        assert_eq!(glyph_fill_width(20.0, 1.4), 20.0);
        assert_eq!(glyph_fill_width(20.0, -0.1), 0.0);
    }

    #[test]
    fn poll_slow_when_closed() {
        assert_eq!(poll_interval_ms(false), 5_000);
        assert_eq!(poll_interval_ms(true), 250);
    }

    #[test]
    fn status_line_is_uppercase() {
        assert_eq!(
            status_line("Charging"),
            status_line("Charging").to_uppercase()
        );
        assert_eq!(status_line("Unknown"), "UNKNOWN");
    }

    fn reading(status: &str) -> BatteryData {
        BatteryData {
            energy_rate: 58.2,
            percentage: 21.0,
            status: status.to_string(),
            time_to_empty: 7_800,
            time_to_full: 2_580,
            energy: 14.7,
            energy_full: 70.0,
            energy_full_design: Some(70.0),
            ..Default::default()
        }
    }

    #[test]
    fn stats_show_time_to_full_and_rate_while_charging() {
        let (left, right) = stat_pairs(&reading("Charging"));
        assert_eq!(left.len(), 2);
        assert_eq!(right[0].1, "43m");
        assert_eq!(right[1].1, "58.2W");
    }

    #[test]
    fn stats_hide_rate_and_time_when_idle() {
        let (_, right) = stat_pairs(&reading("Not charging"));
        assert!(right.is_empty());
    }
}

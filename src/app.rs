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
use crate::history::{self, HourBar, Sample};
use crate::power::{self, PowerState};
use crate::screen::{self, ScreenLog};
use crate::style;
use crate::topup::{self, Phase, Step};

const ID: &str = "io.github.chefn3ff.cosmic-applet-energy";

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

/// While the popup is open, battery readings arrive every 250 ms. The
/// profile and charge limit are re-read every 8th reading (2 s), so a change
/// made elsewhere shows up quickly, and the history every 240th (1 min).
const POWER_EVERY: u32 = 8;
const HISTORY_EVERY: u32 = 240;
/// With the popup closed, readings arrive every 5 s. During a top-up the
/// thresholds are still checked every 6th reading (30 s), so a restore that
/// failed is retried even when nobody opens the popup.
const TOP_UP_CHECK_EVERY: u32 = 6;
/// Screen-on time is sampled at most this often, whatever the poll rate.
const SCREEN_SAMPLE_SECONDS: u64 = 5;
const DRM: &str = "/sys/class/drm";

/// "Charge to only 80%": system76-power stops at 80% and resumes below 70%.
/// Off restores its full-charge profile (90/100).
const LIMIT_ON: (u8, u8) = topup::LIMIT;
const LIMIT_OFF: (u8, u8) = (90, 100);

/// The profiles in the mockup's order, with their label keys.
const PROFILE_ORDER: [&str; 3] = ["power-saver", "balanced", "performance"];

/// How far back the history asks UPower: two days, so the first of the 24
/// bars has the level that was in force when it started.
const HISTORY_SECONDS: u32 = 2 * 24 * 3600;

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
    power: PowerState,
    history: Vec<Sample>,
    /// A control change in flight: the controls stay disabled until the
    /// daemon's readback after the write arrives, so a click can't act on
    /// thresholds from before the change.
    busy: bool,
    /// Id of the last threshold and profile read started.
    reads: u32,
    /// Reads with an id up to this one started before the latest write, so
    /// their answer may predate it and is ignored.
    stale_below: u32,
    /// The read that confirms the latest write; it ends `busy`.
    readback: Option<u32>,
    /// The last failed change, shown under the controls until the next one.
    error: Option<String>,
    /// Readings since the popup opened, to pace the D-Bus refreshes.
    ticks: u32,
    /// Where a "Top up to 100% once" stands. Saved to disk, and the
    /// thresholds are reconciled against it until the daemon agrees.
    top_up: Phase,
    /// The last change failed: the re-read that follows only shows the real
    /// state, and the retry waits for the next paced check (2 s open, 30 s
    /// closed) instead of looping straight back into the daemon.
    hold_retry: bool,
    /// The applet's own record of when any display was on.
    screen: ScreenLog,
    last_screen_sample: u64,
}

#[derive(Clone, Debug)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    Update(BatteryData),
    NoBattery,
    /// A threshold and profile read, with the id it was started under.
    Power(u32, PowerState),
    History(Result<Vec<Sample>, String>),
    SetLimit(bool),
    SetTopUp(bool),
    SetProfile(String),
    Applied(Result<(), String>),
}

impl PowerMonitor {
    fn apply_poll_interval(&self) {
        POLL_MS.store(poll_interval_ms(self.popup.is_some()), Ordering::Relaxed);
    }

    fn sample_screen(&mut self) {
        let now = u64::from(unix_now());
        if now.saturating_sub(self.last_screen_sample) < SCREEN_SAMPLE_SECONDS {
            return;
        }
        self.last_screen_sample = now;
        let on = screen::any_screen_on(std::path::Path::new(DRM));
        if self.screen.sample(now, on) {
            if let Err(e) = self.screen.save() {
                log::warn!("screen-on state file: {e}");
            }
        }
    }

    /// Saves the phase first and only then adopts it, so the file on disk is
    /// never behind what the applet acts on.
    fn set_phase(&mut self, phase: Phase) -> Result<(), String> {
        topup::save(phase).map_err(|e| {
            log::warn!("top-up state file: {e}");
            fl!("error-top-up")
        })?;
        self.top_up = phase;
        Ok(())
    }

    /// Starts a threshold and profile read, tagged with a fresh id.
    fn read_power(&mut self) -> Task<Action<Message>> {
        self.reads = self.reads.wrapping_add(1);
        power_task(self.reads)
    }

    /// Marks a change as in flight: controls lock, and any read already
    /// running is treated as older than the change.
    fn begin_write(&mut self) {
        self.busy = true;
        self.stale_below = self.reads;
        self.readback = None;
    }

    /// Compares the daemon's thresholds with what the top-up phase wants and
    /// sends a correction, or ends a confirmed restore.
    fn reconcile(&mut self) -> Task<Action<Message>> {
        if self.busy {
            return Task::none();
        }
        match topup::reconcile(self.top_up, self.power.thresholds) {
            Step::Nothing => Task::none(),
            Step::Write(thresholds) => {
                self.begin_write();
                thresholds_task(thresholds)
            }
            Step::Done => {
                if let Err(e) = self.set_phase(Phase::Off) {
                    self.error = Some(e);
                }
                Task::none()
            }
        }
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
                // Close to title size and bright, as in the mockup.
                style::label(status_line(&data.status), 14, style::TEXT),
            ]
            .spacing(2),
            Space::new().width(Length::Fill),
            // Top-aligned and a step down in size, so it sits beside the
            // title rather than dominating the row, as in the mockup.
            container(
                style::label(format!("{:.0}%", data.percentage), 32, style::TEXT)
                    .font(style::mono_bold()),
            )
            .height(Length::Fill)
            .align_y(Alignment::Start),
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

        let mut body = column![header, bar, stat_grid(left, right)]
            .spacing(18)
            .width(Length::Fill);

        if let Some(section) = self.history_section() {
            body = body.push(section);
        }
        if let Some(section) = self.saver_section() {
            body = body.push(section);
        }
        if let Some(section) = self.profile_section() {
            body = body.push(section);
        }
        if let Some(error) = &self.error {
            body = body.push(style::label(error.clone(), 12, style::WARN));
        }

        container(body)
            .padding([22, 20])
            .width(Length::Fill)
            .class(cosmic::theme::Container::custom(style::surface))
            .into()
    }

    fn history_section(&self) -> Option<Element<'_, Message>> {
        if self.history.is_empty() {
            return None;
        }
        let now = unix_now();
        let bars = history::hourly(&self.history, now);
        if bars.iter().all(Option::is_none) {
            return None;
        }
        let used = history::used_percent(&self.history, now);

        // Side by side as in the mockup: screen time on the left, usage on
        // the right, in the same columns as the stat grid above.
        let now = u64::from(now);
        let covered = self.screen.covered(now);
        let screen = (covered > 0).then(|| {
            (
                screen_label(covered),
                format_time(i64::try_from(self.screen.on_seconds(now)).unwrap_or(i64::MAX))
                    .if_empty("0m"),
            )
        });
        let stats = stat_grid(
            screen.into_iter().collect(),
            vec![(fl!("used-24h"), format!("{used:.0}%"))],
        );

        Some(section(
            fl!("history-title"),
            column![
                canvas::Canvas::<HistoryBars, Message, Theme>::new(HistoryBars { bars })
                    .width(Length::Fill)
                    .height(Length::Fixed(70.0)),
                stats,
            ]
            .spacing(14)
            .into(),
        ))
    }

    fn saver_section(&self) -> Option<Element<'_, Message>> {
        let (_, end) = self.power.thresholds?;
        // During a top-up the daemon holds 100, but the 80% limit is still
        // the setting: it comes back when the top-up finishes.
        let limit_on = end < 100 || self.top_up != Phase::Off;

        let mut rows = column![row![
            // Dim like the mockup's other labels; the toggle carries the state.
            style::label(fl!("charge-limit"), 13, style::MUTED).width(Length::Fill),
            toggle(
                limit_on,
                (!self.busy).then_some(Message::SetLimit(!limit_on))
            ),
        ]
        .align_y(Alignment::Center)]
        .spacing(12);

        if limit_on {
            rows = rows.push(
                row![
                    style::label(fl!("top-up-once"), 13, style::MUTED)
                        .font(style::mono_italic())
                        .width(Length::Fill),
                    toggle(
                        self.top_up.is_active(),
                        (!self.busy).then_some(Message::SetTopUp(!self.top_up.is_active())),
                    ),
                ]
                .align_y(Alignment::Center),
            );
        }

        Some(section(fl!("saver-title"), rows.into()))
    }

    fn profile_section(&self) -> Option<Element<'_, Message>> {
        let available: Vec<&str> = PROFILE_ORDER
            .iter()
            .copied()
            .filter(|name| self.power.profiles.iter().any(|p| p == name))
            .collect();
        if available.is_empty() {
            return None;
        }
        let buttons = available.into_iter().map(|name| {
            let active = self.power.active_profile.as_deref() == Some(name);
            button::custom(
                column![
                    canvas::Canvas::<ProfileIcon, Message, Theme>::new(ProfileIcon {
                        profile: name,
                    })
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(14.0)),
                    style::label(profile_label(name), 12, style::TEXT),
                ]
                .spacing(6)
                .align_x(Alignment::Center)
                .width(Length::Fill),
            )
            .class(style::outline_button(active))
            .padding([10, 4])
            .width(Length::FillPortion(1))
            .on_press_maybe((!self.busy && !active).then(|| Message::SetProfile(name.to_string())))
            .into()
        });

        Some(section(
            fl!("profile-title"),
            row(buttons).spacing(8).into(),
        ))
    }
}

/// Ledger-style square toggle: the knob sits right and bright when on.
fn toggle<'a>(on: bool, press: Option<Message>) -> Element<'a, Message> {
    let knob = style::block(12.0, if on { style::TEXT } else { style::MUTED });
    let track = if on {
        row![Space::new().width(Length::Fill), knob]
    } else {
        row![knob, Space::new().width(Length::Fill)]
    };
    button::custom(
        container(track)
            .width(Length::Fixed(38.0))
            .height(Length::Fixed(20.0))
            .padding(3),
    )
    .class(style::outline_button(on))
    .padding(0)
    .on_press_maybe(press)
    .into()
}

fn thresholds_task((start, end): (u8, u8)) -> Task<Action<Message>> {
    Task::perform(power::set_thresholds(start, end), |result| {
        Message::Applied(result.map_err(|e| {
            log::warn!("{e}");
            fl!("error-limit")
        }))
    })
    .map(Action::App)
}

/// A divider, an uppercase section title, then the section's content.
fn section<'a>(title: String, content: Element<'a, Message>) -> Element<'a, Message> {
    column![
        style::divider(),
        style::label(title.to_uppercase(), 13, style::TEXT).font(style::mono_bold()),
        content,
    ]
    .spacing(14)
    .into()
}

fn profile_label(name: &str) -> String {
    match name {
        "power-saver" => fl!("profile-power-saver"),
        "balanced" => fl!("profile-balanced"),
        "performance" => fl!("profile-performance"),
        other => other.to_string(),
    }
}

fn unix_now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX))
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
    // The mockup always shows time and rate. On AC at a limit the battery
    // really is taking 0 W and has no time to full, so those are shown as
    // such rather than hidden.
    if data.status == "Discharging" {
        right.push((fl!("time-to-empty"), time_or_dash(data.time_to_empty)));
        right.push((fl!("rate-discharging"), format_watts(data.energy_rate)));
    } else {
        right.push((fl!("time-to-full"), time_or_dash(data.time_to_full)));
        right.push((fl!("rate-charging"), format_watts(data.energy_rate)));
    }
    (left, right)
}

/// Text size and column split shared by every stat grid, so the rows above
/// and below the history graph line up. Sized so the widest pair,
/// "Screen on (24h)  23h 59m" (22 mono characters, about 158 px at 12 px),
/// fits the left column of libcosmic's fixed 360 px popup: 320 px inside the
/// padding, less a 16 px gap, split 11:9 gives 167 px and 137 px.
const STAT_SIZE: u16 = 12;
const STAT_LEFT: u16 = 11;
const STAT_RIGHT: u16 = 9;

fn stat_grid<'a>(left: Vec<Stat>, right: Vec<Stat>) -> Element<'a, Message> {
    fn stat_column<'a>(pairs: Vec<Stat>, portion: u16) -> Element<'a, Message> {
        column::with_children(
            pairs
                .into_iter()
                .map(|(name, value)| {
                    row![
                        style::label(name, STAT_SIZE, style::MUTED).width(Length::Fill),
                        style::label(value, STAT_SIZE, style::TEXT),
                    ]
                    .into()
                })
                .collect::<Vec<_>>(),
        )
        .spacing(10)
        .width(Length::FillPortion(portion))
        .into()
    }

    row![stat_column(left, STAT_LEFT), stat_column(right, STAT_RIGHT)]
        .spacing(16)
        .into()
}

/// "Screen on (24h)" once a full day has been watched; until then the label
/// says how much was, so a short count never passes for a day's.
fn screen_label(covered: u64) -> String {
    const DAY: u64 = 24 * 3600;
    if covered + 60 >= DAY {
        fl!("screen-on-24h")
    } else {
        let span = if covered >= 3600 {
            format!("{}{}", covered / 3600, fl!("hours"))
        } else {
            format!("{}{}", (covered / 60).max(1), fl!("minutes"))
        };
        format!("{} ({span})", fl!("screen-on"))
    }
}

trait IfEmpty {
    fn if_empty(self, fallback: &str) -> String;
}

impl IfEmpty for String {
    fn if_empty(self, fallback: &str) -> String {
        if self.is_empty() {
            fallback.to_string()
        } else {
            self
        }
    }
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

fn time_or_dash(seconds: i64) -> String {
    if seconds > 0 {
        format_time(seconds)
    } else {
        "—".to_string()
    }
}

/// Tenths above 1 W, hundredths for a trickle, and a plain 0W at rest.
fn format_watts(watts: f64) -> String {
    if watts <= 0.0 {
        "0W".to_string()
    } else if watts >= 1.0 {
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

/// The panel bolt sits in the middle of the glyph: a cut-out (`base`) once
/// the fill reaches past the middle, otherwise drawn in the icon color.
fn panel_bolt_color(level: f32, on: Color, base: Color) -> Color {
    if level >= 0.55 {
        base
    } else {
        on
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

/// 24 hourly bars: height is the charge level, bright when the level moved
/// that hour and dim when it sat still, with a tick under each hour spent
/// charging. Hours without data are left blank.
struct HistoryBars {
    bars: Vec<Option<HourBar>>,
}

impl canvas::Program<Message, Theme> for HistoryBars {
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
        let count = self.bars.len().max(1) as f32;
        let gap = 3.0;
        let width = ((bounds.width + gap) / count - gap).max(1.0);
        let tick_height = 3.0;
        let chart_height = bounds.height - tick_height - 5.0;

        for (index, bar) in self.bars.iter().enumerate() {
            let Some(bar) = bar else { continue };
            let x = index as f32 * (width + gap);
            let height = (chart_height * (bar.level / 100.0) as f32).max(2.0);
            rounded(
                &mut frame,
                Point::new(x, chart_height - height),
                Size::new(width, height),
                1.0,
                if bar.active { style::TEXT } else { style::DIM },
            );
            rounded(
                &mut frame,
                Point::new(x, bounds.height - tick_height),
                Size::new(width, tick_height),
                0.5,
                if bar.charging {
                    style::TEXT
                } else {
                    style::TRACK
                },
            );
        }

        vec![frame.into_geometry()]
    }
}

/// The profile's icon, as in the mockup: a leaf for power-saver, and a small
/// gauge whose needle points up for balanced and right for performance.
struct ProfileIcon {
    profile: &'static str,
}

impl canvas::Program<Message, Theme> for ProfileIcon {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use std::f32::consts::PI;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width / 2.0, bounds.height - 2.0);
        let radius = (bounds.width / 2.0 - 1.5).min(bounds.height - 3.5);
        let stroke = canvas::Stroke::default()
            .with_width(1.6)
            .with_color(style::TEXT)
            .with_line_cap(canvas::LineCap::Round);

        if self.profile == "power-saver" {
            // A leaf tilted up and to the right: two curves meeting at the
            // tip and the stem, with a vein down the middle.
            let (w, h) = (bounds.width, bounds.height);
            let stem = Point::new(w * 0.22, h * 0.92);
            let tip = Point::new(w * 0.86, h * 0.08);
            let leaf = canvas::Path::new(|b| {
                b.move_to(stem);
                b.quadratic_curve_to(Point::new(w * 0.10, h * 0.20), tip);
                b.quadratic_curve_to(Point::new(w * 0.92, h * 0.80), stem);
                b.close();
            });
            frame.stroke(&leaf, stroke);
            let vein = canvas::Path::line(stem, Point::new(w * 0.62, h * 0.38));
            frame.stroke(&vein, stroke);
            return vec![frame.into_geometry()];
        }

        let arc = canvas::Path::new(|b| {
            b.arc(canvas::path::Arc {
                center,
                radius,
                start_angle: cosmic::iced::Radians(PI),
                end_angle: cosmic::iced::Radians(2.0 * PI),
            });
        });
        frame.stroke(&arc, stroke);

        let angle = if self.profile == "performance" {
            1.8 * PI
        } else {
            1.5 * PI
        };
        let tip = Point::new(
            center.x + radius * 0.8 * angle.cos(),
            center.y + radius * 0.8 * angle.sin(),
        );
        let needle = canvas::Path::line(center, tip);
        frame.stroke(&needle, stroke);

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
            // At 10 px an outlined bolt smears into an X, so it is drawn solid:
            // cut out of the fill (panel color) once the fill covers the
            // middle, and in the icon color while the middle is still empty.
            let scale = (height - 2.0) / 16.0;
            let x = (body_width - 10.0 * scale) / 2.0;
            bolt(
                &mut frame,
                Point::new(x, 1.0),
                scale,
                panel_bolt_color(self.level, on, base),
                None,
            );
        }

        vec![frame.into_geometry()]
    }
}

fn power_task(id: u32) -> Task<Action<Message>> {
    Task::perform(power::read_state(), move |state| Message::Power(id, state)).map(Action::App)
}

fn history_task(battery: Option<&BatteryData>) -> Task<Action<Message>> {
    let Some(name) = battery
        .and_then(|data| data.batteries.first())
        .map(|b| b.name.clone())
    else {
        return Task::none();
    };
    Task::perform(
        power::charge_history(name, HISTORY_SECONDS),
        Message::History,
    )
    .map(Action::App)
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
        log::info!("Starting Energy applet");
        // A v0.3.0 install kept its state under the old name.
        crate::state::migrate();
        let mut app = PowerMonitor {
            core,
            top_up: topup::load(),
            screen: ScreenLog::load(),
            ..Default::default()
        };
        app.apply_poll_interval();
        // Read the thresholds right away: a top-up or restore that was in
        // flight when the applet last stopped picks up from here.
        let read = app.read_power();
        (app, Task::batch([poll_task(), read]))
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
                    self.ticks = 0;
                    self.error = None;
                    Task::batch([
                        get_popup(popup_settings),
                        poll_task(),
                        self.read_power(),
                        history_task(self.battery.as_ref()),
                    ])
                };
            }
            Message::PopupClosed(popup_id) => {
                if self.popup.as_ref() == Some(&popup_id) {
                    self.popup = None;
                    self.apply_poll_interval();
                }
            }
            Message::Update(data) => {
                self.sample_screen();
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
                let finished_top_up =
                    self.top_up.is_active() && topup::finished(&data.status, data.percentage);
                self.battery = Some(data);

                if finished_top_up {
                    log::info!("top-up finished, restoring the charge limit");
                    // Moving to Restoring is saved before anything is sent;
                    // the restore itself is retried until it reads back.
                    let restore = self.top_up.restore();
                    if let Err(e) = self.set_phase(restore) {
                        self.error = Some(e);
                        self.top_up = restore;
                    }
                    return self.reconcile();
                }

                self.ticks = self.ticks.wrapping_add(1);
                let mut tasks = Vec::new();
                let check_every = if self.popup.is_some() {
                    Some(POWER_EVERY)
                } else if self.top_up != Phase::Off {
                    Some(TOP_UP_CHECK_EVERY)
                } else {
                    None
                };
                if check_every.is_some_and(|every| self.ticks.is_multiple_of(every)) && !self.busy {
                    tasks.push(self.read_power());
                }
                if self.popup.is_some() && self.ticks.is_multiple_of(HISTORY_EVERY) {
                    tasks.push(history_task(self.battery.as_ref()));
                }
                return Task::batch(tasks);
            }
            Message::NoBattery => {
                if self.battery.is_some() {
                    log::warn!("No battery detected");
                }
                self.battery = None;
            }
            Message::Power(id, state) => {
                // A read that started before the latest change may show the
                // thresholds from before it: acting on those is how a cancel
                // used to confirm a restore that never happened.
                if id <= self.stale_below {
                    return Task::none();
                }
                if self.busy {
                    if self.readback != Some(id) {
                        return Task::none();
                    }
                    self.busy = false;
                    self.readback = None;
                }
                self.power = state;
                if std::mem::take(&mut self.hold_retry) {
                    return Task::none();
                }
                return self.reconcile();
            }
            Message::History(result) => match result {
                Ok(samples) => self.history = samples,
                Err(e) => log::warn!("{e}"),
            },
            Message::SetLimit(on) => {
                self.error = None;
                // Either way the toggle now decides the thresholds, so any
                // top-up in progress ends here.
                if self.top_up != Phase::Off {
                    if let Err(e) = self.set_phase(Phase::Off) {
                        self.error = Some(e);
                        return Task::none();
                    }
                }
                self.begin_write();
                return thresholds_task(if on { LIMIT_ON } else { LIMIT_OFF });
            }
            Message::SetTopUp(on) => {
                self.error = None;
                // On lifts the limit for this charge; off puts it back. The
                // phase is saved first, and reconcile does the sending.
                let phase = if on {
                    Phase::Active(topup::limit_to_restore(self.power.thresholds))
                } else {
                    self.top_up.restore()
                };
                if let Err(e) = self.set_phase(phase) {
                    self.error = Some(e);
                    return Task::none();
                }
                return self.reconcile();
            }
            Message::SetProfile(profile) => {
                self.begin_write();
                self.error = None;
                return Task::perform(power::set_profile(profile), |result| {
                    Message::Applied(result.map_err(|e| {
                        log::warn!("{e}");
                        fl!("error-profile")
                    }))
                })
                .map(Action::App);
            }
            Message::Applied(result) => {
                self.error = result.err();
                self.hold_retry = self.error.is_some();
                // Show what the daemon holds now, never what was asked for.
                // The controls unlock only when this read comes back.
                let read = self.read_power();
                self.readback = Some(self.reads);
                return read;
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
                .width(Length::Fixed(19.0))
                .height(Length::Fixed(10.0));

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
    fn panel_glyph_bolt_is_cut_out_of_a_full_fill() {
        let (on, base) = (Color::WHITE, Color::BLACK);
        assert_eq!(panel_bolt_color(0.94, on, base), base);
        assert_eq!(panel_bolt_color(0.20, on, base), on);
    }

    fn applet_with(power: PowerState) -> PowerMonitor {
        PowerMonitor {
            power,
            ..Default::default()
        }
    }

    #[test]
    fn profile_refused_keeps_the_real_profile_and_shows_an_error() {
        use cosmic::Application;
        let state = PowerState {
            thresholds: Some(LIMIT_ON),
            profiles: vec![
                "power-saver".into(),
                "balanced".into(),
                "performance".into(),
            ],
            active_profile: Some("balanced".into()),
        };
        let mut app = applet_with(state.clone());

        let _ = app.update(Message::SetProfile("performance".into()));
        assert!(app.busy, "controls lock while the change is in flight");
        // Nothing is shown as switched before the daemon answers.
        assert_eq!(app.power.active_profile.as_deref(), Some("balanced"));

        let _ = app.update(Message::Applied(Err("refused".into())));
        assert!(app.busy, "controls stay locked until the readback lands");
        assert_eq!(app.error.as_deref(), Some("refused"));
        let _ = app.update(Message::Power(app.reads, state.clone()));
        assert!(!app.busy);
        assert_eq!(app.power, state, "the popup keeps showing the real state");
    }

    #[test]
    fn cancel_right_after_a_top_up_starts_still_restores_the_limit() {
        use cosmic::Application;
        // Keep the test's state file out of the real ~/.local/state.
        let dir = std::env::temp_dir().join(format!(
            "cosmic-applet-energy-race-test-{}",
            std::process::id()
        ));
        std::env::set_var("XDG_STATE_HOME", &dir);
        let custom = (50, 60);
        let mut app = applet_with(PowerState {
            thresholds: Some(custom),
            ..Default::default()
        });

        // A paced read is already in flight when the top-up is clicked.
        let _ = app.read_power();
        let early = app.reads;
        let _ = app.update(Message::SetTopUp(true));
        assert_eq!(app.top_up, Phase::Active(custom));
        assert!(app.busy);

        // The write lands; its readback is now in flight.
        let _ = app.update(Message::Applied(Ok(())));
        assert!(app.busy, "no cancel can be clicked before the readback");

        // The older read answers with the thresholds from before the write.
        let _ = app.update(Message::Power(
            early,
            PowerState {
                thresholds: Some(custom),
                ..Default::default()
            },
        ));
        assert!(app.busy, "a read from before the write is ignored");
        assert_eq!(app.top_up, Phase::Active(custom));

        // The readback shows the top-up; now the cancel goes through.
        let _ = app.update(Message::Power(
            app.reads,
            PowerState {
                thresholds: Some(topup::TOP_UP),
                ..Default::default()
            },
        ));
        assert!(!app.busy);
        let _ = app.update(Message::SetTopUp(false));
        assert_eq!(app.top_up, Phase::Restoring(custom));
        assert!(app.busy, "the saved limit is being written back");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn threshold_refused_keeps_the_toggle_on_the_real_state() {
        use cosmic::Application;
        let state = PowerState {
            thresholds: Some(LIMIT_ON),
            ..Default::default()
        };
        let mut app = applet_with(state.clone());

        let _ = app.update(Message::SetLimit(false));
        let _ = app.update(Message::Applied(Err("refused".into())));
        assert_eq!(app.error.as_deref(), Some("refused"));
        // The toggle reads the daemon's thresholds, which never changed.
        assert_eq!(app.power.thresholds, Some(LIMIT_ON));
        // The re-read after a failure only shows state; the retry waits.
        assert!(app.hold_retry);
    }

    #[test]
    fn panel_glyph_fill_follows_the_level() {
        assert_eq!(glyph_fill_width(20.0, 0.5), 10.0);
        assert_eq!(glyph_fill_width(20.0, 1.4), 20.0);
        assert_eq!(glyph_fill_width(20.0, -0.1), 0.0);
    }

    #[test]
    fn screen_label_says_how_much_was_watched() {
        assert_eq!(screen_label(24 * 3600), "Screen on (24h)");
        assert_eq!(screen_label(6 * 3600 + 120), "Screen on (6h)");
        assert_eq!(screen_label(45 * 60), "Screen on (45m)");
        assert_eq!(screen_label(10), "Screen on (1m)");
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
    fn stats_show_dash_and_zero_watts_when_held() {
        let mut held = reading("Not charging");
        held.energy_rate = 0.0;
        held.time_to_full = 0;
        let (_, right) = stat_pairs(&held);
        assert_eq!(right[0].1, "—");
        assert_eq!(right[1].1, "0W");
    }

    #[test]
    fn stats_show_time_left_and_drain_when_discharging() {
        let (_, right) = stat_pairs(&reading("Discharging"));
        assert_eq!(right[0].1, "2h 10m");
        assert_eq!(right[1].1, "58.2W");
    }
}

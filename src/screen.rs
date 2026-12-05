//! "Screen on (24h)": how long any display was on over the last day.
//!
//! Neither UPower nor the kernel keeps this history, so the applet measures
//! it: on each reading it asks DRM whether any connected display is powered
//! (`dpms` is `On`), and adds the time since the previous reading when it was.
//! A gap longer than `MAX_STEP` (suspend, logout, applet not running) counts
//! as off. The spans are saved to a small state file so a restart keeps them,
//! and `covered` says how much of the last 24 hours was actually watched,
//! which the label shows until a full day is in.

use std::fs;
use std::path::{Path, PathBuf};

const DAY: u64 = 24 * 3600;
/// Readings come every 250 ms to 5 s. Anything longer than this between two
/// readings means the applet wasn't watching, so the gap is not counted.
const MAX_STEP: u64 = 30;
/// Save at most once a minute, plus whenever the screen turns on or off.
const SAVE_EVERY: u64 = 60;

/// Whether any connected display under `drm` is powered on.
pub fn any_screen_on(drm: &Path) -> bool {
    let Ok(entries) = fs::read_dir(drm) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        // Connectors are named card<N>-<type>-<id>; skip the cards themselves.
        let is_connector = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("card") && name.contains('-'));
        is_connector
            && read(&path.join("status")).as_deref() == Some("connected")
            && read(&path.join("dpms")).as_deref() == Some("On")
    })
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenLog {
    /// When watching started (unix seconds); kept to the last day.
    since: u64,
    /// Closed or open spans of on-time, oldest first.
    spans: Vec<(u64, u64)>,
    last: Option<(u64, bool)>,
    last_save: u64,
}

impl ScreenLog {
    /// Records one reading. Returns true when the log should be saved now.
    pub fn sample(&mut self, now: u64, on: bool) -> bool {
        if self.since == 0 {
            self.since = now;
        }
        let watched = self
            .last
            .is_some_and(|(at, _)| now >= at && now - at <= MAX_STEP);
        let was_on = self.last.is_some_and(|(_, was)| was);

        if on {
            match self.spans.last_mut() {
                // Still on since the last reading: stretch the open span.
                Some(span) if watched && was_on => span.1 = now,
                _ => self.spans.push((now, now)),
            }
        }

        let changed = self.last.is_none_or(|(_, was)| was != on);
        self.last = Some((now, on));
        self.prune(now);

        let due = now.saturating_sub(self.last_save) >= SAVE_EVERY;
        if changed || due {
            self.last_save = now;
            true
        } else {
            false
        }
    }

    fn prune(&mut self, now: u64) {
        let start = now.saturating_sub(DAY);
        self.spans.retain(|&(_, end)| end >= start);
        self.since = self.since.max(start);
    }

    /// Seconds any screen was on in the last 24 hours.
    pub fn on_seconds(&self, now: u64) -> u64 {
        let start = now.saturating_sub(DAY);
        self.spans
            .iter()
            .map(|&(from, to)| to.min(now).saturating_sub(from.max(start)))
            .sum()
    }

    /// How much of the last 24 hours the applet has watched.
    pub fn covered(&self, now: u64) -> u64 {
        if self.since == 0 {
            return 0;
        }
        now.saturating_sub(self.since.max(now.saturating_sub(DAY)))
    }

    fn to_text(&self) -> String {
        let mut text = format!("since {}\n", self.since);
        for (from, to) in &self.spans {
            text.push_str(&format!("{from} {to}\n"));
        }
        text
    }

    fn from_text(text: &str) -> Self {
        let mut log = Self::default();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match (parts.next(), parts.next()) {
                (Some("since"), Some(at)) => log.since = at.parse().unwrap_or(0),
                (Some(from), Some(to)) => {
                    if let (Ok(from), Ok(to)) = (from.parse(), to.parse()) {
                        log.spans.push((from, to));
                    }
                }
                _ => {}
            }
        }
        log
    }

    pub fn load() -> Self {
        state_file()
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|text| Self::from_text(&text))
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = state_file() else {
            return Err(std::io::Error::other("no HOME or XDG_STATE_HOME"));
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, self.to_text())
    }
}

fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("cosmic-applet-energy").join("screen-on"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 10_000_000;

    #[test]
    fn screen_on_time_adds_up_between_readings() {
        let mut log = ScreenLog::default();
        for step in 0..=12 {
            log.sample(T + step * 5, true);
        }
        assert_eq!(log.on_seconds(T + 60), 60);
    }

    #[test]
    fn screen_off_time_is_not_counted() {
        let mut log = ScreenLog::default();
        log.sample(T, true);
        log.sample(T + 5, true);
        log.sample(T + 10, false);
        log.sample(T + 15, false);
        log.sample(T + 20, true);
        log.sample(T + 25, true);
        assert_eq!(log.on_seconds(T + 25), 10);
    }

    #[test]
    fn a_long_gap_counts_as_off() {
        // Suspended for an hour with the screen on before and after.
        let mut log = ScreenLog::default();
        log.sample(T, true);
        log.sample(T + 5, true);
        log.sample(T + 3605, true);
        log.sample(T + 3610, true);
        assert_eq!(log.on_seconds(T + 3610), 10);
    }

    #[test]
    fn only_the_last_day_counts() {
        let mut log = ScreenLog::default();
        log.sample(T, true);
        log.sample(T + 20, true);
        assert_eq!(log.on_seconds(T + DAY + 10), 10);
        log.sample(T + 2 * DAY, false);
        assert_eq!(log.on_seconds(T + 2 * DAY), 0);
    }

    #[test]
    fn coverage_grows_to_a_full_day() {
        let mut log = ScreenLog::default();
        assert_eq!(log.covered(T), 0);
        log.sample(T, false);
        assert_eq!(log.covered(T + 3600), 3600);
        assert_eq!(log.covered(T + 2 * DAY), DAY);
    }

    #[test]
    fn the_log_round_trips_through_its_file_format() {
        let mut log = ScreenLog::default();
        log.sample(T, true);
        log.sample(T + 5, true);
        let back = ScreenLog::from_text(&log.to_text());
        assert_eq!(back.since, log.since);
        assert_eq!(back.spans, log.spans);
    }

    #[test]
    fn saves_on_change_and_once_a_minute() {
        let mut log = ScreenLog::default();
        assert!(log.sample(T, true));
        assert!(!log.sample(T + 5, true));
        assert!(log.sample(T + 10, false));
        assert!(!log.sample(T + 30, false));
        assert!(log.sample(T + 75, false));
    }

    #[test]
    fn any_screen_on_reads_connected_powered_displays() {
        let dir =
            std::env::temp_dir().join(format!("cosmic-applet-energy-drm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (name, status, dpms) in [
            ("card1-eDP-1", "connected", "Off"),
            ("card1-HDMI-A-1", "disconnected", "Off"),
        ] {
            fs::create_dir_all(dir.join(name)).unwrap();
            fs::write(dir.join(name).join("status"), format!("{status}\n")).unwrap();
            fs::write(dir.join(name).join("dpms"), format!("{dpms}\n")).unwrap();
        }
        assert!(!any_screen_on(&dir));
        fs::create_dir_all(dir.join("card1-DP-1")).unwrap();
        fs::write(dir.join("card1-DP-1").join("status"), "connected\n").unwrap();
        fs::write(dir.join("card1-DP-1").join("dpms"), "On\n").unwrap();
        assert!(any_screen_on(&dir));
        fs::remove_dir_all(&dir).unwrap();
    }
}

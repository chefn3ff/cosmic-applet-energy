//! "Top up to 100% once": lift the charge limit for one full charge, then put
//! it back.
//!
//! The phase lives in a small state file and is the source of truth: the app
//! keeps comparing the daemon's real thresholds with what the phase wants and
//! re-sends until they match. A failed write, a late reply, a missing bus or
//! an applet restart therefore delay the top-up or the restore, but can never
//! drop it. The file is cleared only after the daemon reads back the restored
//! limit.

use std::fs;
use std::path::PathBuf;

/// Thresholds while topping up. A start of 99 makes the controller charge
/// from any level below 99%; with 90/100 it can sit idle at, say, 95% and
/// never finish. Checked live: system76-power accepts (99, 100).
pub const TOP_UP: (u8, u8) = (99, 100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No top-up: the thresholds are whatever the limit toggle set.
    #[default]
    Off,
    /// Charging to 100%: the thresholds should be `TOP_UP`.
    Active,
    /// Full (or cancelled): the limit is being put back, and the phase ends
    /// once the daemon reads it back.
    Restoring,
}

/// What the app should do after comparing the phase with the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Write((u8, u8)),
    /// The restore is confirmed: clear the phase.
    Done,
}

pub fn reconcile(phase: Phase, thresholds: Option<(u8, u8)>, limit: (u8, u8)) -> Step {
    match phase {
        Phase::Off => Step::Nothing,
        Phase::Active if thresholds == Some(TOP_UP) => Step::Nothing,
        Phase::Active => Step::Write(TOP_UP),
        Phase::Restoring if thresholds == Some(limit) => Step::Done,
        Phase::Restoring => Step::Write(limit),
    }
}

/// The top-up is done once the battery reports full, or sits at 99% or more
/// without charging (some packs stop a point short of 100 and say so).
pub fn finished(status: &str, percentage: f64) -> bool {
    matches!(status, "Full" | "Fully Charged") || (percentage >= 99.0 && status == "Not charging")
}

fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("cosmic-applet-energy").join("top-up-pending"))
}

const RESTORING: &str = "restoring";

fn parse(contents: &str) -> Phase {
    // An empty file is what the first version wrote for an active top-up.
    if contents.trim() == RESTORING {
        Phase::Restoring
    } else {
        Phase::Active
    }
}

/// The saved phase: no file is `Off`.
pub fn load() -> Phase {
    state_file()
        .and_then(|path| fs::read_to_string(path).ok())
        .map_or(Phase::Off, |contents| parse(&contents))
}

pub fn save(phase: Phase) -> std::io::Result<()> {
    let Some(path) = state_file() else {
        return Err(std::io::Error::other("no HOME or XDG_STATE_HOME"));
    };
    let contents = match phase {
        Phase::Off => {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            };
        }
        Phase::Active => "active",
        Phase::Restoring => RESTORING,
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&path, contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: (u8, u8) = (70, 80);

    #[test]
    fn top_up_finishes_when_full() {
        assert!(finished("Full", 100.0));
        assert!(finished("Not charging", 99.0));
    }

    #[test]
    fn top_up_keeps_going_while_charging_or_on_battery() {
        assert!(!finished("Charging", 99.5));
        assert!(!finished("Not charging", 80.0));
        assert!(!finished("Discharging", 100.0));
    }

    #[test]
    fn active_top_up_resends_until_the_daemon_holds_it() {
        assert_eq!(
            reconcile(Phase::Active, Some(LIMIT), LIMIT),
            Step::Write(TOP_UP)
        );
        // The old 90/100 lift is upgraded, so the charger can't sit idle.
        assert_eq!(
            reconcile(Phase::Active, Some((90, 100)), LIMIT),
            Step::Write(TOP_UP)
        );
        assert_eq!(reconcile(Phase::Active, None, LIMIT), Step::Write(TOP_UP));
        assert_eq!(reconcile(Phase::Active, Some(TOP_UP), LIMIT), Step::Nothing);
    }

    #[test]
    fn restore_ends_only_once_the_limit_reads_back() {
        assert_eq!(
            reconcile(Phase::Restoring, Some(TOP_UP), LIMIT),
            Step::Write(LIMIT)
        );
        assert_eq!(reconcile(Phase::Restoring, None, LIMIT), Step::Write(LIMIT));
        assert_eq!(reconcile(Phase::Restoring, Some(LIMIT), LIMIT), Step::Done);
    }

    #[test]
    fn no_top_up_leaves_the_thresholds_alone() {
        assert_eq!(reconcile(Phase::Off, Some((90, 100)), LIMIT), Step::Nothing);
    }

    #[test]
    fn state_file_contents_map_to_phases() {
        assert_eq!(parse(""), Phase::Active);
        assert_eq!(parse("active"), Phase::Active);
        assert_eq!(parse("restoring\n"), Phase::Restoring);
    }
}

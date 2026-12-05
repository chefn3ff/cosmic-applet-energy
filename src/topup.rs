//! "Top up to 100% once": lift the charge limit for one full charge, then put
//! back the limit that was set before.
//!
//! The phase lives in a small state file and is the source of truth: the app
//! keeps comparing the daemon's real thresholds with what the phase wants and
//! re-sends until they match. A failed write, a late reply, a missing bus or
//! an applet restart therefore delay the top-up or the restore, but can never
//! drop it. The file is cleared only after the daemon reads back the restored
//! limit, and a file that can't be read or understood means "restore", never
//! "keep charging to 100%".

use std::fs;
use std::io::ErrorKind;

use crate::state;

/// Thresholds while topping up. A start of 99 makes the controller charge
/// from any level below 99%; with 90/100 it can sit idle at, say, 95% and
/// never finish. Checked live: system76-power accepts (99, 100).
pub const TOP_UP: (u8, u8) = (99, 100);

/// The limit the "Charge to only 80%" toggle sets, and the one a top-up puts
/// back when the saved file doesn't say which limit it replaced.
pub const LIMIT: (u8, u8) = (70, 80);

const FILE: &str = "top-up-pending";

/// Each phase but `Off` carries the limit to put back afterwards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No top-up: the thresholds are whatever the limit toggle set.
    #[default]
    Off,
    /// Charging to 100%: the thresholds should be `TOP_UP`.
    Active((u8, u8)),
    /// Full (or cancelled): the limit is being put back, and the phase ends
    /// once the daemon reads it back.
    Restoring((u8, u8)),
}

impl Phase {
    pub fn is_active(self) -> bool {
        matches!(self, Phase::Active(_))
    }

    /// The phase that puts the limit back, from wherever a top-up stands.
    pub fn restore(self) -> Phase {
        match self {
            Phase::Active(limit) | Phase::Restoring(limit) => Phase::Restoring(limit),
            Phase::Off => Phase::Off,
        }
    }
}

/// What the app should do after comparing the phase with the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Write((u8, u8)),
    /// The restore is confirmed: clear the phase.
    Done,
}

pub fn reconcile(phase: Phase, thresholds: Option<(u8, u8)>) -> Step {
    match phase {
        Phase::Off => Step::Nothing,
        Phase::Active(_) if thresholds == Some(TOP_UP) => Step::Nothing,
        Phase::Active(_) => Step::Write(TOP_UP),
        Phase::Restoring(limit) if thresholds == Some(limit) => Step::Done,
        Phase::Restoring(limit) => Step::Write(limit),
    }
}

/// The limit a top-up started now should put back: the daemon's current
/// thresholds when they are a sensible limit, otherwise the 80% one.
pub fn limit_to_restore(thresholds: Option<(u8, u8)>) -> (u8, u8) {
    thresholds
        .filter(|&limit| valid_limit(limit))
        .unwrap_or(LIMIT)
}

/// Lowest charge-stop a saved limit may name. system76-power's most cautious
/// profile stops at 60%; anything far below that is a damaged file, and
/// restoring it would leave the laptop barely charging.
const LOWEST_END: u8 = 50;

fn valid_limit((start, end): (u8, u8)) -> bool {
    start < end && (LOWEST_END..100).contains(&end)
}

/// The top-up is done once the battery reports full, or sits at 99% or more
/// without charging (some packs stop a point short of 100 and say so).
pub fn finished(status: &str, percentage: f64) -> bool {
    matches!(status, "Full" | "Fully Charged") || (percentage >= 99.0 && status == "Not charging")
}

/// Reads a saved phase. Anything but a clean "active" (an empty file, a
/// partial write, older or unknown contents) restores the limit: the safe
/// direction is always back to the limit, never on to 100%.
fn parse(contents: &str) -> Phase {
    let mut words = contents.split_whitespace();
    let word = words.next();
    let saved = match (
        words.next().and_then(|w| w.parse().ok()),
        words.next().and_then(|w| w.parse().ok()),
    ) {
        (Some(start), Some(end)) if valid_limit((start, end)) => Some((start, end)),
        _ => None,
    };
    match word {
        Some("active") => Phase::Active(saved.unwrap_or(LIMIT)),
        Some("restoring") => Phase::Restoring(saved.unwrap_or(LIMIT)),
        // Unknown or damaged: trust none of it.
        _ => Phase::Restoring(LIMIT),
    }
}

fn to_text(phase: Phase) -> Option<String> {
    match phase {
        Phase::Off => None,
        Phase::Active((start, end)) => Some(format!("active {start} {end}\n")),
        Phase::Restoring((start, end)) => Some(format!("restoring {start} {end}\n")),
    }
}

/// The saved phase: no file is `Off`; a file that can't be read restores.
pub fn load() -> Phase {
    let Some(path) = state::file(FILE) else {
        return Phase::Off;
    };
    match fs::read_to_string(&path) {
        Ok(contents) => parse(&contents),
        Err(e) if e.kind() == ErrorKind::NotFound => Phase::Off,
        Err(e) => {
            log::warn!("top-up state file unreadable, restoring the limit: {e}");
            Phase::Restoring(LIMIT)
        }
    }
}

pub fn save(phase: Phase) -> std::io::Result<()> {
    let Some(path) = state::file(FILE) else {
        return Err(std::io::Error::other("no HOME or XDG_STATE_HOME"));
    };
    match to_text(phase) {
        Some(text) => state::write_atomic(&path, &text),
        None => match fs::remove_file(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUSTOM: (u8, u8) = (50, 60);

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
        let active = Phase::Active(LIMIT);
        assert_eq!(reconcile(active, Some(LIMIT)), Step::Write(TOP_UP));
        // The old 90/100 lift is upgraded, so the charger can't sit idle.
        assert_eq!(reconcile(active, Some((90, 100))), Step::Write(TOP_UP));
        assert_eq!(reconcile(active, None), Step::Write(TOP_UP));
        assert_eq!(reconcile(active, Some(TOP_UP)), Step::Nothing);
    }

    #[test]
    fn restore_ends_only_once_the_saved_limit_reads_back() {
        let restoring = Phase::Restoring(CUSTOM);
        assert_eq!(reconcile(restoring, Some(TOP_UP)), Step::Write(CUSTOM));
        assert_eq!(reconcile(restoring, None), Step::Write(CUSTOM));
        // The 80% limit is not the one this top-up replaced.
        assert_eq!(reconcile(restoring, Some(LIMIT)), Step::Write(CUSTOM));
        assert_eq!(reconcile(restoring, Some(CUSTOM)), Step::Done);
    }

    #[test]
    fn no_top_up_leaves_the_thresholds_alone() {
        assert_eq!(reconcile(Phase::Off, Some((90, 100))), Step::Nothing);
    }

    #[test]
    fn a_top_up_remembers_the_limit_it_replaces() {
        assert_eq!(limit_to_restore(Some(CUSTOM)), CUSTOM);
        assert_eq!(limit_to_restore(Some(LIMIT)), LIMIT);
        // Not a limit: fall back to 80%.
        assert_eq!(limit_to_restore(Some((90, 100))), LIMIT);
        assert_eq!(limit_to_restore(None), LIMIT);
        assert_eq!(Phase::Active(CUSTOM).restore(), Phase::Restoring(CUSTOM));
    }

    #[test]
    fn saved_phases_read_back_with_their_limit() {
        for phase in [
            Phase::Active(CUSTOM),
            Phase::Restoring(CUSTOM),
            Phase::Active(LIMIT),
        ] {
            assert_eq!(parse(&to_text(phase).unwrap()), phase);
        }
    }

    #[test]
    fn damaged_or_old_state_files_restore_never_top_up() {
        // Empty (truncated), partial, unknown and v0.3.0 contents.
        assert_eq!(parse(""), Phase::Restoring(LIMIT));
        assert_eq!(parse("restor"), Phase::Restoring(LIMIT));
        assert_eq!(parse("junk 1 2"), Phase::Restoring(LIMIT));
        assert_eq!(parse("restoring 1 2"), Phase::Restoring(LIMIT));
        assert_eq!(parse("restoring\n"), Phase::Restoring(LIMIT));
        // v0.3.0 wrote a bare "active", which still means charging up.
        assert_eq!(parse("active"), Phase::Active(LIMIT));
        // A cut-off or nonsense limit falls back to 80%.
        assert_eq!(parse("active 50"), Phase::Active(LIMIT));
        assert_eq!(parse("active 90 100"), Phase::Active(LIMIT));
    }
}

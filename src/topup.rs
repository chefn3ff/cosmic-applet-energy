//! "Top up to 100% once": lift the charge limit for one full charge, then put
//! it back. The pending top-up lives in a small state file, so an applet
//! restart (a panel reload, a logout) still restores the limit afterwards
//! instead of leaving the battery charging to 100% for good.

use std::fs;
use std::path::PathBuf;

fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("cosmic-applet-power").join("top-up-pending"))
}

/// Whether a top-up was started and has not finished yet.
pub fn pending() -> bool {
    state_file().is_some_and(|path| path.exists())
}

/// Records or clears a pending top-up.
pub fn set_pending(on: bool) -> std::io::Result<()> {
    let Some(path) = state_file() else {
        return Err(std::io::Error::other("no HOME or XDG_STATE_HOME"));
    };
    if on {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&path, b"")
    } else {
        match fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

/// The top-up is done once the battery reports full, or sits at 99% or more
/// without charging (some packs stop a point short of 100 and say so).
pub fn finished(status: &str, percentage: f64) -> bool {
    matches!(status, "Full" | "Fully Charged") || (percentage >= 99.0 && status == "Not charging")
}

#[cfg(test)]
mod tests {
    use super::finished;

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
}

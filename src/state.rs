//! The applet's small state files, under `$XDG_STATE_HOME/cosmic-applet-energy`
//! (`~/.local/state/cosmic-applet-energy` by default).
//!
//! Every write goes to a temp file that is flushed and then renamed over the
//! real one, so a crash or power cut leaves either the old contents or the
//! new, never a truncated file.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const DIR: &str = "cosmic-applet-energy";
/// The folder v0.3.0 wrote to, before the applet was renamed.
const OLD_DIR: &str = "cosmic-applet-power";
/// The only files ever moved out of the old folder.
const FILES: [&str; 2] = ["screen-on", "top-up-pending"];

fn base() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
}

/// The path of one state file.
pub fn file(name: &str) -> Option<PathBuf> {
    Some(base()?.join(DIR).join(name))
}

/// Replaces `path` with `contents` in one step: write a temp file beside it,
/// flush it to disk, rename it over `path`, then flush the folder so the
/// rename itself survives a power cut.
pub fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("state file has no folder"))?;
    fs::create_dir_all(dir)?;
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = dir.join(tmp_name);
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    if let Ok(folder) = fs::File::open(dir) {
        // Best effort: not every filesystem can sync a directory.
        let _ = folder.sync_all();
    }
    Ok(())
}

/// Brings over what a v0.3.0 install saved under the old name: a pending
/// top-up and the screen-on log. Only those two files move, and only when the
/// new folder has none of its own; the old folder itself is left in place.
pub fn migrate() {
    if let Some(base) = base() {
        migrate_in(&base);
    }
}

fn migrate_in(base: &Path) {
    let (old, new) = (base.join(OLD_DIR), base.join(DIR));
    for name in FILES {
        let (from, to) = (old.join(name), new.join(name));
        if !from.is_file() || to.exists() {
            continue;
        }
        match fs::create_dir_all(&new).and_then(|()| fs::rename(&from, &to)) {
            Ok(()) => log::info!("moved {} to {}", from.display(), to.display()),
            Err(e) => log::warn!("could not move {}: {e}", from.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cosmic-applet-energy-state-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_write_replaces_the_whole_file_and_leaves_no_temp() {
        let base = temp_base("atomic");
        let path = base.join(DIR).join("top-up-pending");
        write_atomic(&path, "active 70 80").unwrap();
        write_atomic(&path, "restoring 70 80").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "restoring 70 80");
        assert!(!base.join(DIR).join("top-up-pending.tmp").exists());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn old_state_moves_over_once_without_clobbering_new_state() {
        let base = temp_base("migrate");
        let old = base.join(OLD_DIR);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("top-up-pending"), "active").unwrap();
        fs::write(old.join("screen-on"), "old").unwrap();
        fs::write(old.join("unrelated"), "stays").unwrap();
        let new = base.join(DIR);
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("screen-on"), "new").unwrap();

        migrate_in(&base);

        assert_eq!(
            fs::read_to_string(new.join("top-up-pending")).unwrap(),
            "active"
        );
        assert!(!old.join("top-up-pending").exists());
        // The new log wins; the old one is left where it was.
        assert_eq!(fs::read_to_string(new.join("screen-on")).unwrap(), "new");
        assert!(old.join("screen-on").exists());
        assert!(old.join("unrelated").exists());
        assert!(!new.join("unrelated").exists());
        fs::remove_dir_all(&base).unwrap();
    }
}

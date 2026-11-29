use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub const APP_DIR: &str = "AttendFlowDesktop";
pub const LEGACY_DIR: &str = "zoom-companion";

pub fn local_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join(APP_DIR))
}

pub fn roaming_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join(APP_DIR))
}

/// Move the legacy folder into place if the new folder does not exist.
pub fn migrate_in(base: &Path) -> io::Result<Option<(PathBuf, PathBuf)>> {
    let new = base.join(APP_DIR);
    match std::fs::symlink_metadata(&new) {
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let old = base.join(LEGACY_DIR);
    match std::fs::metadata(&old) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    std::fs::rename(&old, &new)?;
    Ok(Some((old, new)))
}

#[derive(Debug)]
pub struct MigrateError {
    pub old: PathBuf,
    pub new: PathBuf,
    pub source: io::Error,
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Could not move your AttendFlow Desktop data from {} to {}: {}. Close AttendFlow Desktop and any attendflow-cli or zoom-companion window, then start it again.", self.old.display(), self.new.display(), self.source)
    }
}

impl std::error::Error for MigrateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Migrate both per-user data roots when their environment variables are set.
pub fn migrate_legacy() -> Result<Vec<(PathBuf, PathBuf)>, MigrateError> {
    let mut moved = Vec::new();
    for key in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(base) = std::env::var_os(key) {
            let base = PathBuf::from(base);
            match migrate_in(&base) {
                Ok(Some(paths)) => moved.push(paths),
                Ok(None) => {}
                Err(source) => return Err(MigrateError { old: base.join(LEGACY_DIR), new: base.join(APP_DIR), source }),
            }
        }
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn temp() -> PathBuf {
        let path = std::env::temp_dir().join(format!("attendflow-paths-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn moves_old_folder_and_preserves_file() {
        let base = temp();
        let old = base.join(LEGACY_DIR);
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("data.db"), b"preserved").unwrap();
        assert_eq!(migrate_in(&base).unwrap(), Some((old.clone(), base.join(APP_DIR))));
        assert!(!old.exists());
        assert_eq!(std::fs::read(base.join(APP_DIR).join("data.db")).unwrap(), b"preserved");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn existing_old_and_new_are_untouched() {
        let base = temp();
        std::fs::create_dir(base.join(LEGACY_DIR)).unwrap();
        std::fs::write(base.join(LEGACY_DIR).join("old"), b"old").unwrap();
        std::fs::create_dir(base.join(APP_DIR)).unwrap();
        std::fs::write(base.join(APP_DIR).join("new"), b"new").unwrap();
        assert_eq!(migrate_in(&base).unwrap(), None);
        assert_eq!(std::fs::read(base.join(LEGACY_DIR).join("old")).unwrap(), b"old");
        assert_eq!(std::fs::read(base.join(APP_DIR).join("new")).unwrap(), b"new");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn neither_folder_does_not_create_anything() {
        let base = temp();
        std::fs::remove_dir(&base).unwrap();
        assert_eq!(migrate_in(&base).unwrap(), None);
        assert!(!base.exists());
    }

    #[test]
    fn new_folder_only_is_untouched() {
        let base = temp();
        std::fs::create_dir(base.join(APP_DIR)).unwrap();
        assert_eq!(migrate_in(&base).unwrap(), None);
        assert!(base.join(APP_DIR).is_dir());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn open_exclusive_file_prevents_move_without_damage() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = temp();
        let old = base.join(LEGACY_DIR);
        std::fs::create_dir(&old).unwrap();
        let file_path = old.join("held.bin");
        std::fs::write(&file_path, b"held").unwrap();
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file_path).unwrap();
        assert!(migrate_in(&base).is_err());
        assert!(old.is_dir());
        assert!(!base.join(APP_DIR).exists());
        drop(_held);
        assert_eq!(std::fs::read(file_path).unwrap(), b"held");
        std::fs::remove_dir_all(base).unwrap();
    }
}

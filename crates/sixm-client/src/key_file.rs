//! Keeping a player key in a file, so the player keeps the same `key:`
//! identifier from one run to the next.
//!
//! The file holds the secret half as 64 hex digits. Whoever copies it can
//! join as this player, so it is created readable by its owner only where the
//! system allows it.

use std::io::{self, Write};
use std::path::Path;

use sixm_protocol::identity::{from_hex, to_hex, Identity};

/// The key in `path`, or a new one written there when the file does not exist.
pub fn load_or_create(path: &Path) -> io::Result<Identity> {
    match load(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match create(path) {
            // Another process made it first: use theirs.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => load(path),
            other => other,
        },
        other => other,
    }
}

/// The key in `path`.
pub fn load(path: &Path) -> io::Result<Identity> {
    let text = std::fs::read_to_string(path)?;
    let secret = from_hex::<32>(text.trim()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a SixM player key", path.display()),
        )
    })?;
    Ok(Identity::from_secret(&secret))
}

fn create(path: &Path) -> io::Result<Identity> {
    let identity = Identity::generate().map_err(io::Error::other)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    let written = file
        .write_all(format!("{}\n", to_hex(&identity.secret())).as_bytes())
        .and_then(|()| file.sync_all());
    if let Err(e) = written {
        // Never leave a half-written key behind: the next run would refuse it.
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sixm-key-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_new_key_is_created_once_and_read_back_the_same() {
        let dir = scratch("same");
        let path = dir.join("nested").join("player.key");
        let first = load_or_create(&path).unwrap();
        let again = load_or_create(&path).unwrap();
        assert_eq!(first.identifier(), again.identifier());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim().len(), 64);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_is_not_a_key_is_refused_and_left_alone() {
        let dir = scratch("bad");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("player.key");
        std::fs::write(&path, "not a key").unwrap();
        let error = load_or_create(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a key");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_new_key_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        let path = dir.join("player.key");
        load_or_create(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }
}

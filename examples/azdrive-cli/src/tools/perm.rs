//! Files that hold a secret: read with a cap, checked for their mode, written with mode 0600 in a
//! folder of mode 0700. On Windows the mode is not checked: the folder of the user is private.

use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

use super::exit::{Failure, CANNOT_CREATE, CONFIG, IO, REFUSED};

/// Reads at most `max` bytes of a file.
///
/// # Errors
///
/// A failure (2) for a file that is not there, one that is over the cap, and one that is a folder;
/// (74) for a read error.
pub fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, Failure> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::new(
                REFUSED,
                "file-missing",
                format!("{} is not there", path.display()),
            ));
        }
        Err(e) => return Err(Failure::io(&path.display().to_string(), &e)),
    };
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Failure::io(&path.display().to_string(), &e))?;
    if bytes.len() as u64 > max {
        return Err(Failure::new(
            REFUSED,
            "file-too-big",
            format!("{} is larger than {max} bytes, the most this command reads", path.display()),
        ));
    }
    Ok(bytes)
}

#[cfg(unix)]
fn mode_of(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).ok().map(|m| m.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(_path: &Path) -> Option<u32> {
    None
}

/// A file that holds a secret must not be readable by group or others.
///
/// # Errors
///
/// A failure (78, `file-too-open`) that says what to run.
pub fn check_private(path: &Path, what: &str) -> Result<(), Failure> {
    match mode_of(path) {
        Some(mode) if mode & 0o077 != 0 => Err(Failure::config(
            "file-too-open",
            format!(
                "{} is readable by others (mode {mode:03o}): {what}. Run: chmod 600 {}",
                path.display(),
                path.display()
            ),
        )),
        _ => Ok(()),
    }
}

/// A file that holds no secret must not be writable by group or others.
///
/// # Errors
///
/// A failure (78, `file-too-open`).
pub fn check_not_writable(path: &Path, what: &str) -> Result<(), Failure> {
    match mode_of(path) {
        Some(mode) if mode & 0o022 != 0 => Err(Failure::config(
            "file-too-open",
            format!(
                "{} can be changed by others (mode {mode:03o}): {what}. Run: chmod go-w {}",
                path.display(),
                path.display()
            ),
        )),
        _ => Ok(()),
    }
}

/// Makes the folder (and its parents) with mode 0700 where it is new.
///
/// # Errors
///
/// A failure (74).
pub fn make_private_dir(dir: &Path) -> Result<(), Failure> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| Failure::io(&dir.display().to_string(), &e))?;
    set_mode(dir, 0o700)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), Failure> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| Failure::io(&path.display().to_string(), &e))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), Failure> {
    Ok(())
}

/// Writes a file with the mode (0600 for a secret, 0644 for a public key). The bytes go to a
/// file next to it and are renamed, so a reader sees the old file or the new one. With
/// `replace` false an existing file is never touched.
///
/// # Errors
///
/// A failure (73, `exists`) when the file is there and `replace` is false; (74) for an error of
/// the disk.
pub fn write_file(path: &Path, bytes: &[u8], mode: u32, replace: bool) -> Result<(), Failure> {
    if !replace && path.exists() {
        return Err(Failure::new(
            CANNOT_CREATE,
            "exists",
            format!("{} is there already. It is not replaced without --force", path.display()),
        ));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        make_private_dir(parent)?;
    }
    let name = path
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().to_string());
    let temp = path.with_file_name(format!(".{name}.azdrive-tmp-{}", std::process::id()));
    let result = (|| -> Result<(), Failure> {
        let mut file = open_new(&temp, mode).map_err(|e| Failure::io(&temp.display().to_string(), &e))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| Failure::io(&temp.display().to_string(), &e))?;
        drop(file);
        if !replace && path.exists() {
            return Err(Failure::new(
                CANNOT_CREATE,
                "exists",
                format!("{} is there already", path.display()),
            ));
        }
        fs::rename(&temp, path).map_err(|e| Failure::io(&path.display().to_string(), &e))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(unix)]
fn open_new(path: &Path, mode: u32) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

#[cfg(not(unix))]
fn open_new(path: &Path, _mode: u32) -> std::io::Result<fs::File> {
    fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// The failure for a path that could not be read as a config or key: used where the caller has
/// no better word.
#[must_use]
pub fn unreadable(path: &Path, error: &std::io::Error) -> Failure {
    if error.kind() == std::io::ErrorKind::NotFound {
        Failure::new(CONFIG, "file-missing", format!("{} is not there", path.display()))
    } else {
        Failure::new(IO, "io", format!("{}: {error}", path.display()))
    }
}

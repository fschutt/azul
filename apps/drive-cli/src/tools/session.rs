//! The login of a run: which link file, the credentials it names, and the drive that opens. The
//! credential is read again on every run, so whoever refreshes the credentials file renews the
//! login of every job at once. A file that holds a secret must be mode 0600.

use std::path::{Path, PathBuf};

use azul_storage::Credentials;

use super::{
    config::{self, Settings},
    exit::{self, Failure},
    perm, Parts,
};
use crate::{
    link::{DriveLink, MAX_CREDENTIALS_BYTES, MAX_FILE_BYTES},
    upload::Handle,
};

/// The longest remote name, in bytes.
pub const REMOTE_NAME_MAX: usize = 1024;

/// What is open: the drive, and what the run may say about the login.
pub struct Session {
    pub handle: Box<dyn Handle>,
    pub link_path: PathBuf,
    pub link: DriveLink,
    /// When the credential ends, seconds since 1970.
    pub expires: Option<u64>,
}

/// The sentence and the exit status of a code the link or the credentials gave.
#[must_use]
pub fn link_failure(code: &str, path: &Path) -> Failure {
    let name = path.display();
    let (exit, why) = match code {
        "link-bad:size" => (exit::CONFIG, "is too large".to_string()),
        "link-bad:json" => (exit::CONFIG, "is not a JSON file this program reads".to_string()),
        "link-bad:version" => (exit::CONFIG, "is of a newer version than this program reads".to_string()),
        "link-bad:endpoint" => (
            exit::CONFIG,
            "names an endpoint that is not https (a drive on this computer may use http)".to_string(),
        ),
        "link-bad:region" => (exit::CONFIG, "has no usable region".to_string()),
        "link-bad:bucket" => (exit::CONFIG, "has no usable bucket name".to_string()),
        "link-bad:prefix" => (exit::CONFIG, "names a folder that is no plain path".to_string()),
        "link-bad:credentials" => (
            exit::CONFIG,
            "has no usable credentials (inline, or an absolute path in credentials_file)".to_string(),
        ),
        "credentials-missing" => (exit::CONFIG, "names a credentials file that is not there or cannot be read".to_string()),
        "credentials-expired" => (
            exit::DENIED,
            "holds credentials that have expired. Renew the credentials file".to_string(),
        ),
        "trust-unreadable" => {
            return Failure::config(
                code,
                "the `trust` section of the shared config (~/.azlin/config.json) or a certificate it names cannot be read, so no server is believed",
            )
        }
        "state-unusable" => (exit::IO, "cannot be used: the state folder cannot be made".to_string()),
        other => (exit::CONFIG, format!("cannot be used (code {other})")),
    };
    Failure::new(exit, code, format!("the link file {name} {why}"))
}

/// The link file this run reads: the one that was named, else the user's, else the computer's.
///
/// # Errors
///
/// A failure (78, `no-login`) that says what to run, and the ones of [`config::check_place`].
pub fn find_link(settings: &Settings) -> Result<PathBuf, Failure> {
    let candidates = settings.link_candidates();
    if let Some(found) = candidates.iter().find(|p| p.is_file()) {
        config::check_place(&settings.vars, found)?;
        return Ok(found.clone());
    }
    let tried = candidates
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(Failure::config(
        "no-login",
        format!(
            "there is no login on this computer (looked for {tried}). Run: azdrive login --from-link FILE, or set AZDRIVE_LINK"
        ),
    ))
}

/// Reads and checks a link file: its size, its mode, its content.
///
/// # Errors
///
/// A failure for a file that is missing or too open (2, 78), or one that is not a link (78).
pub fn read_link(path: &Path) -> Result<DriveLink, Failure> {
    let bytes = perm::read_capped(path, MAX_FILE_BYTES as u64)?;
    let link = DriveLink::parse(&bytes).map_err(|code| link_failure(&code, path))?;
    if link.credentials.is_some() {
        perm::check_private(path, "it holds the credentials")?;
    } else {
        perm::check_not_writable(path, "the link file")?;
    }
    Ok(link)
}

/// The credentials of a link now, and when they end.
///
/// # Errors
///
/// A failure (78, 77) with the sentence for the code.
pub fn credentials(link: &DriveLink, path: &Path, now: u64) -> Result<(Credentials, Option<u64>), Failure> {
    if let Some(file) = &link.credentials_file {
        let file = Path::new(file);
        if file.is_file() {
            perm::check_private(file, "it holds the credentials")?;
            if let Ok(meta) = std::fs::metadata(file) {
                if meta.len() > MAX_CREDENTIALS_BYTES as u64 {
                    return Err(link_failure("link-bad:credentials", path));
                }
            }
        }
    }
    link.credentials(now).map_err(|code| link_failure(&code, path))
}

/// Opens the drive of this run.
///
/// # Errors
///
/// A failure (78, 77, 74) from the link, the credentials or the opener.
pub fn open(settings: &Settings, parts: &Parts) -> Result<Session, Failure> {
    let link_path = find_link(settings)?;
    let link = read_link(&link_path)?;
    let (creds, expires) = credentials(&link, &link_path, parts.clock.now())?;
    let resume = settings.state_dir.join("resume");
    let handle = parts
        .opener
        .open(&link, creds, &resume)
        .map_err(|code| link_failure(&code, &link_path))?;
    Ok(Session {
        handle,
        link_path,
        link,
        expires,
    })
}

fn check_name(name: &str) -> Result<(), Failure> {
    if name.len() > REMOTE_NAME_MAX {
        return Err(Failure::new(
            exit::USAGE,
            "name-too-long",
            format!("a remote name is at most {REMOTE_NAME_MAX} bytes"),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(Failure::new(
            exit::USAGE,
            "bad-name",
            "a remote name holds no control characters".to_string(),
        ));
    }
    if name.split('/').any(|part| part == ".." || part == ".") {
        return Err(Failure::new(
            exit::USAGE,
            "bad-name",
            format!("\"{name}\" has a . or .. part. A remote name is a plain path"),
        ));
    }
    Ok(())
}

/// The key of a remote name: the prefix of the login in front, `.azlin/` refused (the drive keeps
/// its own files there), no `.` or `..` part, no control character. A leading `/` is dropped.
///
/// # Errors
///
/// A failure (64) for an empty name, a reserved one, or a bad one.
pub fn remote_key(settings: &Settings, name: &str) -> Result<String, Failure> {
    let trimmed = name.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(Failure::usage("a remote name is needed"));
    }
    let key = format!("{}{trimmed}", settings.prefix);
    if key.starts_with(".azlin/") || trimmed.starts_with(".azlin/") || key == ".azlin" {
        return Err(Failure::new(
            exit::USAGE,
            "reserved-name",
            "names that start with .azlin/ belong to the drive and are not used here".to_string(),
        ));
    }
    check_name(&key)?;
    Ok(key)
}

/// The key to list under: the prefix of the login, then the name (empty is the prefix itself).
///
/// # Errors
///
/// As [`remote_key`], except that an empty name is allowed.
pub fn remote_prefix(settings: &Settings, name: &str) -> Result<String, Failure> {
    let trimmed = name.trim_start_matches('/');
    if trimmed.is_empty() {
        return Ok(settings.prefix.clone());
    }
    remote_key(settings, trimmed)
}

/// A remote key as the user sees it: without the prefix of the login.
#[must_use]
pub fn shown<'a>(settings: &Settings, key: &'a str) -> &'a str {
    key.strip_prefix(settings.prefix.as_str()).unwrap_or(key)
}

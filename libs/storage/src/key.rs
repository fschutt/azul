//! Keys: `/`-separated names, `mail/inbox/0001.eml`; a "folder" is a prefix
//! ending in `/`. The checks here keep a key that is a path on disk inside its
//! root, and a downloaded file inside its folder.
//!
//! What one name of a key may be is one table ([`NameProblem`]): each row says what a name must
//! not hold and where that matters - on every system (the name would leave its folder or be no
//! name at all), on Windows (it would name a stream, a drive, a device or another file there),
//! or for a synced name everywhere (no common disk takes it, or it hides in a list).
//! [`check_key`] keeps any drive's keys in shape; [`check_path_key`] adds the rows of the system
//! it runs on, for a key that becomes a path on this computer's disk, and
//! [`check_path_key_on`] asks the same for another system.

pub use azlin_beneath::name::{is_windows_device_name, name_problem, windows_name_problem, NameProblem, System, NAME_MAX_BYTES};

use crate::DriveError;

fn invalid(key: &str, reason: &'static str) -> Result<(), DriveError> {
    Err(DriveError::InvalidKey {
        key: key.to_string(),
        reason,
    })
}

/// `C:/...`: a Windows drive letter and the root after it, an absolute path there. A bare
/// `C:` or `C:x` is relative to that drive's current folder; it is no absolute path, and the
/// `:` in it is refused where a key becomes a path on Windows ([`NameProblem`]).
fn has_drive_letter(key: &str) -> bool {
    let mut chars = key.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(c), Some(':'), Some('/')) if c.is_ascii_alphabetic()
    )
}

/// The shape of `key` - not absolute (`/x`, `\\server`, `C:`), no backslash or NUL, no trailing
/// `/`, no empty, `.` or `..` name - then every name of it against the rows `counts` keeps.
fn check_names(key: &str, counts: impl Fn(NameProblem) -> bool) -> Result<(), DriveError> {
    if key.is_empty() {
        return invalid(key, "it is empty");
    }
    if key.contains('\0') {
        return invalid(key, "it contains a NUL character");
    }
    if key.contains('\\') {
        return invalid(key, "it contains a backslash");
    }
    if key.starts_with('/') || has_drive_letter(key) {
        return invalid(key, "it is an absolute path");
    }
    if key.ends_with('/') {
        return invalid(key, "it names a folder, not a file");
    }
    let shape =
        |p: NameProblem| matches!(p, NameProblem::Empty | NameProblem::Dot | NameProblem::DotDot);
    for name in key.split('/') {
        if let Some(problem) = name_problem(name, |p| shape(p) || counts(p)) {
            return invalid(key, problem.reason());
        }
    }
    Ok(())
}

/// Checks a key of any drive: its shape only (no `..` or `.` name, not absolute, no backslash
/// or NUL, no empty name, no trailing `/`). A drive's key becomes a path on a disk only through
/// [`check_path_key`].
pub fn check_key(key: &str) -> Result<(), DriveError> {
    check_names(key, |_| false)
}

/// Checks a key that becomes a path on this computer's disk: [`check_key`], and every name of
/// it one this system takes as it is meant ([`NameProblem::refused_on`]) - on Windows no `:`,
/// device name, trailing dot or space, or character Windows refuses.
pub fn check_path_key(key: &str) -> Result<(), DriveError> {
    check_path_key_on(key, System::here())
}

/// [`check_path_key`] for a disk of `system`.
pub fn check_path_key_on(key: &str, system: System) -> Result<(), DriveError> {
    check_names(key, |problem| problem.refused_on(system))
}

/// `check` of a listing prefix: empty (the root), a folder (`mail/`), or a folder and the start
/// of a name (`mail/in`).
fn check_prefix_with(
    prefix: &str,
    check: fn(&str) -> Result<(), DriveError>,
) -> Result<(), DriveError> {
    if prefix.is_empty() {
        return Ok(());
    }
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    if trimmed.is_empty() {
        return invalid(prefix, "it is an absolute path");
    }
    check(trimmed).map_err(|e| match e {
        DriveError::InvalidKey { reason, .. } => DriveError::InvalidKey {
            key: prefix.to_string(),
            reason,
        },
        other => other,
    })
}

/// Checks a listing prefix of any drive as [`check_key`] checks a key.
pub fn check_prefix(prefix: &str) -> Result<(), DriveError> {
    check_prefix_with(prefix, check_key)
}

/// Checks a listing prefix of a drive whose keys are paths on this computer's disk, as
/// [`check_path_key`] checks a key.
pub fn check_path_prefix(prefix: &str) -> Result<(), DriveError> {
    check_prefix_with(prefix, check_path_key)
}

/// Checks the names of a key or a folder prefix that becomes a path on this computer's disk:
/// each one a name this system takes ([`NameProblem::refused_on`]). [`check_path_key`] and
/// [`check_path_prefix`] ask it already.
///
/// # Errors
///
/// [`DriveError::InvalidKey`] naming why.
pub fn check_local_names(key: &str) -> Result<(), DriveError> {
    let here = System::here();
    for name in key.split('/').filter(|n| !n.is_empty()) {
        if let Some(problem) = name_problem(name, |p| p.refused_on(here)) {
            return invalid(key, problem.reason());
        }
    }
    Ok(())
}

/// The folder part of a prefix: `mail/in` -> `mail/`, `mail/` -> `mail/`, `in` -> ``.
#[must_use]
pub fn folder_of(prefix: &str) -> &str {
    match prefix.rfind('/') {
        Some(i) => &prefix[..=i],
        None => "",
    }
}

/// The folder above a folder prefix: `mail/inbox/` -> `mail/`, `mail/` -> ``.
#[must_use]
pub fn parent_prefix(prefix: &str) -> String {
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    folder_of(trimmed).to_string()
}

/// The last segment of a key or folder: `mail/inbox/0001.eml` -> `0001.eml`,
/// `mail/inbox/` -> `inbox`.
#[must_use]
pub fn last_segment(key: &str) -> &str {
    let trimmed = key.strip_suffix('/').unwrap_or(key);
    match trimmed.rfind('/') {
        Some(i) => &trimmed[i + 1..],
        None => trimmed,
    }
}

/// Every folder from the root down to `prefix`, as `(name, prefix)`:
/// `mail/inbox/` -> `[("mail", "mail/"), ("inbox", "mail/inbox/")]`.
#[must_use]
pub fn folder_trail(prefix: &str) -> Vec<(String, String)> {
    let mut trail = Vec::new();
    let Some(end) = prefix.rfind('/') else {
        return trail;
    };
    let mut so_far = String::new();
    for segment in prefix[..end].split('/') {
        if segment.is_empty() {
            continue;
        }
        so_far.push_str(segment);
        so_far.push('/');
        trail.push((segment.to_string(), so_far.clone()));
    }
    trail
}

/// The local file name for a download of `key`: its last segment with path separators, control
/// characters and characters Windows refuses replaced by `_`, the dots and spaces at its end
/// dropped (Windows drops them, so `a.` and `a` would be one file), a Windows device name
/// (`CON`, `NUL.txt`, `COM1`) given a `_` before it, and cut to [`NAME_MAX_BYTES`] at a character,
/// keeping its extension. Every system gets the same name: a download may be carried to a Windows
/// computer, and a name that is a device there is a mistake here too. `None` when nothing usable
/// is left (`..`, `.`, empty).
#[must_use]
pub fn safe_file_name(key: &str) -> Option<String> {
    let name = last_segment(key);
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let mut cleaned = cleaned.trim_end_matches(['.', ' ']).to_string();
    if cleaned.trim().is_empty() {
        return None;
    }
    if NameProblem::DeviceName.holds(&cleaned) {
        cleaned.insert(0, '_');
    }
    if cleaned.len() > NAME_MAX_BYTES {
        // Cut in the stem, so the extension (what opens the file) stays.
        let (stem, extension) = match cleaned.rfind('.') {
            Some(dot) if dot > 0 && cleaned.len() - dot <= 16 => cleaned.split_at(dot),
            _ => (cleaned.as_str(), ""),
        };
        let mut end = NAME_MAX_BYTES - extension.len();
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        // The cut can end in a dot or a space, which Windows drops (`a ` and `a` would be one
        // file): they go, as they do at the end of a name that was not cut.
        let stem = stem[..end].trim_end_matches(['.', ' ']);
        cleaned = format!("{stem}{extension}");
        if cleaned.trim().is_empty() {
            return None;
        }
    }
    Some(cleaned)
}

/// The name of the local file for a download of `key` into a folder: the last name of the key when a disk of this system can hold
/// it, and [`safe_file_name`] otherwise. `None` when nothing usable is left.
///
/// Example: Windows reads `C:evil.exe` as a file on the disk `C:`, wherever the folder of the download is. There the file is
/// `C_evil.exe`.
#[must_use]
pub fn local_file_name(key: &str) -> Option<String> {
    local_file_name_on(key, System::here())
}

/// [`local_file_name`] for a system, so that the rules of Windows are tested on every one.
pub(crate) fn local_file_name_on(key: &str, system: System) -> Option<String> {
    let name = last_segment(key);
    match name_problem(name, |problem| problem.refused_on(system)) {
        None => Some(name.to_string()),
        Some(_) => safe_file_name(key),
    }
}

/// The names `keys` get in a folder on a disk that tells two keys apart only as `fold` does
/// (APFS and NTFS ignore case, APFS and HFS+ the Unicode form; `fold` is how this disk compares
/// names - or, for a folder that may move to such a disk, the strongest fold). The first key of
/// every group the fold makes one keeps its name; each later one gets ` (2)`, ` (3)`, ... before
/// its extension, the first number that is free. Every key gets a name of its own, in the order
/// given (a caller that wants the same names every run sorts first), so a copy made from the
/// keys loses none of them where two would be one file (AZ-W2).
#[must_use]
pub fn without_twins(keys: &[&str], fold: &dyn Fn(&str) -> String) -> Vec<String> {
    without_twins_keeping(keys, &[], &[], fold)
}

/// [`without_twins`] for a folder an earlier run wrote into: `kept[i]` is the name an earlier run
/// gave `keys[i]` (it keeps it, whatever order the keys come in now), and `held` are the names of
/// earlier files whose keys are not among `keys` any more (their files are still in the folder, so
/// no other key takes their names). A later twin of an earlier file gets the number, never the
/// earlier file's name - on a disk that ignores case, "Report.txt" arriving after "report.txt" was
/// copied would otherwise be written as "report.txt" and the first file copied again beside it.
/// A kept name that a fold makes one with an earlier kept name loses it, like any twin.
#[must_use]
pub fn without_twins_keeping(
    keys: &[&str],
    kept: &[Option<&str>],
    held: &[&str],
    fold: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut keeps: Vec<Option<&str>> = vec![None; keys.len()];
    for (slot, name) in keeps.iter_mut().zip(kept) {
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            if taken.insert(fold(name)) {
                *slot = Some(name);
            }
        }
    }
    for name in held {
        taken.insert(fold(name));
    }
    let mut out = Vec::with_capacity(keys.len());
    for (key, keep) in keys.iter().zip(&keeps) {
        if let Some(name) = keep {
            out.push((*name).to_string());
            continue;
        }
        let mut name = (*key).to_string();
        let mut n = 1u32;
        while !taken.insert(fold(&name)) {
            n += 1;
            name = numbered(key, n);
        }
        out.push(name);
    }
    out
}

/// `key` with ` (n)` before the extension of its last name (a leading dot is no extension).
fn numbered(key: &str, n: u32) -> String {
    let (folder, name) = key.split_at(key.rfind('/').map_or(0, |i| i + 1));
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{folder}{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{folder}{name} ({n})"),
    }
}

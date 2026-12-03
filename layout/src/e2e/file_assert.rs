//! `assert_file`: a file the app wrote under its data folder, looked at on the disk.
//!
//! ```json
//! { "op": "assert_file", "path": "data:exports/Tasks.ics", "contains": "BEGIN:VCALENDAR", "min_bytes": 100 }
//! { "op": "assert_file", "path": "data:exports/Tasks.ics", "absent": true }
//! ```
//!
//! An app that exports writes a real file: a calendar, a contact card, a note. `assert_saved_file` reads the bytes a file DIALOG recorded
//! under the mock store; this reads what lies on the disk, which is what a person who opens the export gets.
//!
//! * `path` is `data:<path>`, relative to the folder `AZ_E2E_DATA_DIR` names (`E2eSettings::data_dir`): the folder the app under test was
//!   given as its data folder. The library cannot know it, every app picks its own, so whoever starts the run says it; without it the
//!   assertion fails and says so. Anything that could leave the folder is refused before the disk is touched: a `..`, an absolute path, a NUL
//!   byte, and a path that through a symlink really leads outside it (the two checks of the builder's project folders,
//!   `project::rel_components` and `project::ensure_inside`).
//! * `contains` is a text the file holds (its bytes read as UTF-8, lossy), `min_bytes` the least size. `absent: true` says that no such file
//!   exists, and says nothing about its content.
//! * The answer has the size of the file, passing or not, and a missing file says what its folder holds instead.
//! * A file is read for `contains` only up to the read cap (`AZ_E2E_FILE_READ_CAP`, `E2eSettings::file_read_limit`): a text that is not in the
//!   part read fails, and the answer says that only a part was read. The size alone (`min_bytes`) never reads the file.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    project::{ensure_inside, rel_components},
    AssertionResult,
};

/// What the `path` of the assertion starts with: the app's data folder (`AZ_E2E_DATA_DIR`).
const DATA_PREFIX: &str = "data:";

/// The most names of a folder the answer about a missing file lists.
const LISTED_NAMES: usize = 20;

/// The most characters of a file's start a failing answer quotes.
const QUOTED_CHARS: usize = 80;

/// The value of `key` in the params of a step, `None` when it is not there or `null` (a step may spell an absent constraint as `null`).
fn given<'a>(params: &'a Value, key: &str) -> Option<&'a Value> {
    params.get(key).filter(|value| !value.is_null())
}

/// What a step asks of one file, as its params say it.
struct Wanted<'a> {
    /// The path as the scenario wrote it (`data:exports/Tasks.ics`), for the answers.
    path: &'a str,
    /// The part after `data:`: relative to the data folder.
    rel: &'a str,
    /// The file must not exist.
    absent: bool,
    /// The file is at least this many bytes.
    min_bytes: Option<u64>,
    /// The file holds this text.
    contains: Option<&'a str>,
}

impl<'a> Wanted<'a> {
    /// The ask, or why the params are no ask: a typo'd or mistyped constraint must not turn into one that holds for every file.
    fn read(params: &'a Value) -> Result<Self, String> {
        let path = match params.get("path") {
            Some(Value::String(path)) => path.as_str(),
            Some(other) => {
                return Err(format!(
                    "assert_file: 'path' must be a text like \"data:exports/Tasks.ics\", not {other}"
                ))
            }
            None => {
                return Err(
                    "assert_file: missing 'path' parameter (\"data:<path in the app's data folder>\")".to_string(),
                )
            }
        };
        let Some(rel) = path.strip_prefix(DATA_PREFIX) else {
            return Err(format!(
                "assert_file: 'path' must start with `data:` (the app's data folder), not {path:?}"
            ));
        };
        let absent = match given(params, "absent") {
            None => false,
            Some(Value::Bool(absent)) => *absent,
            Some(other) => return Err(format!("assert_file: 'absent' must be true or false, not {other}")),
        };
        let min_bytes = match given(params, "min_bytes") {
            None => None,
            Some(bytes) => Some(bytes.as_u64().ok_or_else(|| {
                format!("assert_file: 'min_bytes' must be a whole number of bytes, not {bytes}")
            })?),
        };
        let contains = match given(params, "contains") {
            None => None,
            Some(Value::String(text)) if text.is_empty() => {
                return Err("assert_file: 'contains' is empty: it would hold for every file".to_string())
            }
            Some(Value::String(text)) => Some(text.as_str()),
            Some(other) => return Err(format!("assert_file: 'contains' must be a text, not {other}")),
        };
        if absent && (min_bytes.is_some() || contains.is_some()) {
            return Err(
                "assert_file: 'absent' says there is no file, so it cannot say what is in it ('contains', 'min_bytes')"
                    .to_string(),
            );
        }
        Ok(Self { path, rel, absent, min_bytes, contains })
    }
}

/// `assert_file` for the params of a step: the file `path` names under `data_dir` (`AZ_E2E_DATA_DIR`) is there and holds what the step says, or
/// is not there when it says `absent`. `read_cap` is the most bytes of the file read to look for `contains`.
pub(super) fn assert_file(params: &Value, data_dir: Option<&Path>, read_cap: u64) -> AssertionResult {
    let wanted = match Wanted::read(params) {
        Ok(wanted) => wanted,
        Err(why) => return AssertionResult::fail(why),
    };
    let (root, file) = match locate(&wanted, data_dir) {
        Ok(place) => place,
        Err(why) => return AssertionResult::fail(why),
    };
    if wanted.absent {
        check_absent(&wanted, &file)
    } else {
        check_present(&wanted, &root, &file, read_cap)
    }
}

/// `(the data folder as the disk spells it, the file inside it)`, or why the path names no file inside the data folder.
fn locate(wanted: &Wanted<'_>, data_dir: Option<&Path>) -> Result<(PathBuf, PathBuf), String> {
    let Some(dir) = data_dir else {
        return Err("assert_file: no data folder is set: start the app with AZ_E2E_DATA_DIR=<the folder it was given as its data folder>, \
                    the `data:` of 'path'"
            .to_string());
    };
    let root = dir.canonicalize().map_err(|why| {
        format!(
            "assert_file: the data folder {} (AZ_E2E_DATA_DIR) cannot be read: {why}",
            dir.display()
        )
    })?;
    let refused = |why: String| format!("assert_file: {} is refused: {why}", wanted.path);
    let parts = rel_components(wanted.rel).map_err(refused)?;
    if parts.is_empty() {
        return Err(format!(
            "assert_file: {} names the data folder itself, not a file in it",
            wanted.path
        ));
    }
    let mut file = root.clone();
    file.extend(parts);
    ensure_inside(&root, &file, wanted.rel).map_err(refused)?;
    Ok((root, file))
}

/// `absent`: nothing, not even a link, lies at the path.
fn check_absent(wanted: &Wanted<'_>, file: &Path) -> AssertionResult {
    match std::fs::symlink_metadata(file) {
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
            AssertionResult::pass(format!("{} is absent", wanted.path))
        }
        Err(why) => AssertionResult::fail(format!(
            "assert_file: cannot tell whether {} exists: {why}",
            wanted.path
        )),
        Ok(meta) => AssertionResult::fail_with(
            format!("assert_file: {} exists", wanted.path),
            "absent",
            describe(&meta),
        ),
    }
}

/// The file is there, at least `min_bytes` long, and holds `contains`.
fn check_present(wanted: &Wanted<'_>, root: &Path, file: &Path, read_cap: u64) -> AssertionResult {
    let meta = match std::fs::metadata(file) {
        Ok(meta) => meta,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
            return AssertionResult::fail_with(
                format!("assert_file: {} does not exist", wanted.path),
                "a file",
                format!("nothing there; {}", neighbours(root, file)),
            )
        }
        Err(why) => {
            return AssertionResult::fail(format!("assert_file: cannot read {}: {why}", wanted.path))
        }
    };
    // A folder, a pipe, a device: not something to open, and opening a pipe waits for ever.
    if !meta.is_file() {
        return AssertionResult::fail_with(
            format!("assert_file: {} is not a file", wanted.path),
            "a file",
            describe(&meta),
        );
    }
    let len = meta.len();
    if let Some(least) = wanted.min_bytes {
        if len < least {
            return AssertionResult::fail_with(
                format!("assert_file: {} is shorter than 'min_bytes'", wanted.path),
                format!(">= {least} bytes"),
                format!("{len} bytes"),
            );
        }
    }
    let Some(needle) = wanted.contains else {
        return AssertionResult::pass(format!("{} is {len} bytes", wanted.path));
    };
    let head = match read_head(file, read_cap) {
        Ok(head) => head,
        Err(why) => {
            return AssertionResult::fail(format!("assert_file: cannot read {}: {why}", wanted.path))
        }
    };
    let text = String::from_utf8_lossy(&head);
    if text.contains(needle) {
        return AssertionResult::pass(format!("{} is {len} bytes and contains {needle:?}", wanted.path));
    }
    let partial = u64::try_from(head.len()).is_ok_and(|read| len > read);
    let (message, size) = if partial {
        (
            format!(
                "assert_file: {} does not contain the text in the part read (the read cap: AZ_E2E_FILE_READ_CAP, 0 reads the whole file)",
                wanted.path
            ),
            format!("{len} bytes, the first {} read", head.len()),
        )
    } else {
        (
            format!("assert_file: {} does not contain the text", wanted.path),
            format!("{len} bytes"),
        )
    };
    let start: String = text.chars().take(QUOTED_CHARS).collect();
    AssertionResult::fail_with(message, format!("{needle:?}"), format!("{size}, starting {start:?}"))
}

/// The first `cap` bytes of `file`.
fn read_head(file: &Path, cap: u64) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(file)?.take(cap).read_to_end(&mut head)?;
    Ok(head)
}

/// What a path that is not a file is, for an answer.
fn describe(meta: &std::fs::Metadata) -> String {
    if meta.is_dir() {
        "a folder".to_string()
    } else if meta.is_file() {
        format!("a file of {} bytes", meta.len())
    } else {
        "something that is no file".to_string()
    }
}

/// What the nearest existing folder above `file` holds (up to [`LISTED_NAMES`] names), for the answer about a file that is not there: the usual
/// cause is a name that differs by a letter, or a folder the app never made.
fn neighbours(root: &Path, file: &Path) -> String {
    let folder = file.ancestors().skip(1).find(|dir| dir.is_dir()).unwrap_or(root);
    let inside = folder
        .strip_prefix(root)
        .map_or_else(|_| String::new(), |rel| rel.to_string_lossy().replace('\\', "/"));
    let shown = if inside.is_empty() {
        DATA_PREFIX.to_string()
    } else {
        format!("{DATA_PREFIX}{inside}/")
    };
    let mut names: Vec<String> = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(why) => return format!("{shown} cannot be listed: {why}"),
    };
    if names.is_empty() {
        return format!("{shown} is empty");
    }
    names.sort();
    let more = names.len().saturating_sub(LISTED_NAMES);
    names.truncate(LISTED_NAMES);
    let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{shown} holds {}{tail}", names.join(", "))
}

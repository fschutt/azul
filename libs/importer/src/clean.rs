//! Names, ids and dates from an export, made safe.

use azul_appkit::phrase::Phrase;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};

use crate::{
    limits::{MAX_PATH_BYTES, MAX_PATH_DEPTH},
    model::Service,
};

/// The path of an archive's entry as `/`-joined names, or `None` when it is no path inside the archive: absolute, a drive letter, a `..`,
/// a NUL, too long or too deep. A backslash is a separator (archives made on Windows).
#[must_use]
pub fn entry_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES || raw.contains('\0') {
        return None;
    }
    let path = raw.replace('\\', "/");
    if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut names: Vec<&str> = Vec::new();
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => return None,
            name => names.push(name),
        }
    }
    if names.is_empty() || names.len() > MAX_PATH_DEPTH {
        return None;
    }
    Some(names.join("/"))
}

/// One name of a file or folder every system takes: control characters and the ones Windows refuses become `_`, no dot at the start (a
/// hidden file), no dot or space at the end, no device name, at most 120 characters with the extension kept.
#[must_use]
pub fn file_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .filter(|c| !matches!(u32::from(*c), 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2069 | 0xfeff))
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.starts_with('.') {
        out = format!("_{}", out.trim_start_matches('.'));
    }
    let (stem, ext) = split_ext(&out);
    let (stem, ext) = (stem.to_string(), ext.to_string());
    let room = 120usize.saturating_sub(ext.chars().count() + 1);
    let short: String = stem.chars().take(room).collect();
    let mut name = if ext.is_empty() { short } else { format!("{}.{ext}", short.trim_end()) };
    let upper = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT")) && upper.ends_with(|c: char| c.is_ascii_digit()));
    if device {
        name.insert(0, '_');
    }
    // 120 characters can be 480 bytes; a file system holds 255
    while name.len() > 240 {
        let (stem, ext) = split_ext(&name);
        let cut: String = stem.chars().take(stem.chars().count().saturating_sub(8)).collect();
        if cut.is_empty() {
            return String::from("_");
        }
        name = if ext.is_empty() { cut } else { format!("{cut}.{ext}") };
    }
    if name.is_empty() {
        String::from("_")
    } else {
        name
    }
}

/// `photo.jpg` as (`photo`, `jpg`); an extension is 1 to 10 letters or digits.
#[must_use]
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && (1..=10).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) => {
            (stem, ext)
        }
        _ => (name, ""),
    }
}

/// The extension in lower case.
#[must_use]
pub fn extension(name: &str) -> String {
    split_ext(name).1.to_ascii_lowercase()
}

/// The last name of a path.
#[must_use]
pub fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The path without its last name.
#[must_use]
pub fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// A notebook's name as AzNotes takes one: no `/`, no dot at the start, not `assets`, at most 80 characters.
#[must_use]
pub fn notebook_name(name: &str) -> String {
    let name = file_name(name);
    let short: String = name.chars().take(80).collect();
    let short = short.trim();
    match short {
        "" | "_" => String::from("Notes"),
        "assets" => String::from("Assets"),
        name => name.to_string(),
    }
}

/// One line of text: no control characters, no line breaks, spaces single, at most `max` characters.
#[must_use]
pub fn line(text: &str, max: usize) -> String {
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    let joined = words.join(" ");
    if joined.chars().count() <= max {
        return joined;
    }
    let mut cut: String = joined.chars().take(max.saturating_sub(1)).collect();
    cut.push('\u{2026}');
    cut
}

/// A title of at most `max` characters, and the full one when it had to be shortened.
#[must_use]
pub fn title(text: &str, max: usize) -> (String, Option<String>) {
    let full = line(text, usize::MAX);
    if full.chars().count() <= max {
        (full, None)
    } else {
        (line(text, max), Some(full))
    }
}

/// Text without control characters except line breaks and tabs; CRLF and CR become LF.
#[must_use]
pub fn text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect()
}

/// The id of the item `source_id` of `service` in the kind `kind` ("note", "task"): the same for the same item in every export, so a
/// second import finds what the first one made. A UUID in the form the apps mint (version 4), from a SHA-256.
#[must_use]
pub fn stable_id(kind: &str, service: Service, source_id: &str) -> String {
    let hash = azul_storage::sigv4::sha256_hex(format!("azlin-import/1\n{kind}\n{}\n{source_id}", service.slug()).as_bytes());
    let word = |at: usize| u64::from_str_radix(hash.get(at..at + 16).unwrap_or("0"), 16).unwrap_or(0);
    azul_storage::ids::uuid_from_words(word(0), word(16))
}

/// Seconds since 1970 as the local wall clock (the apps' tasks hold wall-clock times).
#[must_use]
pub fn local(unix: u64) -> Option<NaiveDateTime> {
    let at = i64::try_from(unix).ok()?;
    Local.timestamp_opt(at, 0).single().map(|t| t.naive_local())
}

/// A UTC moment as the local wall clock.
#[must_use]
pub fn utc_to_local(at: NaiveDateTime) -> NaiveDateTime {
    Utc.from_utc_datetime(&at).with_timezone(&Local).naive_local()
}

/// An RFC 3339 moment (`2026-12-19T03:16:00.000Z`) as seconds since 1970; `None` for one before 1970.
#[must_use]
pub fn rfc3339(text: &str) -> Option<u64> {
    let at = DateTime::parse_from_rfc3339(text.trim()).ok()?;
    u64::try_from(at.timestamp()).ok()
}

/// A plausible moment: 1970 to 2100. A date out of it is a broken field, not a date.
#[must_use]
pub fn plausible(unix: u64) -> Option<u64> {
    (unix > 0 && unix < 4_102_444_800).then_some(unix)
}

/// The names of the messages a phrase can hold: a guard for the resources' test.
#[must_use]
pub fn key_of(phrase: &Phrase) -> &str {
    &phrase.key
}

#[cfg(test)]
#[path = "clean_test.rs"]
mod clean_test;

//! What a version of a file was made from. Every file the apps write into a shared folder carries its own
//! id and the ids of the versions it was made from, newest first: `"made": "<own> <from> <from> ..."` in a
//! JSON file, the property `X-AZLIN-MADE` in a vCard. Two versions side by side then say what they are to
//! each other ([`relate`]): one made from the other, or both made from a third one, which is the base of
//! their merge. No clock is asked.
//!
//! A file without the line was written by another program. One whose line does not fit its text was changed
//! by another program after an app wrote it: it is a version made from the one the line names.

use azul_storage::sigv4::sha256_hex;

use crate::content_line::fold;

/// The most ids a line names: older ones are forgotten.
const MOST: usize = 24;
/// The hex digits of an id.
const DIGITS: usize = 12;
/// The key of a JSON file's line, and the property of a vCard's.
const JSON_KEY: &str = "\"made\"";
/// The vCard property ([`crate::content_line`] reads it as any other; a contact does not keep it).
pub const VCARD_PROPERTY: &str = "X-AZLIN-MADE";

/// A version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Its id: no other version has it, not even one with the same text made from others.
    pub id: String,
    /// The id of its text alone (a version without a line is known by it).
    pub text: String,
    /// The versions it was made from, newest first.
    pub from: Vec<String>,
    /// It says what it was made from.
    pub says: bool,
}

/// What a version `theirs` is to the version `known`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// The same text.
    Same,
    /// Made from `known`: it is newer.
    Newer,
    /// `known` was made from it: it says nothing new.
    Older,
    /// Neither was made from the other.
    Beside,
    /// `theirs` does not say (another program wrote it).
    Unsaid,
}

fn digest(text: &str) -> String {
    let mut hash = sha256_hex(text.as_bytes());
    hash.truncate(DIGITS);
    hash
}

fn is_vcard(text: &str) -> bool {
    text.get(..11).is_some_and(|start| start.eq_ignore_ascii_case("BEGIN:VCARD"))
}

/// The text without its line, and what the line says.
fn split(text: &str) -> (String, Option<String>) {
    let mut rest = String::with_capacity(text.len());
    let mut said: Option<String> = None;
    if is_vcard(text) {
        let mut inside = false;
        for line in text.split_inclusive('\n') {
            if inside && line.starts_with([' ', '\t']) {
                if let Some(said) = &mut said {
                    said.push_str(line[1..].trim_end_matches(['\r', '\n']));
                }
                continue;
            }
            inside = false;
            let name = line.split([':', ';']).next().unwrap_or_default();
            if name.eq_ignore_ascii_case(VCARD_PROPERTY) {
                inside = true;
                let value = line.split_once(':').map_or("", |(_, value)| value);
                said = Some(value.trim_end_matches(['\r', '\n']).to_string());
                continue;
            }
            rest.push_str(line);
        }
        return (rest, said);
    }
    for line in text.split_inclusive('\n') {
        let value = line
            .trim_start()
            .strip_prefix(JSON_KEY)
            .and_then(|v| v.trim_start().strip_prefix(':'))
            .and_then(|v| v.trim_start().strip_prefix('"'));
        match value {
            // The line stands alone, as `write` puts it.
            Some(value) if said.is_none() && value.trim_end().ends_with("\",") => {
                said = value.split('"').next().map(str::to_string);
            }
            _ => rest.push_str(line),
        }
    }
    (rest, said)
}

/// The text of a file without its line.
#[must_use]
pub fn text_of(bytes: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) => split(text).0.into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

/// The version a file is.
#[must_use]
pub fn version_of(bytes: &[u8]) -> Version {
    let text = String::from_utf8_lossy(bytes);
    let (rest, said) = split(&text);
    let text = format!("t{}", digest(&rest));
    let ids: Vec<String> = said
        .iter()
        .flat_map(|s| s.split_ascii_whitespace())
        .filter(|id| (DIGITS..=DIGITS + 1).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .take(MOST + 1)
        .map(str::to_string)
        .collect();
    let Some((own, from)) = ids.split_first() else {
        return Version { id: text.clone(), text, from: Vec::new(), says: false };
    };
    if *own == own_id(&rest, from) {
        return Version { id: own.clone(), text, from: from.to_vec(), says: true };
    }
    // Changed by another program since: made from the version the line names.
    Version { id: own_id(&rest, &ids), text, from: ids, says: true }
}

fn own_id(rest: &str, from: &[String]) -> String {
    digest(&format!("{rest}\n{}", from.join(" ")))
}

/// The ids a version made from `v` names: `v`, then what `v` was made from.
#[must_use]
pub fn line_of(v: &Version) -> Vec<String> {
    std::iter::once(v.id.clone()).chain(v.from.iter().cloned()).collect()
}

/// Two lines as one, the same whichever is first: newest first on both sides, each id once.
#[must_use]
pub fn join(x: &[String], y: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in 0..x.len().max(y.len()) {
        let mut pair: Vec<&String> = x.get(n).into_iter().chain(y.get(n)).collect();
        pair.sort();
        for id in pair {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
    }
    out.truncate(MOST);
    out
}

/// `bytes` with the line of a version made from `from`. A file that is neither JSON nor a vCard (or JSON on
/// one line) has no place for it and stays as it is.
#[must_use]
pub fn write(bytes: &[u8], from: &[String]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };
    let (rest, _) = split(text);
    let from = &from[..from.len().min(MOST)];
    let ids: Vec<String> = std::iter::once(own_id(&rest, from)).chain(from.iter().cloned()).collect();
    let ids = ids.join(" ");
    if is_vcard(&rest) {
        let Some(end) = rest.to_ascii_uppercase().find("END:VCARD") else {
            return bytes.to_vec();
        };
        return format!("{}{}\r\n{}", &rest[..end], fold(&format!("{VCARD_PROPERTY}:{ids}")), &rest[end..]).into_bytes();
    }
    match rest.strip_prefix("{\n") {
        Some(body) if body.trim() != "}" => format!("{{\n  {JSON_KEY}: \"{ids}\",\n{body}").into_bytes(),
        _ => bytes.to_vec(),
    }
}

impl Version {
    /// Whether a line names this version.
    #[must_use]
    pub fn is_in(&self, line: &[String]) -> bool {
        line.iter().any(|id| *id == self.id || *id == self.text)
    }
}

/// What `theirs` is to `known`.
#[must_use]
pub fn relate(theirs: &Version, known: &Version) -> Relation {
    if theirs.id == known.id || theirs.text == known.text {
        Relation::Same
    } else if known.is_in(&theirs.from) {
        Relation::Newer
    } else if !theirs.says {
        Relation::Unsaid
    } else if theirs.is_in(&known.from) {
        Relation::Older
    } else {
        Relation::Beside
    }
}

#[cfg(test)]
#[path = "lineage_test.rs"]
mod lineage_test;

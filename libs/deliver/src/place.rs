//! The path of a folder as a drop carries it: `Sent`, `Archive`, `Projects/2026`.
//!
//! A folder with a role has the drive's own name of that role, whatever the server or its language calls
//! it. The others have their names, joined by `/`. A name can hold any character, so the three things that
//! would change the path are written as `%XX`: a `/` in a name, a `.` at its start (the drive hides such
//! names), and a `%` that two hexadecimal digits follow. [`steps_of`] reads the path back.

/// The deepest folder that is read.
pub const MAX_DEPTH: usize = 16;

/// The roles that have a name of their own in the drive.
static NAMED: [(&str, &str); 4] = [
    ("inbox", "Inbox"),
    ("junk", "Spam"),
    ("sent", "Sent"),
    ("archive", "Archive"),
];

fn hex_pair(bytes: &[u8]) -> Option<u8> {
    let text = std::str::from_utf8(bytes.get(..2)?).ok()?;
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(text, 16).ok()
}

/// One name as a part of a path. `None` for a name that cannot be one (empty, a control character).
fn part_of(name: &str) -> Option<String> {
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::with_capacity(name.len());
    for (at, c) in name.char_indices() {
        let after = name.as_bytes().get(at + 1..).unwrap_or(&[]);
        match c {
            '/' => out.push_str("%2F"),
            '.' if at == 0 => out.push_str("%2E"),
            '%' if hex_pair(after).is_some() => out.push_str("%25"),
            c => out.push(c),
        }
    }
    Some(out)
}

fn name_of(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(b) = bytes.get(at) {
        match (*b, hex_pair(bytes.get(at + 1..).unwrap_or(&[]))) {
            (b'%', Some(value)) => {
                out.push(value);
                at += 3;
            }
            (b, _) => {
                out.push(b);
                at += 1;
            }
        }
    }
    String::from_utf8(out)
        .ok()
        .filter(|n| !n.is_empty() && !n.chars().any(char::is_control))
}

/// The path of a folder from the role and the name of each step, the outermost first. `None` when a
/// name cannot be written: its messages are then copied as mail of the Inbox.
#[must_use]
pub fn path_of(steps: &[(&str, &str)]) -> Option<String> {
    let parts: Option<Vec<String>> = steps
        .iter()
        .map(|(role, name)| {
            NAMED
                .iter()
                .find(|(r, _)| r == role)
                .map(|(_, own)| (*own).to_string())
                .or_else(|| part_of(name))
        })
        .collect();
    parts.map(|p| p.join("/")).filter(|p| !p.is_empty())
}

/// The steps of a path, the outermost first: the role a step has, and its name. A name of the drive
/// has its role only as the first step. `None` for a text that is no path.
#[must_use]
pub fn steps_of(path: &str) -> Option<Vec<(Option<&'static str>, String)>> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > MAX_DEPTH {
        return None;
    }
    parts
        .into_iter()
        .enumerate()
        .map(|(at, part)| {
            let role = NAMED
                .iter()
                .find(|(_, own)| at == 0 && *own == part)
                .map(|(role, _)| *role);
            name_of(part).map(|name| (role, name))
        })
        .collect()
}

#[cfg(test)]
#[path = "place_test.rs"]
mod place_test;

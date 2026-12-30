//! The settings of git as data: what stands in the `config` of a repository, and what `git config --list -z` prints. Nobody obeys what stands there. Whoever
//! needs a value takes it out by its name, for example the address of a remote. A setting that names a program (`filter.lfs.clean`) stays a text.
//!
//! An `include.path` is not followed: it can name any file of the machine.

use std::{collections::HashMap, fmt, ops::Deref, sync::Arc};

/// The longest name of a section and of a part. A part can be a path or an address. Names are compared at every look for a setting.
const LONGEST_NAME: usize = 4_096;
/// The most settings of one file. A repository with 20,000 branches that an editor has written its notes for stays below it.
const MOST_SETTINGS: usize = 100_000;

/// What stands above settings: `remote` or `origin` of `[remote "origin"]`. All settings below one line have the same text and not a copy each, because a file
/// of 1 MB can have one name of 500 KB with 260,000 short lines below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared(Arc<str>);

impl Shared {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for Shared {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for Shared {
    fn from(text: String) -> Shared {
        Shared(text.into())
    }
}

impl From<&str> for Shared {
    fn from(text: &str) -> Shared {
        Shared(text.into())
    }
}

impl PartialEq<&str> for Shared {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl fmt::Display for Shared {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(self)
    }
}

/// One `name = value` below `[section "part"]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    /// In small letters.
    pub section: Shared,
    pub part: Option<Shared>,
    /// In small letters.
    pub name: String,
    /// `None`: the name stands alone, which means true.
    pub value: Option<String>,
}

impl Setting {
    /// `None`: it is neither on nor off.
    pub fn is_on(&self) -> Option<bool> {
        match self.value.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None | Some("true" | "yes" | "on" | "1") => Some(true),
            Some("" | "false" | "no" | "off" | "0") => Some(false),
            Some(_) => None,
        }
    }
}

/// Settings in the order in which they were read: of two for one thing the later one counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings(pub Vec<Setting>);

/// What makes a text no settings file, and the number of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub line: usize,
    pub what: Wrong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    /// `[` without a name or without its end.
    Section,
    LongName,
    /// A line outside of a section, or one that begins with no letter.
    Name,
    /// A quote without its end, or `\` before a sign that has no meaning there.
    Value,
    TooMany,
}

impl fmt::Display for Fault {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.what {
            Wrong::Section => "no name of a section",
            Wrong::LongName => "the name of a section is too long",
            Wrong::Name => "no name of a setting",
            Wrong::Value => "a value that does not end or is no text",
            Wrong::TooMany => "more settings than a repository has",
        };
        write!(to, "line {}: {what}", self.line)
    }
}

/// The signs that git takes for blanks. A wider rule could trim a value where git does not.
fn is_blank(sign: char) -> bool {
    matches!(sign, ' ' | '\t' | '\r' | '\n')
}

/// The signs of a file with their line; a line that ends as on Windows ends as any other.
struct Signs<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

impl Signs<'_> {
    fn next(&mut self) -> Option<char> {
        let mut sign = self.rest.next()?;
        if sign == '\r' && self.rest.peek() == Some(&'\n') {
            self.rest.next();
            sign = '\n';
        }
        if sign == '\n' {
            self.line += 1;
        }
        Some(sign)
    }

    fn peek(&mut self) -> Option<char> {
        self.rest.peek().copied()
    }

    fn fault(&self, what: Wrong) -> Fault {
        Fault { line: self.line, what }
    }

    fn to_the_end_of_the_line(&mut self) {
        while self.next().is_some_and(|sign| sign != '\n') {}
    }

    /// What stands between `[` and `]`.
    fn section(&mut self) -> Result<(String, Option<String>), Fault> {
        let mut name = String::new();
        loop {
            match self.next() {
                Some(']') if !name.is_empty() => {
                    // the old form `[branch.main]`
                    let (section, part) = name.split_once('.').map_or((name.as_str(), None), |(section, part)| (section, Some(part.to_string())));
                    return Ok((section.to_string(), part));
                }
                Some(sign) if sign.is_ascii_alphanumeric() || sign == '-' || sign == '.' => name.push(sign.to_ascii_lowercase()),
                Some(' ' | '\t') if !name.is_empty() => break,
                _ => return Err(self.fault(Wrong::Section)),
            }
        }
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.next();
        }
        if self.next() != Some('"') {
            return Err(self.fault(Wrong::Section));
        }
        let mut part = String::new();
        loop {
            match self.next() {
                Some('"') => break,
                Some('\\') => match self.next() {
                    Some(sign) if sign != '\n' => part.push(sign),
                    _ => return Err(self.fault(Wrong::Section)),
                },
                Some(sign) if sign != '\n' => part.push(sign),
                _ => return Err(self.fault(Wrong::Section)),
            }
        }
        if self.next() == Some(']') { Ok((name, Some(part))) } else { Err(self.fault(Wrong::Section)) }
    }

    /// What stands behind `=`, to the end of the line.
    fn value(&mut self) -> Result<String, Fault> {
        let (mut value, mut blanks, mut quoted) = (String::new(), String::new(), false);
        loop {
            let sign = match self.next() {
                None | Some('\n') if quoted => return Err(self.fault(Wrong::Value)),
                None | Some('\n') => return Ok(value),
                Some(sign) => sign,
            };
            match sign {
                '#' | ';' if !quoted => {
                    self.to_the_end_of_the_line();
                    return Ok(value);
                }
                // blanks count when something follows them
                sign if is_blank(sign) && !quoted => {
                    if !value.is_empty() {
                        blanks.push(sign);
                    }
                    continue;
                }
                _ => value.push_str(&std::mem::take(&mut blanks)),
            }
            match sign {
                '"' => quoted = !quoted,
                '\\' => match self.next() {
                    Some('\n') => {}
                    Some('n') => value.push('\n'),
                    Some('t') => value.push('\t'),
                    Some('b') => value.push('\u{8}'),
                    Some(sign @ ('"' | '\\')) => value.push(sign),
                    _ => return Err(self.fault(Wrong::Value)),
                },
                sign => value.push(sign),
            }
        }
    }
}

impl Settings {
    /// Reads a settings file.
    pub fn read(text: &str) -> Result<Settings, Fault> {
        let mut signs = Signs { rest: text.trim_start_matches('\u{feff}').chars().peekable(), line: 1 };
        let mut found = Vec::new();
        let mut at: Option<(Shared, Option<Shared>)> = None;
        while let Some(sign) = signs.next() {
            match sign {
                sign if is_blank(sign) => {}
                '#' | ';' => signs.to_the_end_of_the_line(),
                '[' => {
                    let (section, part) = signs.section()?;
                    if section.len().max(part.as_ref().map_or(0, String::len)) > LONGEST_NAME {
                        return Err(signs.fault(Wrong::LongName));
                    }
                    at = Some((section.into(), part.map(Shared::from)));
                }
                sign if sign.is_ascii_alphabetic() => {
                    let Some((section, part)) = at.clone() else { return Err(signs.fault(Wrong::Name)) };
                    let mut name = sign.to_ascii_lowercase().to_string();
                    while let Some(sign) = signs.peek().filter(|sign| sign.is_ascii_alphanumeric() || *sign == '-') {
                        name.push(sign.to_ascii_lowercase());
                        signs.next();
                    }
                    while matches!(signs.peek(), Some(' ' | '\t')) {
                        signs.next();
                    }
                    let value = match signs.peek() {
                        Some('=') => {
                            signs.next();
                            Some(signs.value()?)
                        }
                        None | Some('\n' | '\r' | '#' | ';') => {
                            signs.to_the_end_of_the_line();
                            None
                        }
                        Some(_) => return Err(signs.fault(Wrong::Name)),
                    };
                    if found.len() == MOST_SETTINGS {
                        return Err(signs.fault(Wrong::TooMany));
                    }
                    found.push(Setting { section, part, name, value });
                }
                _ => return Err(signs.fault(Wrong::Name)),
            }
        }
        Ok(Settings(found))
    }

    /// Reads what `git config --list -z` prints: `section.part.name`, a line end and the value, and a NUL behind each.
    pub fn listed(text: &str) -> Settings {
        let of = |one: &str| {
            let (full, value) = one.split_once('\n').map_or((one, None), |(full, value)| (full, Some(value.to_string())));
            let (section, rest) = full.split_once('.')?;
            // the part may have points of its own
            let (part, name) = rest.rsplit_once('.').map_or((None, rest), |(part, name)| (Some(Shared::from(part)), name));
            Some(Setting { section: section.to_ascii_lowercase().into(), part, name: name.to_ascii_lowercase(), value })
        };
        Settings(text.split('\0').filter_map(of).collect())
    }

    /// All settings of one name, in their order.
    pub fn all(&self, section: &str, part: Option<&str>, name: &str) -> Vec<&Setting> {
        self.0.iter().filter(|one| one.section == section && one.part.as_deref() == part && one.name == name).collect()
    }

    /// The value that counts.
    pub fn last(&self, section: &str, part: Option<&str>, name: &str) -> Option<&str> {
        self.all(section, part, name).last().and_then(|one| one.value.as_deref())
    }

    /// Whether a setting is on. `None`: it is not there, or it is neither on nor off.
    pub fn is_on(&self, section: &str, part: Option<&str>, name: &str) -> Option<bool> {
        self.all(section, part, name).last()?.is_on()
    }

    /// The names of the parts of a section, each once, in their order: the remotes for `remote`.
    pub fn parts(&self, section: &str) -> Vec<&str> {
        self.by_part(section).into_iter().map(|(part, _)| part).collect()
    }

    /// The same, each with its settings. For whoever needs something of every part: [`Settings::all`] goes through the whole list for each, and a file of 4 MB
    /// can have 260,000 parts.
    pub fn by_part(&self, section: &str) -> Vec<(&str, Vec<&Setting>)> {
        let mut found: Vec<(&str, Vec<&Setting>)> = Vec::new();
        let mut places = HashMap::new();
        for one in self.0.iter().filter(|one| one.section == section) {
            let Some(part) = one.part.as_deref() else { continue };
            let place = *places.entry(part).or_insert(found.len());
            if place == found.len() {
                found.push((part, Vec::new()));
            }
            found[place].1.push(one);
        }
        found
    }

    pub fn put(&mut self, section: &str, part: Option<&str>, name: &str, value: &str) {
        let above = self.0.last().filter(|one| one.section == section && one.part.as_deref() == part).map(|one| (one.section.clone(), one.part.clone()));
        let (section, part) = above.unwrap_or_else(|| (section.into(), part.map(Shared::from)));
        self.0.push(Setting { section, part, name: name.to_string(), value: Some(value.to_string()) });
    }

    /// The settings as a file that git reads as exactly these. One that no file can hold is left out. What stands above several settings in a row is written
    /// once.
    pub fn written(&self) -> String {
        let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
        let is_name = |text: &str| text.starts_with(|sign: char| sign.is_ascii_alphabetic()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let mut out = String::new();
        let mut above = None;
        for one in &self.0 {
            let part = one.part.as_deref().unwrap_or("");
            let value = one.value.as_deref().unwrap_or("true");
            if !is_name(&one.section) || !is_name(&one.name) || part.contains(['\n', '\0']) || value.contains('\0') {
                continue;
            }
            let own = Some((&one.section, &one.part));
            if above != own {
                out.push_str(&if one.part.is_some() { format!("[{} \"{}\"]\n", one.section, quoted(part)) } else { format!("[{}]\n", one.section) });
                above = own;
            }
            out.push_str(&format!("\t{} = \"{}\"\n", one.name, quoted(value).replace('\n', "\\n")));
        }
        out
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;

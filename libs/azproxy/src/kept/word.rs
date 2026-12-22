//! What the servers of a network tell each other about the pages of an app: `stale NAME WHAT`, one line over the link between them.
//!
//! The word marks pages; it never empties a memory. A word that comes twice or late costs a render and shows nobody an older page.

use crate::sqlgate::resultcache::Tables;

use super::Kept;

/// The most names or addresses of one word, and the most bytes of one of them.
const MOST: usize = 64;
const MOST_BYTES: usize = 1_024;

/// Which pages are out of date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    All,
    /// The pages that read one of these tables.
    Tables(Vec<String>),
    /// These pages, by their address (percent-encoded, as in the link to them).
    Paths(Vec<String>),
}

/// The whole word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// The app, by the name that the runner knows it by.
    pub name: String,
    pub what: What,
}

fn encoded(text: &str) -> bool {
    !text.is_empty() && text.len() <= MOST_BYTES && text.bytes().all(|byte| byte.is_ascii_graphic() && byte != b',')
}

impl Word {
    /// The line. What does not fit, or holds letters that a line cannot carry, becomes `all`.
    #[must_use]
    pub fn text(&self) -> String {
        let list = |list: &[String]| (!list.is_empty() && list.len() <= MOST && list.iter().all(|text| encoded(text))).then(|| list.join(","));
        let what = match &self.what {
            What::All => None,
            What::Tables(names) => list(names).map(|names| format!("tables {names}")),
            What::Paths(paths) => list(paths).map(|paths| format!("paths {paths}")),
        };
        format!("stale {} {}", self.name, what.unwrap_or_else(|| "all".to_string()))
    }

    /// Reads a line; `None` for one that is none of these.
    #[must_use]
    pub fn parse(line: &str) -> Option<Word> {
        let mut parts = line.split(' ');
        let (Some("stale"), Some(name), Some(kind)) = (parts.next(), parts.next(), parts.next()) else { return None };
        let list = parts.next();
        if parts.next().is_some() || !crate::store::valid_site_name(name) {
            return None;
        }
        let read = |list: &str| -> Option<Vec<String>> {
            let all: Vec<String> = list.split(',').map(str::to_string).collect();
            (all.len() <= MOST && all.iter().all(|text| encoded(text))).then_some(all)
        };
        let what = match (kind, list) {
            ("all", None) => What::All,
            ("tables", Some(list)) => What::Tables(read(list)?),
            ("paths", Some(list)) => What::Paths(read(list).filter(|paths| paths.iter().all(|path| path.starts_with('/')))?),
            _ => return None,
        };
        Some(Word { name: name.to_string(), what })
    }
}

impl Kept {
    /// Another server of the network says that pages are out of date.
    pub fn heard(&self, what: &What, now_ms: u64) {
        match what {
            What::All => self.marks.all_changed(),
            // Which tables the pages here read is not known when the statements of the app are not seen on this server.
            What::Tables(_) if !self.is_told() => self.marks.all_changed(),
            What::Tables(names) => self.marks.write(&Tables::Known(names.clone()), now_ms),
            What::Paths(paths) => {
                self.stale(paths);
            }
        }
    }
}

#[cfg(test)]
#[path = "word_test.rs"]
mod tests;

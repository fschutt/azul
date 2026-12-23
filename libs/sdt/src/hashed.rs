//! How long a browser may keep a file: a year without asking (`public, max-age=31536000, immutable`), because its name changes with its
//! content, or until the next visit, when it asks the server. The edge, the memory, the packager (`immutable` is for such files only) and
//! the look for a file of an older version all ask here, so there is one rule.
//!
//! The two ways to be wrong are not equal. A hash that is missed costs one short question to the server. A name that is taken for a hash
//! and is none costs a year: the visitor keeps the old file, and nobody can call it back. So in doubt a name is no hash.
//!
//! - What is read under a fixed name (pages, feeds, data, documents, service workers) never counts by its name, whatever the name holds.
//!   A pattern of the site (`[optimize] hashed_names`) may name such a file, but never a page.
//! - For the rest one of the last three parts of the name (between `.`, `-` and `_`, and not the first one) must look like a hash: [`Look`].

use crate::{pattern::Pattern, sitemeta::Hashed};

/// The fewest signs of a hash.
const FEWEST: usize = 8;
/// The most signs of a hash of hexadecimal digits: SHA-512.
const MOST: usize = 128;
/// How long the makers write the hexadecimal hash of a picture or another file that people name as well. Shorter ones are left out: a date
/// (`14feb2025`), a car (`e46e90e92`) and a colour (`00ff7f80`) are hexadecimal digits too, and so are 24 signs, the number of a row in a database.
static LONG: [usize; 6] = [16, 20, 32, 40, 64, MOST];

/// Pages: they are found by their address and change under it.
static PAGES: [&str; 4] = ["html", "htm", "xhtml", "xht"];
/// What programs, readers and other sites ask for under a name that stays.
static BY_NAME: [&str; 10] = ["xml", "txt", "json", "webmanifest", "md", "pdf", "ics", "rss", "atom", "csv"];
/// What a build tool writes and people seldom name: scripts, styles, modules, fonts.
static BUILT: [&str; 8] = ["js", "mjs", "cjs", "css", "map", "wasm", "woff", "woff2"];

/// What a hash looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// 8 to 128 hexadecimal digits in a script, a style or a font, 16, 20, 32, 40, 64 or 128 in any other file: webpack, Next, Parcel,
    /// Gatsby, Hugo, Azul.
    Hex,
    /// 8 signs of upper case, lower case and digits, of a script, a style or a font: Rollup, Vite and what is built on them.
    Mixed,
    /// 8 signs of `A` to `Z` and `2` to `7`, of a script, a style or a font: esbuild, Angular.
    Capitals,
}

/// Why a browser asks for a file again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It is a page.
    Page,
    /// It is a feed, data or a document: read under a name that stays.
    ReadByName,
    /// It is a service worker: a browser finds a new one only under the old name.
    Worker,
    /// The name holds nothing that looks like a hash.
    NoHash,
    /// The site has a list (`hashed_names`), and the file is not on it.
    NotListed,
    /// The site has turned it off (`hashed_names = "off"`).
    Off,
}

/// How long a browser keeps a file, and what says so.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// A year: the name holds a hash of this look.
    Hash(Look),
    /// A year: a pattern of the site names it.
    Listed,
    /// Until the next visit.
    Ask(Why),
}

impl Keep {
    /// Whether the browser keeps the file for a year without asking.
    #[must_use]
    pub const fn for_a_year(self) -> bool {
        match self {
            Self::Hash(Look::Hex | Look::Mixed | Look::Capitals) | Self::Listed => true,
            Self::Ask(Why::Page | Why::ReadByName | Why::Worker | Why::NoHash | Why::NotListed | Why::Off) => false,
        }
    }

    /// The reason in words, after the name of the file.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Hash(Look::Hex) => "has a hash of hexadecimal digits in its name",
            Self::Hash(Look::Mixed) => "has a hash of 8 letters and digits in its name",
            Self::Hash(Look::Capitals) => "has a hash of 8 capitals and digits in its name",
            Self::Listed => "is on the list hashed_names",
            Self::Ask(Why::Page) => "is a page, and a page changes under its address",
            Self::Ask(Why::ReadByName) => "is of a kind that is read under a name that stays",
            Self::Ask(Why::Worker) => "is a service worker, and a new one comes under the old name",
            Self::Ask(Why::NoHash) => "has no hash in its name",
            Self::Ask(Why::NotListed) => "is not on the list hashed_names",
            Self::Ask(Why::Off) => "is not looked at: hashed_names is off",
        }
    }
}

fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default()
}

/// Whether the file at `path` is a page.
#[must_use]
pub fn is_page(path: &str) -> bool {
    PAGES.contains(&extension(path).as_str())
}

/// `sw.js`, `firebase-messaging-sw.js`, `ngsw-worker.js`, `service-worker.3f9c1e2a.js`.
fn is_worker(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.split(['.', '-', '_']).any(|part| matches!(part, "sw" | "ngsw" | "serviceworker" | "onesignalsdkworker")) || name.contains("service-worker") || name.contains("service_worker")
}

/// How often letters and digits take turns.
fn turns(token: &str) -> usize {
    token.as_bytes().windows(2).filter(|pair| pair[0].is_ascii_digit() != pair[1].is_ascii_digit()).count()
}

/// Whether three lower-case letters follow each other, as in a word.
fn has_word(token: &str) -> bool {
    token.as_bytes().windows(3).any(|three| three.iter().all(u8::is_ascii_lowercase))
}

/// What the part of a name looks like, for a file with this extension. Letters and digits must take turns twice: `decade2020`, `20241217a`,
/// `DSCN2345` and `iPhone14` do it once and are names (7 of 100 hashes of 8 hexadecimal digits do as well, and are missed).
pub(crate) fn look(token: &str, extension: &str) -> Option<Look> {
    if token.len() < FEWEST || token.len() > MOST || turns(token) < 2 {
        return None;
    }
    let (upper, lower) = (token.bytes().any(|sign| sign.is_ascii_uppercase()), token.bytes().any(|sign| sign.is_ascii_lowercase()));
    if token.bytes().all(|sign| sign.is_ascii_hexdigit()) && !(upper && lower) {
        return (BUILT.contains(&extension) || LONG.contains(&token.len())).then_some(Look::Hex);
    }
    // `Kw12Di14` is a week and a day, `Dg3Wj6e9` is a hash, and nobody can tell: so not for pictures, films and what else people name.
    if token.len() != FEWEST || !token.bytes().all(|sign| sign.is_ascii_alphanumeric()) || !BUILT.contains(&extension) {
        return None;
    }
    match (upper, lower) {
        (true, true) if !has_word(token) => Some(Look::Mixed),
        (true, false) if !token.bytes().any(|sign| matches!(sign, b'0' | b'1' | b'8' | b'9')) => Some(Look::Capitals),
        (true | false, true | false) => None,
    }
}

/// The parts of a name that may be a hash, the last one first: `app.3f9c1e2a.js.map` and `app.3f9c1e2a.min.js` have other parts after it. The
/// first part is the name (`3f9c1e2a.js` has no hash).
fn parts(path: &str) -> impl Iterator<Item = &str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.rsplit_once('.').filter(|(_, extension)| !extension.is_empty()).map_or("", |(stem, _)| stem);
    let parts: Vec<&str> = stem.split(['.', '-', '_']).skip(1).collect();
    parts.into_iter().rev().take(3)
}

/// What the name of the file at `path` says.
pub fn by_name(path: &str) -> Keep {
    let extension = extension(path);
    if PAGES.contains(&extension.as_str()) {
        return Keep::Ask(Why::Page);
    }
    if BY_NAME.contains(&extension.as_str()) {
        return Keep::Ask(Why::ReadByName);
    }
    if is_worker(path.rsplit('/').next().unwrap_or(path)) {
        return Keep::Ask(Why::Worker);
    }
    parts(path).find_map(|part| look(part, &extension)).map_or(Keep::Ask(Why::NoHash), Keep::Hash)
}

/// Whether the name may hold a hash, for the look at an older version: a page that is still open asks for a script that the version in use has no
/// more. Here a hash that is missed breaks the page. So a script, a style or a font counts when the site lists it or when a part of its name has 8
/// or more letters and digits with both in it (`app-BRBmoGS9.js`), and another file when both are so. A file that was taken away
/// (`price-list.pdf` in a listed folder) is gone at once, and so are pages, addresses of folders and service workers.
#[must_use]
pub fn may_hold_hash(path: &str, rule: &Hashed) -> bool {
    if is_page(path) || is_worker(path.rsplit('/').next().unwrap_or(path)) {
        return false;
    }
    let mixed = |part: &str| (FEWEST..=MOST).contains(&part.len()) && part.bytes().all(|sign| sign.is_ascii_alphanumeric()) && turns(part) > 0;
    match (BUILT.contains(&extension(path).as_str()), parts(path).any(mixed)) {
        (true, true) => true,
        (true, false) | (false, true) => keep(path, rule).for_a_year() || by_name(path).for_a_year(),
        (false, false) => false,
    }
}

/// How long a browser keeps the file at `path` under the `rule` of the site.
pub fn keep(path: &str, rule: &Hashed) -> Keep {
    match rule {
        Hashed::Detect => by_name(path),
        Hashed::Off => Keep::Ask(Why::Off),
        Hashed::Patterns(_) if is_page(path) => Keep::Ask(Why::Page),
        Hashed::Patterns(patterns) => {
            let listed = patterns.iter().filter_map(|text| Pattern::parse(text).ok()).any(|pattern| pattern.matches(path).is_some());
            if listed { Keep::Listed } else { Keep::Ask(Why::NotListed) }
        }
    }
}

/// How many files a browser keeps for a year, and what says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Years {
    /// The name holds a hash.
    pub by_name: usize,
    /// The site lists them.
    pub listed: usize,
}

/// Counts the files of a site under its `rule`.
#[must_use]
pub fn years<'a>(paths: impl Iterator<Item = &'a str>, rule: &Hashed) -> Years {
    let mut years = Years::default();
    for path in paths {
        match keep(path, rule) {
            Keep::Hash(_) => years.by_name += 1,
            Keep::Listed => years.listed += 1,
            Keep::Ask(_) => {}
        }
    }
    years
}

#[cfg(test)]
#[path = "hashed_test.rs"]
mod tests;

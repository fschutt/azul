//! The table of the pages of a site as the threads that answer visitors read it.
//!
//! A [`View`] never changes. Who puts a page in makes a new view that shares all but one part of the old one, and counts the turn of the site
//! up. A thread that answers keeps the view it saw last and looks at the turn (one load of a number that nearly never changes) before it
//! uses it again, so no request takes a lock or counts a reference that other cores count too.

use std::{collections::HashMap, hash::BuildHasher, sync::Arc};

use super::{
    ask::{address, Ask, Class, Door, Ports},
    copy::{Copy, Varies},
    crowd::{Crowd, Lot},
    rules::Rules,
};

/// The parts of the table: one is copied for each page that comes or goes.
const PARTS: usize = 64;

/// The copies of one page: one, or one for each class of visitors when it differs by it.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub copies: Vec<Arc<Copy>>,
    pub varies: Varies,
}

impl Page {
    /// The class of a visitor, as far as this page differs by it.
    #[must_use]
    pub fn class(&self, ask: &Ask<'_>, door: Door) -> Class {
        class_of(self.varies, ask, door)
    }

    /// The visitors of the page: every copy has the same.
    #[must_use]
    pub fn crowd(&self) -> Option<Arc<Crowd>> {
        self.copies.first().and_then(|copy| copy.crowd.clone())
    }

    fn copy(&self, ask: &Ask<'_>, door: Door) -> Option<&Arc<Copy>> {
        let class = self.class(ask, door);
        self.copies.iter().find(|copy| copy.class == class)
    }
}

/// The class of a visitor for a page that differs by `varies`.
#[must_use]
pub fn class_of(varies: Varies, ask: &Ask<'_>, door: Door) -> Class {
    Class { door, phone: varies.phone && ask.on_a_phone(), language: if varies.language { ask.language() } else { [0; 24] } }
}

type Part = HashMap<Arc<str>, Page>;

/// The pages of a version, by their address.
#[derive(Clone, Debug)]
pub struct Pages {
    parts: Vec<Arc<Part>>,
    hasher: std::collections::hash_map::RandomState,
}

impl Default for Pages {
    fn default() -> Pages {
        Pages { parts: (0..PARTS).map(|_| Arc::default()).collect(), hasher: std::collections::hash_map::RandomState::new() }
    }
}

impl Pages {
    fn part(&self, text: &str) -> usize {
        usize::try_from(self.hasher.hash_one(text) % PARTS as u64).unwrap_or(0)
    }

    #[must_use]
    pub fn get(&self, text: &str) -> Option<&Page> {
        self.parts[self.part(text)].get(text)
    }

    /// Puts a page in the place of the one that was there, or takes it out.
    pub fn set(&mut self, text: &Arc<str>, page: Option<Page>) {
        let at = self.part(text);
        let part = Arc::make_mut(&mut self.parts[at]);
        match page.filter(|page| !page.copies.is_empty()) {
            Some(page) => part.insert(Arc::clone(text), page),
            None => part.remove(text),
        };
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Arc<str>, &Page)> {
        self.parts.iter().flat_map(|part| part.iter())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.parts.iter().map(|part| part.values().map(|page| page.copies.len()).sum::<usize>()).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Files that are ready to send, by their path.
pub type Files = HashMap<Arc<str>, Arc<Copy>>;

/// What the threads that answer know of a site.
#[derive(Clone, Default)]
pub struct View {
    /// Turns the address of a visitor into the number that the pages count.
    pub lot: Lot,
    /// The host in small letters; empty while the site answers nothing from memory.
    pub host: Arc<str>,
    pub root: [u8; 32],
    pub version: u64,
    pub rules: Option<Arc<Rules>>,
    pub pages: Pages,
    pub files: Arc<Files>,
    /// The files of the version before: a page that a visitor has open still asks for them.
    pub older: Arc<Files>,
    pub ports: Arc<Ports>,
    /// Which paths everybody may see; `None` when all are open.
    pub gate: Option<super::Gate>,
    /// The rules of the version when they limit how often a path may be asked for: such a request is counted before anything answers it.
    pub counted: Option<Arc<crate::edge::Rules>>,
    /// Whether every visitor gets the same version now: no share of two versions and no preview is on.
    pub open: bool,
}

impl View {
    /// The page or file that answers `ask`, when it is in memory and may be given to this visitor. `text` is a buffer for the address.
    #[must_use]
    pub fn find(&self, ask: &Ask<'_>, secure: bool, text: &mut String) -> Option<&Arc<Copy>> {
        if !self.open || !ask.host.eq_ignore_ascii_case(&self.host) {
            return None;
        }
        if self.gate.as_ref().is_some_and(|gate| !gate(ask.path)) {
            return None;
        }
        if self.counted.as_ref().is_some_and(|rules| rules.is_counted(if ask.head_only { "HEAD" } else { "GET" }, ask.path)) {
            return None;
        }
        if let Some(file) = self.files.get(ask.path) {
            return Some(file.shown(ask.accept));
        }
        if let Some(rules) = &self.rules {
            if let Some(page) = address(&rules.ignored, ask.path, ask.query, text).then(|| self.pages.get(text)).flatten() {
                return page.copy(ask, self.ports.door(secure, ask.port)?).filter(|_| ask.only_cookies(&rules.cookies));
            }
        }
        self.older.get(ask.path).map(|file| file.shown(ask.accept))
    }
}

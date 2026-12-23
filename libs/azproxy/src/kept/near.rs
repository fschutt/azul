//! A page that another server of the network has already, in place of a render here: a new page is made once, a page that something changed is
//! made once and not by every server, and a server that starts with nothing fills from the others.
//!
//! For each page one server comes first, by the same rule on all of them ([`Network::ask`] knows it). A visitor who waits has it asked whether it
//! has the page; a page that nobody waits for it makes when it has none. It answers from its memory by the decision that it takes for a visitor
//! ([`super::table::View::find`]), and never asks another one itself.
//!
//! **What never comes from another server.** A page that is private: the request of a visitor who may see more than everybody never gets here,
//! the other server has pages for everybody only, and the page is judged once more when it comes. A page that is older than a change that is known
//! here: it comes with what its server knew when it was right, and [`Network::judge`] compares. While a server of the network is silent nobody
//! knows what was written there, and no page is asked for. Whoever has just written is answered by the app itself, on every server, for a minute.

use std::{sync::Arc, time::Duration};

use super::{
    ask::{address, languages_text, Ask, Class},
    copy::{Copy, Kind, Made},
    disk,
    flight::Join,
    marks::Reads,
    render::{self, App, Haste, Times},
    rules::{Again, Says},
    serve::page_of,
    why::Why,
    Id, Kept, NoRoom,
};
use crate::peers::{changes::Holds, numbers::Seen};

/// The time that a visitor waits for the render that is on at the other server: his own would take longer.
pub const HAS_WAIT: Duration = Duration::from_millis(250);
/// The time that a render at the other server may take.
pub const MAKE_WAIT: Duration = Duration::from_secs(4);

/// What the other server is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The page when it is there.
    Has,
    /// The page, made when it is not there or old.
    Make,
}

/// The question for a page.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    pub id: &'a Id,
    pub class: Class,
    pub how: How,
    /// Whether a copy of it is here already.
    pub is_here: bool,
    /// The most bytes of an answer.
    pub most: usize,
}

/// What a server says of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Said {
    /// It has it, and it is right by all that the server knows. The bytes are the page and what the server knew ([`Page`]).
    HasIt(Vec<u8>),
    /// It has one, and something was written since.
    Older,
    None,
    /// Not everybody gets this page there, or none from memory now.
    NotAllowed,
}

/// What came of the question. Only [`Said::HasIt`] is ever given to a visitor.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Asked {
    Said(Said),
    NoAnswer,
    /// No other server is to be asked: this one makes the page, or one of them is silent.
    Nobody,
}

/// The other servers, as the pages need them.
pub trait Network {
    fn ask(&self, wanted: &Wanted<'_>) -> Asked;
    /// Whether the page at this address still holds that was right when `seen` was known.
    fn judge(&self, text: &str, seen: &Seen) -> Holds;
}

/// A page on its way from one server to another: a line with the clock of its server and what that knew, and the page as on the disk.
struct Page {
    /// The seconds since 1970 there. The two clocks are never the same, so the times of the page count from this one.
    now: u64,
    seen: Seen,
    read: disk::Read,
}

impl Page {
    fn pack(now: u64, seen: &Seen, text: &str, copy: &Copy) -> Vec<u8> {
        let mut out = format!("{now} {}\n", seen.text()).into_bytes();
        out.extend_from_slice(&disk::encode(text, copy.parts.varies, copy));
        out
    }

    fn unpack(bytes: &[u8]) -> Option<Page> {
        let end = bytes.iter().position(|byte| *byte == b'\n')?;
        let (line, page) = bytes.split_at(end);
        let (now, seen) = std::str::from_utf8(line).ok()?.split_once(' ')?;
        let now = now.parse().ok()?;
        Some(Page { now, seen: Seen::parse(seen)?, read: disk::decode(page.get(1..)?, now)? })
    }

    /// How long ago it was made, and how long it is right from now on.
    fn age_and_rest(&self) -> (u64, u64) {
        (self.now.saturating_sub(self.read.made.at), self.read.made.due.saturating_sub(self.now))
    }
}

/// What [`look`] found.
#[must_use]
pub(super) enum Near {
    /// The page is kept here now.
    Copy(Arc<Copy>),
    /// This server makes it.
    No,
    /// The page came, and there is no room for it here: whoever waits gets it.
    Passes(Arc<Copy>),
}

/// Asks the server that comes first for the page `id`, for a visitor like `wants`, and keeps it here.
pub(super) fn look(kept: &Kept, app: &dyn App, id: &Id, wants: Class, haste: Haste, times: Times) -> Near {
    let Some(network) = app.network() else { return Near::No };
    let how = match haste {
        Haste::Visitor => How::Has,
        Haste::Nobody => How::Make,
        // The version is live nowhere yet.
        Haste::Deploy => return Near::No,
    };
    let (path, query) = id.text.split_once('?').unwrap_or((&id.text, ""));
    let (Some(site), Some(rules), Some((plan, says))) = (kept.site(&id.root), kept.rules(&id.root), kept.keeps(&id.root, path, query).ok()) else { return Near::No };
    let view = kept.view();
    if !view.open || view.root != id.root || !app.is_page(&site, &id.text) {
        return Near::No;
    }
    let before = kept.before(id, render::class_for(id, wants, kept.varies(id)));
    // Before the question: what is written from now on makes the page old that comes.
    let tick = kept.marks.now();
    let wanted = Wanted { id, class: wants, how, is_here: before.is_some(), most: disk::most_bytes(rules.most_entry) };
    let Asked::Said(Said::HasIt(bytes)) = network.ask(&wanted) else { return Near::No };
    let Some(page) = Page::unpack(&bytes) else { return Near::No };
    let (age, rest) = page.age_and_rest();
    let Page { seen, read, .. } = page;
    let class = render::class_for(id, wants, read.varies);
    let differs = kept.differs(&id.root);
    if (differs.phone && !read.varies.phone) || (differs.language && !read.varies.language) {
        return Near::No;
    }
    if *read.text != *id.text || read.class != class || !read.is_ours || !read.parts.is_for_everybody() || network.judge(&id.text, &seen) != Holds::Yes {
        return Near::No;
    }
    let (due, gone) = match plan.again {
        Again::Every(seconds) => {
            let due = times.now.saturating_add(rest.min(seconds));
            (due, due.saturating_add(rules.given_for(plan.again)))
        }
        Again::Deploy | Again::Never => (u64::MAX, u64::MAX),
    };
    render::learn(kept, id, &read.parts, says);
    let says = if kept.is_listed(id) { Says::Owner } else { says };
    // Which tables it reads is not known here: a write to any of them makes it old.
    let made = Made { at: times.now.saturating_sub(age), due, gone, tick, reads: Reads { bits: 0, all: true }, on_write: plan.on_write, says };
    let copy = read.parts.copy(class, Kind::Page, made);
    let changed = before.as_ref().is_none_or(|before| before.digest != copy.digest);
    if let Some(before) = &before {
        copy.follows(before);
    }
    match kept.store(id, read.varies, copy, changed) {
        Ok(copy) => {
            kept.came(id, class, times.now_ms);
            Near::Copy(copy)
        }
        Err(NoRoom::Full(copy)) => {
            kept.take_away(id, class, Some(Why::NoRoom), (times.now, tick));
            Near::Passes(copy)
        }
        Err(NoRoom::TooLarge | NoRoom::Gone) => Near::No,
    }
}

/// What another server asks for, as it came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub root: [u8; 32],
    pub class: Class,
    pub how: How,
    /// The address, as in [`Id`].
    pub text: String,
}

/// Answers another server. `app` asks no other one; `seen` says what is known here at that moment.
pub fn answer(kept: &Kept, app: &dyn App, question: &Question, seen: &dyn Fn() -> Seen, times: Times) -> Said {
    // The question becomes the request of a visitor whom nobody knows, and is read as one.
    let port = if question.class.door.port == 0 { String::new() } else { format!(":{}", question.class.door.port) };
    let languages = languages_text(&question.class.language);
    let mut head = format!("GET {} HTTP/1.1\r\nHost: {}{port}\r\nUser-Agent: {}", question.text, kept.host(), render::user_agent(question.class.phone));
    if !languages.is_empty() {
        head.push_str(&format!("\r\nAccept-Language: {languages}"));
    }
    let secure = question.class.door.secure;
    let Some(ask) = Ask::read(head.as_bytes()) else { return Said::NotAllowed };
    let Some(site) = kept.live().filter(|site| site.root == question.root) else { return Said::None };
    for turn in 0..2 {
        // Before the look at the copy: whatever this says was noted at the pages before.
        let known = seen();
        let view = kept.view();
        if !view.open || view.root != question.root {
            return Said::NotAllowed;
        }
        // The server that asks keeps the page for its own visitors: several of them, when no link says that it is one.
        let mut text = String::new();
        let is_plain = kept.rules(&question.root).is_some_and(|rules| address(&rules.ignored, ask.path, ask.query, &mut text)) && text == question.text;
        if is_plain && kept.keeps(&question.root, ask.path, ask.query) == Err(Why::NobodyLinks) {
            kept.vouch(&question.root, &question.text, times.now);
        }
        let Some(id) = page_of(kept, &site, &ask, secure, times.now).filter(|id| *id.text == *question.text) else { return Said::NotAllowed };
        let copy = view.find(&ask, secure, &mut String::new()).filter(|copy| copy.kind == Kind::Page);
        if let Some(copy) = copy.filter(|copy| kept.is_right(copy, times.now)) {
            // Somebody wants it: it is made again after the next change, here and not by each of the others.
            copy.touch(times.now);
            return Said::HasIt(Page::pack(times.now, &known, &id.text, copy));
        }
        let is_there = if copy.is_some() { Said::Older } else { Said::None };
        match (turn, question.how) {
            (0, How::Has) if kept.flights().is_on(&id) => match kept.flights().join(&id, HAS_WAIT) {
                // It has ended meanwhile, and this one makes no page.
                Join::Lead(lead) => drop(lead),
                Join::Followed(_) => {}
            },
            (0, How::Make) => match kept.flights().join(&id, MAKE_WAIT) {
                Join::Lead(lead) => lead.end(render::page(kept, app, &id, question.class, Haste::Nobody, times).end),
                Join::Followed(_) => {}
            },
            _ => return is_there,
        }
    }
    Said::None
}

#[cfg(test)]
#[path = "near_test.rs"]
mod tests;

//! The way of a request to a page: from the memory when it is there ([`Seat::give`], for every request, before anything else), and else by one
//! render for everybody who asks ([`first`]).

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use super::{
    ask::{address, Ask, Class},
    asked::Then,
    copy::{Copy, DateLine, Kind},
    crowd::Visitor,
    flight::Join,
    render::{self, App, Haste, Times},
    rules::Rules,
    table::{class_of, View},
    why::Why,
    End, Id, Kept,
};
use crate::{server::Shared, site::Site, sites::Sites, traffic::Many};

/// The most sites whose view a seat keeps.
const MOST_VIEWS: usize = 64;

/// What a thread that answers visitors keeps from one request to the next: the views it saw last, and buffers.
#[derive(Default)]
pub struct Seat {
    sites_turn: u64,
    views: HashMap<String, (u64, Arc<Shared>, Arc<View>)>,
    text: String,
    host: String,
    date: Option<DateLine>,
}

/// What [`Seat::give`] found: the head is in the buffer of the caller, and this is what follows it.
#[derive(Clone, Copy, Debug)]
pub struct Given<'a> {
    pub body: Option<&'a Arc<[u8]>>,
    /// Whether the connection stays open.
    pub keep: bool,
    /// For the counters of the site: the version, and whether it was a page of the app or a file.
    pub shared: &'a Arc<Shared>,
    pub version: u64,
    pub copy: &'a Arc<Copy>,
    /// 200, or 304 when the visitor has it already.
    pub status: u16,
    pub ask: Ask<'a>,
}

/// The language of an answer.
#[derive(Clone, Copy)]
enum How {
    One { may_keep: bool },
    Two,
}

impl Seat {
    /// Answers the request with this head when the memory can, and `None` when somebody else has to. `server_name` is the name of the
    /// handshake over TLS, and the request has to be for it; `hsts` says whether somebody vouches for its certificate. `may_keep` says
    /// whether the connection may carry another request. `address` is the one of the visitor, who is counted at the page.
    #[allow(clippy::too_many_arguments)]
    pub fn give<'s>(&'s mut self, sites: &Sites, head: &'s [u8], address: Option<IpAddr>, server_name: Option<&str>, secure: bool, hsts: bool, now: u64, may_keep: bool, out: &mut Vec<u8>) -> Option<Given<'s>> {
        self.look(sites, head, address, server_name, secure, hsts, now, How::One { may_keep }, out)
    }

    /// [`Seat::give`] for a request of HTTP/2, whose head was written as one of HTTP/1.1: `out` gets the block of the headers.
    pub fn give_in_blocks<'s>(&'s mut self, sites: &Sites, head: &'s [u8], address: Option<IpAddr>, server_name: Option<&str>, hsts: bool, now: u64, out: &mut Vec<u8>) -> Option<Given<'s>> {
        self.look(sites, head, address, server_name, true, hsts, now, How::Two, out)
    }

    #[allow(clippy::too_many_arguments)]
    fn look<'s>(&'s mut self, sites: &Sites, head: &'s [u8], address: Option<IpAddr>, server_name: Option<&str>, secure: bool, hsts: bool, now: u64, how: How, out: &mut Vec<u8>) -> Option<Given<'s>> {
        let ask = Ask::read(head)?;
        if secure && !server_name.is_some_and(|name| name.eq_ignore_ascii_case(ask.host)) {
            return None;
        }
        let turn = sites.turn();
        if self.sites_turn != turn {
            // A site came or went: what this thread knows of any of them may be over.
            self.views.clear();
            self.sites_turn = turn;
        }
        self.host.clear();
        self.host.extend(ask.host.chars().map(|letter| letter.to_ascii_lowercase()));
        if !self.views.contains_key(&self.host) {
            let shared = sites.get(&self.host)?;
            if self.views.len() >= MOST_VIEWS {
                self.views.clear();
            }
            let (turn, view) = (shared.kept.turn(), shared.kept.view());
            self.views.insert(self.host.clone(), (turn, shared, view));
        }
        let (seen, shared, view) = self.views.get_mut(&self.host)?;
        // After the owner's word `clean` such a request has an answer of its own ([`crate::webclient::cleared`]).
        if ask.service_worker && shared.desk.told().clean != 0 {
            return None;
        }
        let turn = shared.kept.turn();
        if *seen != turn {
            *view = shared.kept.view();
            *seen = turn;
        }
        let copy = view.find(&ask, secure, &mut self.text).filter(|copy| copy.has_form(&ask))?;
        let date = self.date.get_or_insert_with(|| DateLine::at(now));
        date.turn(now);
        // A file has nobody to count: only then the address costs nothing.
        copy.saw(address.filter(|_| copy.crowd.is_some()).map(|address| view.lot.visitor(address)), now);
        shared.touch(now);
        let (body, keep) = match how {
            How::One { may_keep } => {
                let keep = may_keep && ask.keep_alive;
                (copy.answer(&ask, date, keep, secure && hsts, out), keep)
            }
            How::Two => (copy.answer_in_blocks(&ask, date, hsts, out), true),
        };
        let status = if body.is_some() || !copy.is_known(&ask) { 200 } else { 304 };
        Some(Given { body, keep, shared, version: view.version, copy, status, ask })
    }
}

/// What a thread answered since it told the counters of the sites last.
#[derive(Default)]
pub struct Batch {
    sites: Vec<(Arc<Shared>, u64, Many)>,
}

impl Batch {
    pub fn count(&mut self, given: &Given<'_>, took: Duration) {
        let page = given.copy.kind == Kind::Page;
        if let Some((_, _, many)) = self.sites.iter_mut().find(|(shared, version, _)| Arc::ptr_eq(shared, given.shared) && *version == given.version) {
            return many.count(page, took);
        }
        let mut many = Many::default();
        many.count(page, took);
        self.sites.push((Arc::clone(given.shared), given.version, many));
    }

    /// Tells the counters. A site that nobody asked for since the last time is let go.
    pub fn flush(&mut self) {
        self.sites.retain_mut(|(shared, version, many)| {
            let many = std::mem::take(many);
            if !many.is_empty() {
                shared.traffic.add(*version, &many);
            }
            !many.is_empty()
        });
    }
}

/// How a request that the memory did not answer goes on.
pub enum Found {
    /// This copy answers it; `made` when it was made while the visitor waited.
    Copy { copy: Arc<Copy>, made: bool },
    /// These bytes do: a redirect, a 404, the page of an app that cannot answer. The connection closes after them.
    Bytes(Arc<[u8]>),
    /// The visitor asks the app himself.
    Ask,
    /// The app was asked and did not answer in time: it is not asked once more for this visitor.
    OverTime,
}

/// The address and the door of a page, when the request is one for a page that is kept for everybody.
#[must_use]
pub fn page_of(kept: &Kept, site: &Arc<Site>, ask: &Ask<'_>, secure: bool, now: u64) -> Option<Id> {
    let rules = rules_of(kept, site, ask)?;
    let text = text_of(&rules, ask)?;
    judged(kept, site, &text, (ask, secure), now).ok().filter(|_| ask.only_cookies(&rules.cookies))
}

/// [`page_of`] for a visitor who asks, and is counted when the memory has nothing for him ([`super::asked`]): when he is one of several that ask for an
/// address which nobody links to, it is a page from now on.
#[must_use]
pub fn page_for(kept: &Kept, site: &Arc<Site>, ask: &Ask<'_>, secure: bool, visitor: Option<Visitor>, now: u64) -> Option<Id> {
    let rules = rules_of(kept, site, ask)?;
    let text = text_of(&rules, ask)?;
    // A port that is none of the site says nothing of the address.
    kept.ports().door(secure, ask.port)?;
    let found = judged(kept, site, &text, (ask, secure), now);
    if let Some(cookie) = ask.other_cookie(&rules.cookies) {
        // He may be signed in: what he asks for says nothing of what others ask for.
        if found.is_ok() {
            kept.came_with(cookie, visitor, now);
        }
        return None;
    }
    match found {
        Ok(id) => Some(id),
        Err(why) => match kept.missed(&site.root, &text, visitor, why, now) {
            Then::Again => match judged(kept, site, &text, (ask, secure), now) {
                Ok(id) => Some(id),
                Err(why) => {
                    kept.is_not(&site.root, &text, why);
                    None
                }
            },
            Then::App => None,
        },
    }
}

fn rules_of(kept: &Kept, site: &Arc<Site>, ask: &Ask<'_>) -> Option<Arc<Rules>> {
    if !kept.open(site) || !ask.host.eq_ignore_ascii_case(&kept.host()) {
        return None;
    }
    kept.rules(&site.root)
}

fn text_of(rules: &Rules, ask: &Ask<'_>) -> Option<String> {
    let mut text = String::new();
    address(&rules.ignored, ask.path, ask.query, &mut text).then_some(text)
}

/// The page at `text`, or why there is none for everybody.
fn judged(kept: &Kept, site: &Arc<Site>, text: &str, (ask, secure): (&Ask<'_>, bool), now: u64) -> Result<Id, Why> {
    let (path, query) = text.split_once('?').unwrap_or((text, ""));
    let (_plan, _says) = kept.keeps(&site.root, path, query)?;
    let id = Id { root: site.root, text: Arc::from(text), door: kept.ports().door(secure, ask.port).ok_or(Why::Settings)? };
    kept.refused(&id, now).map_or(Ok(id), Err)
}

/// The way of a request for the page `id`: the copy that is there, or the first render, which everybody who asks at the same time waits for. The visitor
/// is counted at the page that he gets, or with the reason why there is none.
pub fn first(kept: &Kept, app: &dyn App, id: &Id, ask: &Ask<'_>, visitor: Option<Visitor>, wait: Duration, times: Times) -> Found {
    let wants = Class { door: id.door, phone: ask.on_a_phone(), language: ask.language() };
    let given = |copy: Arc<Copy>, made: bool| {
        copy.saw(visitor, times.now);
        Found::Copy { copy, made }
    };
    // Whether he is asked for again or not: this request is on its way already.
    let not = |why: Why, found: Found| match kept.missed(&id.root, &id.text, visitor, why, times.now) {
        Then::Again | Then::App => found,
    };
    // Twice at most: who waited for the page of a computer and holds a phone asks once more.
    for turn in 0..2 {
        if let Some(copy) = kept.copy_of(id, ask) {
            return given(copy, turn > 0);
        }
        let end = match kept.flights().join(id, wait) {
            Join::Lead(lead) => {
                // Between the look and the start somebody else may have ended.
                if let Some(copy) = kept.copy_of(id, ask) {
                    lead.end(End::Kept(Arc::clone(&copy)));
                    return given(copy, false);
                }
                let rendered = render::page(kept, app, id, wants, Haste::Visitor, times);
                lead.end(rendered.end.clone());
                match rendered.end {
                    End::Kept(copy) => return given(copy, true),
                    end => Some(end),
                }
            }
            Join::Followed(end) => end,
        };
        match end {
            // For this visitor it may be of another class: the loop looks.
            Some(End::Kept(_)) => {}
            Some(End::Passes(copy)) if copy.class == class_of(copy.parts.varies, ask, id.door) => return not(Why::NoRoom, Found::Copy { copy, made: true }),
            Some(End::Passes(_)) => return not(Why::NoRoom, Found::Ask),
            Some(End::Public(answer)) if !answer.is_empty() => return not(Why::Answers(status_of(&answer)), Found::Bytes(answer)),
            Some(End::Failed { answer, .. }) if !answer.is_empty() => return not(Why::Fails, Found::Bytes(answer)),
            Some(End::OverTime) => return not(Why::OverTime, Found::OverTime),
            Some(End::Private(why)) => return not(why, Found::Ask),
            Some(End::Public(_) | End::Failed { .. }) => return not(Why::Fails, Found::Ask),
            None => return Found::Ask,
        }
    }
    Found::Ask
}

/// The status of an answer as it goes over the wire; 0 for one that has none.
fn status_of(answer: &[u8]) -> u16 {
    answer.get(9..12).and_then(|digits| std::str::from_utf8(digits).ok()).and_then(|digits| digits.parse().ok()).unwrap_or(0)
}

impl Kept {
    /// The counts for the status of the proxy: renders, renders that changed nothing, failures.
    #[must_use]
    pub fn rendered(&self) -> (u64, u64, u64) {
        let read = |count: &std::sync::atomic::AtomicU64| count.load(Ordering::Relaxed);
        (read(&self.counts.renders), read(&self.counts.unchanged), read(&self.counts.failed))
    }
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;

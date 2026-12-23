//! The way of a request to a page: from the memory when it is there ([`Seat::give`], for every request, before anything else), and else by one
//! render for everybody who asks ([`first`]).

use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use super::{
    ask::{address, Ask, Class, Door},
    copy::{Copy, DateLine, Kind},
    flight::Join,
    render::{self, App, Haste, Times},
    table::View,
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
    /// whether the connection may carry another request.
    #[allow(clippy::too_many_arguments)]
    pub fn give<'s>(&'s mut self, sites: &Sites, head: &'s [u8], server_name: Option<&str>, secure: bool, hsts: bool, now: u64, may_keep: bool, out: &mut Vec<u8>) -> Option<Given<'s>> {
        self.look(sites, head, server_name, secure, hsts, now, How::One { may_keep }, out)
    }

    /// [`Seat::give`] for a request of HTTP/2, whose head was written as one of HTTP/1.1: `out` gets the block of the headers.
    pub fn give_in_blocks<'s>(&'s mut self, sites: &Sites, head: &'s [u8], server_name: Option<&str>, hsts: bool, now: u64, out: &mut Vec<u8>) -> Option<Given<'s>> {
        self.look(sites, head, server_name, true, hsts, now, How::Two, out)
    }

    #[allow(clippy::too_many_arguments)]
    fn look<'s>(&'s mut self, sites: &Sites, head: &'s [u8], server_name: Option<&str>, secure: bool, hsts: bool, now: u64, how: How, out: &mut Vec<u8>) -> Option<Given<'s>> {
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
        let turn = shared.kept.turn();
        if *seen != turn {
            *view = shared.kept.view();
            *seen = turn;
        }
        let copy = view.find(&ask, secure, &mut self.text).filter(|copy| copy.has_form(&ask))?;
        let date = self.date.get_or_insert_with(|| DateLine::at(now));
        date.turn(now);
        copy.touch(now);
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
    if !kept.open(site) || !ask.host.eq_ignore_ascii_case(&kept.host()) {
        return None;
    }
    let rules = kept.rules(&site.root)?;
    let mut text = String::new();
    if !ask.only_cookies(&rules.cookies) || !address(&rules.ignored, ask.path, ask.query, &mut text) {
        return None;
    }
    let (path, query) = text.split_once('?').unwrap_or((&text, ""));
    kept.keeps(&site.root, path, query)?;
    let id = Id { root: site.root, text: Arc::from(text), door: kept.ports().door(secure, ask.port)? };
    kept.refused(&id, now).is_none().then_some(id)
}

/// The way of a request for the page `id`: the copy that is there, or the first render, which everybody who asks at the same time waits for.
pub fn first(kept: &Kept, app: &dyn App, id: &Id, ask: &Ask<'_>, wait: Duration, times: Times) -> Found {
    let wants = Class { door: id.door, phone: ask.on_a_phone(), language: ask.language() };
    // Twice at most: who waited for the page of a computer and holds a phone asks once more.
    for turn in 0..2 {
        if let Some(copy) = kept.copy_of(id, ask) {
            copy.touch(times.now);
            return Found::Copy { copy, made: turn > 0 };
        }
        let end = match kept.flights().join(id, wait) {
            Join::Lead(lead) => {
                // Between the look and the start somebody else may have ended.
                if let Some(copy) = kept.copy_of(id, ask) {
                    lead.end(End::Kept(Arc::clone(&copy)));
                    return Found::Copy { copy, made: false };
                }
                let rendered = render::page(kept, app, id, wants, Haste::Visitor, times);
                lead.end(rendered.end.clone());
                match rendered.end {
                    End::Kept(copy) => {
                        copy.touch(times.now);
                        return Found::Copy { copy, made: true };
                    }
                    end => Some(end),
                }
            }
            Join::Followed(end) => end,
        };
        match end {
            // For this visitor it may be of another class: the loop looks.
            Some(End::Kept(_)) => {}
            Some(End::Public(answer) | End::Failed { answer, .. }) if !answer.is_empty() => return Found::Bytes(answer),
            Some(End::OverTime) => return Found::OverTime,
            Some(End::Public(_) | End::Failed { .. } | End::Private(_)) | None => return Found::Ask,
        }
    }
    Found::Ask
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

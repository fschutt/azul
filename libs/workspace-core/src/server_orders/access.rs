//! What opens the mailboxes of a server, and taking it away from a person, with the orders of [`azlin_root::mail`].
//!
//! ```text
//! look:  ListMailboxes, as often as the list has pages; ListServer
//! take:  LockMailbox for each mailbox of the person; EndWays for the rest
//! ```
//!
//! Each order looks again before it answers, so what this module calls gone was seen to be gone.

use std::collections::{BTreeMap, BTreeSet};

use azlin_orders::Ended;
use azlin_root::{
    mail::{
        ways::{Found, Kind, Lock, Mailbox, Next, Registered, Sender, Sends, Way, WholeServer},
        Address, Done, Locked, No, Order,
    },
    Seen as Read, Shown,
};

use super::{mail::UNSURE, Known, OwnedServer, Rng, Sent};
use crate::{
    access::{
        model::{outside_names, Entry, Ref, RefKind, Seen, MAX_REFS},
        seam::{Off, Taken},
    },
    mesh::clean_text,
    timing::unix_from_iso,
    words::{Outcome, Words},
};

/// How many ways in one order ends.
const AT_ONCE: usize = 500;
/// How many letters of the name of a relay, a hook or a list are shown.
const NAME_LETTERS: usize = 40;

/// All mailboxes of a server, or the first ones of too many.
enum All {
    Whole(Vec<Mailbox>),
    Cut(Vec<Mailbox>),
}

/// What came of the lock of one mailbox.
enum LockedOne {
    Done(Locked),
    /// The server has no such mailbox.
    NoMailbox,
}

fn way_of(item: &Ref) -> Option<Way> {
    let id = |text: &str| text.to_string().try_into().ok();
    if item.kind == RefKind::MailApp {
        return Some(Way::Registered { id: id(&item.id)? });
    }
    let (mailbox, own) = item.id.split_once('/')?;
    let (mailbox, id) = (id(mailbox)?, id(own)?);
    match item.kind {
        RefKind::AppPassword => Some(Way::AppPassword { mailbox, id }),
        RefKind::ApiKey => Some(Way::ApiKey { mailbox, id }),
        RefKind::MailGrant => Some(Way::Program { mailbox, id }),
        RefKind::Mailbox
        | RefKind::MailApp
        | RefKind::AdminPassword
        | RefKind::SiteMember
        | RefKind::PreviewLinks
        | RefKind::SshKey
        | RefKind::Machine
        | RefKind::DriveMember
        | RefKind::PageSender
        | RefKind::DeployKey
        | RefKind::ServerAccount
        | RefKind::OrderKey => None,
    }
}

fn item_of(way: &Way, label: String) -> Ref {
    match way {
        Way::AppPassword { mailbox, id } => Ref::new(RefKind::AppPassword, format!("{}/{}", mailbox.as_str(), id.as_str()), label),
        Way::ApiKey { mailbox, id } => Ref::new(RefKind::ApiKey, format!("{}/{}", mailbox.as_str(), id.as_str()), label),
        Way::Program { mailbox, id } => Ref::new(RefKind::MailGrant, format!("{}/{}", mailbox.as_str(), id.as_str()), label),
        Way::Registered { id } => Ref::new(RefKind::MailApp, id.as_str(), label),
    }
}

/// Seconds since 1970, when the mail server says when a thing was made.
fn made_at(made: &Read<Shown>) -> Option<u64> {
    match made {
        Read::Known(text) => unix_from_iso(text.as_str()).and_then(|at| u64::try_from(at).ok()),
        Read::NotKnown => None,
    }
}

fn join(to: &[Shown]) -> String {
    to.iter().map(Shown::as_str).collect::<Vec<_>>().join(", ")
}

/// The name of a kind on the page of an administrator. It is the one that the mail server has for it.
fn name_of(kind: Kind) -> &'static str {
    match kind {
        Kind::CatchAll => "Catch-all",
        Kind::List => "MailingList",
        Kind::Hook => "MtaHook",
        Kind::Milter => "MtaMilter",
        Kind::WebHook => "WebHook",
        Kind::Script => "SieveSystemScript",
        Kind::Relay => "MtaRoute",
        Kind::Copy => "azdrive",
    }
}

/// What the server itself sends elsewhere, a line for each.
fn outside_of(sends: &BTreeMap<Kind, Read<Vec<Sender>>>) -> Vec<String> {
    let mut outside = Vec::new();
    for kind in Kind::ALL {
        let name = name_of(kind);
        match sends.get(&kind) {
            Some(Read::Known(senders)) => outside.extend(senders.iter().map(|sender| {
                let arrow = if sender.to.is_empty() { "" } else { " \u{2192} " };
                // a line is cut at its end, and whoever gave the name could make it long enough to hide where the mail goes
                format!("{name} {}{arrow}{}", clean_text(sender.name.as_str(), NAME_LETTERS), join(&sender.to))
            })),
            // an older server does not name every kind
            Some(Read::NotKnown) | None => outside.push(format!("{name}?")),
        }
    }
    outside
}

/// What the access page shows. A part that the server could not read makes the list a cut one: nothing is proven with it.
fn seen_of(all: &All, server: &WholeServer) -> Seen {
    let (mailboxes, mut cut) = match all {
        All::Whole(mailboxes) => (mailboxes, false),
        All::Cut(mailboxes) => (mailboxes, true),
    };
    let mut entries = Vec::new();
    // before the rules of the mailboxes: the list is cut somewhere, and a hundred rules would hide a relay
    let mut outside = outside_of(&server.sends);
    for mailbox in mailboxes {
        let address = mailbox.address.as_str();
        let mark = match &mailbox.lock {
            Lock::None => "",
            Lock::With(mark) => mark.as_str(),
        };
        let person = || Some(address.to_string());
        entries.push(Entry { item: Ref::new(RefKind::Mailbox, address, mark), person: person(), made_at: None });
        match &mailbox.ways {
            Read::Known(ways) => entries.extend(ways.iter().map(|Found { way, name, made }| Entry {
                item: item_of(way, format!("{} ({address})", name.as_str())),
                person: person(),
                made_at: made_at(made),
            })),
            Read::NotKnown => cut = true,
        }
        match &mailbox.sends {
            Read::Known(sends) => outside.extend(sends.iter().map(|sends| match sends {
                Sends::Rule { to } => format!("{address} \u{2192} {}", join(to)),
                Sends::Script { name } => format!("{address}: Sieve {}", name.as_str()),
            })),
            Read::NotKnown => outside.push(format!("{address}?")),
        }
    }
    match &server.registered {
        Read::Known(registered) => entries.extend(registered.iter().map(|program| Entry {
            item: Ref::new(RefKind::MailApp, program.id.as_str(), program.name.as_str()),
            person: program.contacts.first().map(|contact| contact.as_str().to_string()),
            made_at: made_at(&program.made),
        })),
        Read::NotKnown => cut = true,
    }
    let cut = cut || entries.len() > MAX_REFS;
    entries.truncate(MAX_REFS);
    Seen { entries, cut, outside: outside_names(outside), ..Seen::default() }
}

/// Whether the mail server could say of every part of the lock that it is done.
fn is_shut(locked: &Locked) -> bool {
    let Locked { mark: _, ways_in, programs, notices, sends, copy: _ } = locked;
    *ways_in != Read::NotKnown && [programs, notices, sends].into_iter().all(|part| *part != Read::NotKnown)
}

impl OwnedServer<'_> {
    fn all_mailboxes(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<All> {
        let (mut all, mut from) = (Vec::new(), 0);
        loop {
            let sent = self.mail(known, Order::ListMailboxes { from }, rng);
            let Done::Mailboxes(page) = self.mail_done("", sent)? else { return Err(self.no_answer()) };
            all.extend(page.list);
            match page.next {
                Next::End => return Ok(All::Whole(all)),
                Next::At(_) if all.len() > MAX_REFS => return Ok(All::Cut(all)),
                // a server that somebody else took over could lead this in a circle
                Next::At(next) if next > from && next as usize == all.len() => from = next,
                Next::At(_) => return Err(self.no_answer()),
            }
        }
    }

    fn whole_server(&self, known: &mut Known, rng: &mut dyn Rng) -> Outcome<WholeServer> {
        let sent = self.mail(known, Order::ListServer, rng);
        let Done::WholeServer(server) = self.mail_done("", sent)? else { return Err(self.no_answer()) };
        Ok(server)
    }

    /// What lets people in at the mail server of this server: the mailboxes, the app passwords, API keys and signed-in programs on them, the registered
    /// programs, and what sends mail elsewhere.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, or does not answer.
    pub fn look_at_mail(&self, known: &mut Known, rng: &mut dyn Rng) -> Result<Seen, Off> {
        let all = self.all_mailboxes(known, rng).map_err(Off::unreachable)?;
        let server = self.whole_server(known, rng).map_err(Off::unreachable)?;
        Ok(seen_of(&all, &server))
    }

    fn lock_one(&self, known: &mut Known, address: &str, rng: &mut dyn Rng) -> Result<LockedOne, Off> {
        let Ok(name) = Address::try_from(address.to_string()) else {
            // an order cannot name it. Most often it is the address of a person whose mail is elsewhere
            let (All::Whole(all) | All::Cut(all)) = self.all_mailboxes(known, rng).map_err(Off::unreachable)?;
            return if all.iter().any(|mailbox| mailbox.address.as_str().eq_ignore_ascii_case(address)) {
                Err(Off::refused(Words::new("azworkspace-mail-failed").arg("address", address).arg("detail", "")))
            } else {
                Ok(LockedOne::NoMailbox)
            };
        };
        let sent = self.mail(known, Order::LockMailbox { address: name }, rng);
        if let Sent::Ended(Ended::No(azlin_root::No::Mail(No::NoMailbox | No::NoDomain))) = sent {
            return Ok(LockedOne::NoMailbox);
        }
        if let Sent::Ended(Ended::NotKnown(_)) = sent {
            return Err(Off::unreachable(Words::new(UNSURE).arg("address", address)));
        }
        let Done::Locked(locked) = self.mail_done(address, sent).map_err(Off::unreachable)? else { return Err(Off::unreachable(self.no_answer())) };
        Ok(LockedOne::Done(locked))
    }

    /// Ends these ways in, and answers with the ones that are still there.
    fn end_ways(&self, known: &mut Known, ways: BTreeSet<Way>, rng: &mut dyn Rng) -> Result<BTreeSet<Way>, Off> {
        let sent = self.mail(known, Order::EndWays { ways }, rng);
        let Done::EndedWays(ended) = self.mail_done("", sent).map_err(Off::unreachable)? else { return Err(Off::unreachable(self.no_answer())) };
        match ended.still {
            Read::Known(still) => Ok(still),
            Read::NotKnown => Err(Off::unreachable(self.no_answer())),
        }
    }

    /// The programs that name `person` as their contact.
    fn registered_by(&self, known: &mut Known, person: &str, rng: &mut dyn Rng) -> Result<Vec<Registered>, Off> {
        let server = self.whole_server(known, rng).map_err(Off::unreachable)?;
        match server.registered {
            Read::Known(registered) => Ok(registered.into_iter().filter(|program| program.contacts.iter().any(|contact| contact.as_str().eq_ignore_ascii_case(person))).collect()),
            Read::NotKnown => Err(Off::unreachable(self.no_answer())),
        }
    }

    /// Locks the mailboxes among `items` and ends the other ones. With `whole` also the mailbox of `address`, and the registered programs that name this
    /// address as their contact.
    ///
    /// Each is taken away by itself. A mailbox that cannot be locked, for example, is in [`Taken::stuck`] with the reason, and the app passwords end all the
    /// same. What happened can be done again.
    pub fn take_from_mail(&self, known: &mut Known, address: Option<&str>, items: &[Ref], whole: bool, rng: &mut dyn Rng) -> Taken {
        let person = address.filter(|_| whole);
        let mut taken = Taken::default();
        let mut mailboxes: Vec<&str> = items.iter().filter(|item| item.kind == RefKind::Mailbox).map(|item| item.id.as_str()).collect();
        let is_named = |address: &str| mailboxes.iter().any(|mailbox| mailbox.eq_ignore_ascii_case(address));
        let own = person.filter(|address| !is_named(address));
        let named = mailboxes.len();
        mailboxes.extend(own);
        for (at, mailbox) in mailboxes.into_iter().enumerate() {
            let item = Ref::new(RefKind::Mailbox, mailbox, "");
            match self.lock_one(known, mailbox, rng) {
                Ok(LockedOne::Done(locked)) => {
                    (if is_shut(&locked) { &mut taken.gone } else { &mut taken.left }).push(item);
                    taken.marks.push((mailbox.to_ascii_lowercase(), locked.mark.as_str().to_string()));
                }
                Ok(LockedOne::NoMailbox) if at < named => taken.gone.push(item),
                // the mail of this person is elsewhere
                Ok(LockedOne::NoMailbox) => {}
                Err(off) => taken.stuck_with([item], off),
            }
        }

        let (others, unnamed): (Vec<&Ref>, Vec<&Ref>) = items.iter().filter(|item| item.kind != RefKind::Mailbox).partition(|item| way_of(item).is_some());
        // nothing on a mail server has such an id, so it was not ended either
        taken.left.extend(unnamed.into_iter().cloned());
        let mut ways: Vec<(Way, Ref)> = others.into_iter().filter_map(|item| Some((way_of(item)?, item.clone()))).collect();
        if let Some(person) = person {
            match self.registered_by(known, person, rng) {
                Ok(programs) => {
                    for program in programs {
                        let way = Way::Registered { id: program.id };
                        if !ways.iter().any(|(named, _)| *named == way) {
                            ways.push((way.clone(), item_of(&way, program.name.as_str().to_string())));
                        }
                    }
                }
                // nobody knows whether one of them is this person's
                Err(off) => taken.stuck_with([], off),
            }
        }
        for some in ways.chunks(AT_ONCE) {
            match self.end_ways(known, some.iter().map(|(way, _)| way.clone()).collect(), rng) {
                Ok(still) => {
                    for (way, item) in some {
                        (if still.contains(way) { &mut taken.left } else { &mut taken.gone }).push(item.clone());
                    }
                    // sign-ins that are left of a registered program
                    let others = still.iter().filter(|way| !ways.iter().any(|(named, _)| named == *way));
                    taken.left.extend(others.map(|way| item_of(way, String::new())));
                }
                Err(off) => taken.stuck_with(some.iter().map(|(_, item)| item.clone()), off),
            }
        }
        taken
    }
}

#[cfg(test)]
#[path = "access_test.rs"]
mod access_test;

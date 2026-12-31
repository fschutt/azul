//! Whose each thing is that a reading of a place shows, for the removal of one person. Pure: no clock, no network.
//!
//! A thing is theirs when the place names them, or an administrator noted it (a holding). For the rest nobody can know it: the mail server does not say who made
//! an app password on somebody else's mailbox. When that somebody could have been the person, a person is asked by the name of the thing.
//!
//! What cannot be known is not guessed. The log of a server says "Clara, laptop" for a session because the certificate has this name, and whoever made the
//! certificate chose it. So such a session is asked about too.

use std::collections::BTreeSet;

use crate::{
    access::{
        model::{Account, AccountUse, Book, Cause, Entry, Gone, Hand, Job, Place, Ref, RefKind, Refs, Seen, SessionBy, Sessions},
        plan::{is_admin, is_nobodys, wanted_who},
        way::{AtPlace, ClosedBy, Known, Whose, Word},
    },
    admin_model::{Who, Workspace},
    words::Words,
};

/// A thing at a place, and whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub item: Ref,
    pub whose: Whose,
    pub closes: ClosedBy,
    /// The accounts of the server that end with this key, because nobody else signs in there.
    pub ends: Vec<String>,
}

/// What a reading of a place says about the person of a job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judged {
    /// Without what is somebody else's.
    pub ways: Vec<Found>,
    /// Why the reading does not show every way in. Empty: it does.
    pub part: Vec<Words>,
    /// What a person has to do that no reading shows.
    pub tasks: Vec<Hand>,
}

/// What of a place the job is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    /// All that the person has there.
    AllOfTheirs,
    /// What stands in [`Job::about`], for example the key on a lost laptop. The person keeps the rest.
    OnlyNamed,
    /// The person may be here. It is about what an administrator can leave behind for later.
    LeftBehind,
}

/// A mailbox of the person.
struct Own<'a> {
    address: &'a str,
    is_locked: bool,
}

struct Judge<'a> {
    ws: &'a Workspace,
    book: &'a Book,
    job: &'a Job,
    who: Who,
    place: &'a Place,
    seen: &'a Seen,
    scope: Scope,
    /// They ran the servers and do not any more.
    admin: bool,
    out: Judged,
}

/// The ways in that the reading `seen` of `place` shows, for the person of `job`. `day` is the day by which the lists of the workspace count.
///
/// This is the only place that decides whose a thing is. The sheet before a removal, the removal itself and its end all ask it.
#[must_use]
pub fn ways_in(ws: &Workspace, job: &Job, place: &Place, seen: &Seen, day: u32) -> Judged {
    let (book, who) = (&ws.access, job.who());
    let is_changed = job.cause == Cause::Changed;
    let scope = match job.cause {
        Cause::Device(_) | Cause::CameBack => Scope::OnlyNamed,
        Cause::Removed => Scope::AllOfTheirs,
        Cause::Changed if wanted_who(ws, book, &who, place, day) => Scope::LeftBehind,
        Cause::Changed => Scope::AllOfTheirs,
    };
    let admin = job.admin && !(is_changed && is_admin(ws, &who.id));
    let mut judge = Judge { ws, book, job, who, place, seen, scope, admin, out: Judged { part: seen.part.clone(), ..Judged::default() } };
    match place {
        Place::Mail { server } => judge.mail(server),
        Place::Shell { .. } => judge.shell(),
        Place::MailAdmin { .. } | Place::Previews { .. } => judge.without_owner(),
        Place::DeployKeys { .. } => judge.deploy_keys(),
        Place::Shared => judge.shared(),
        Place::Site { .. } | Place::Mesh | Place::Drive { .. } | Place::Pages => judge.members(),
    }
    judge.out
}

impl Judge<'_> {
    /// Whether `named`, an id or an address, is the person of the job. Somebody new with the same address is another one.
    fn is_person(&self, named: &str) -> bool {
        self.who.is(named) && self.ws.person(named).is_none_or(|person| person.id == self.who.id)
    }

    fn is_his(&self, entry: &Entry) -> bool {
        self.book.owner_of(self.place, entry).is_some_and(|owner| self.is_person(&owner))
    }

    fn is_named(&self, item: &Ref) -> bool {
        self.job.about.iter().any(|way| way.is(self.place, item))
    }

    /// Whose a thing is that is not nobody's: it is theirs, or somebody else's.
    fn theirs(&self, entry: &Entry) -> Whose {
        if self.is_named(&entry.item) {
            // Something that was taken away is there again. When the person is here, or another machine can have the name by now, it may be right that it is.
            let is_sure = self.job.cause != Cause::CameBack || !(entry.item.comes_again() || self.ws.person_who(&self.who).is_some());
            return if is_sure { Whose::Theirs } else { Whose::Nobodys };
        }
        if self.scope == Scope::AllOfTheirs && self.is_his(entry) {
            return Whose::Theirs;
        }
        match self.was_taken(entry) {
            true if entry.item.comes_again() => Whose::Nobodys,
            true => Whose::Theirs,
            false => Whose::SomebodyElses,
        }
    }

    /// Whether it was taken away from the person here before, for example a key that a program of an account writes into its file again. Nobody noted since
    /// then that it is somebody else's.
    fn was_taken(&self, entry: &Entry) -> bool {
        let gone = self.book.gone.iter().find(|gone| gone.place == *self.place && gone.person == self.who.id && gone.item.same(&entry.item));
        let is_theirs_still = |gone: &Gone| match self.scope {
            Scope::AllOfTheirs => true,
            Scope::OnlyNamed | Scope::LeftBehind => gone.lost && matches!(self.job.cause, Cause::Device(_)),
        };
        // the place names a mailbox for a thing on it, and that says nothing about who made it
        let owner = self.book.holdings.iter().find(|held| held.place == *self.place && held.item.same(&entry.item));
        gone.is_some_and(is_theirs_still) && owner.is_none_or(|held| self.is_person(&held.person))
    }

    /// Whether a thing that belongs to nobody is asked about: the person who leaves may have it.
    fn asks_about_nobodys(&self) -> bool {
        self.job.cause == Cause::Removed || self.admin
    }

    /// [`Self::theirs`], and a question for a thing without an owner.
    fn theirs_or_nobodys(&self, entry: &Entry) -> Whose {
        match self.theirs(entry) {
            Whose::SomebodyElses if self.asks_about_nobodys() && is_nobodys(self.ws, self.book, self.place, entry) => Whose::Nobodys,
            whose => whose,
        }
    }

    fn found(&mut self, item: &Ref, whose: Whose, closes: ClosedBy) {
        self.found_with(item, whose, closes, Vec::new());
    }

    fn found_with(&mut self, item: &Ref, whose: Whose, closes: ClosedBy, ends: Vec<String>) {
        if whose != Whose::SomebodyElses {
            self.out.ways.push(Found { item: item.clone(), whose, closes, ends });
        }
    }

    /// A site, the runners, a drive, the senders of the pages: a list of members.
    fn members(&mut self) {
        let seen = self.seen;
        for entry in &seen.entries {
            self.found(&entry.item, self.theirs_or_nobodys(entry), ClosedBy::Order);
        }
        if self.scope == Scope::OnlyNamed && self.job.about.iter().all(|way| way.place != *self.place) {
            return;
        }
        match self.place {
            Place::Site { host, .. } if self.job.cause == Cause::Removed => {
                self.out.tasks.extend(seen.open_mode.iter().map(|mode| Hand::SiteSignIn { host: host.clone(), mode: mode.clone() }));
            }
            // whoever had a device in the drive has the key of the files
            Place::Drive { id } if self.out.ways.iter().any(|way| way.whose == Whose::Theirs) => self.out.tasks.push(Hand::DriveKey { id: id.clone() }),
            _ => {}
        }
    }

    /// The administrator's password and the preview links. Whoever ran the servers may know the ones that were there.
    fn without_owner(&mut self) {
        let seen = self.seen;
        let known = self.job.at(self.place).map_or(&Known::First, |at| &at.known);
        for entry in seen.entries.iter().filter(|_| self.admin) {
            let is_known = match known {
                Known::First | Known::Again => true,
                Known::These(ids) => ids.contains(&entry.item.id),
            };
            if is_known {
                self.found(&entry.item, Whose::Theirs, ClosedBy::Order);
            }
        }
    }

    /// A CI job goes on with the key. So a person decides about each one that the person made: a new key takes its place, or it stays.
    fn deploy_keys(&mut self) {
        let seen = self.seen;
        let is_asked = matches!(self.job.cause, Cause::Removed | Cause::Device(_));
        for entry in &seen.entries {
            let whose = if self.is_named(&entry.item) || (is_asked && self.is_his(entry)) { Whose::Nobodys } else { Whose::SomebodyElses };
            self.found(&entry.item, whose, ClosedBy::Order);
        }
    }

    /// The members of the shared workspace, their computers and the invitations.
    fn shared(&mut self) {
        let seen = self.seen;
        let leaves = matches!(self.job.cause, Cause::Removed);
        let member = self.job.member.as_deref().filter(|id| !id.is_empty());
        let is_member = |entry: &Entry| member == Some(entry.item.id.as_str()) || entry.person.as_deref().is_some_and(|person| self.is_person(person));
        let is_there = seen.entries.iter().any(|entry| entry.item.kind == RefKind::Member && is_member(entry));
        let lost = match &self.job.cause {
            Cause::Device(name) => Some(name.as_str()),
            Cause::Removed | Cause::Changed | Cause::CameBack => None,
        };
        let whose_is = |entry: &Entry| {
            let of_them = entry.person.as_deref().is_some_and(|person| member == Some(person) || self.is_person(person));
            match entry.item.kind {
                _ if self.is_named(&entry.item) => self.theirs(entry),
                RefKind::Member if leaves && is_member(entry) => Whose::Theirs,
                RefKind::Member if entry.person.is_none() && self.asks_about_nobodys() => Whose::Nobodys,
                // a member goes with all computers
                RefKind::Computer if leaves && of_them => if is_there { Whose::WithAnother } else { Whose::Theirs },
                // the name of the computer is what it said of itself. Another one of the same person may be the lost one
                RefKind::Computer if of_them => match lost {
                    Some(name) if entry.item.label.eq_ignore_ascii_case(name) => Whose::Theirs,
                    Some(_) => Whose::Nobodys,
                    None => Whose::SomebodyElses,
                },
                RefKind::Invitation if leaves && of_them => Whose::Theirs,
                // whoever wrote it knows its code
                RefKind::Invitation if leaves && entry.maker.as_deref().is_some_and(|maker| member == Some(maker) || self.is_person(maker)) => Whose::Nobodys,
                _ => Whose::SomebodyElses,
            }
        };
        let all: Vec<(&Ref, Whose)> = seen.entries.iter().map(|entry| (&entry.item, whose_is(entry))).collect();
        for (item, whose) in all {
            self.found(item, whose, ClosedBy::Order);
        }
    }

    // ---- the mail server ----

    /// Whether the mailbox has the mark that the last lock wrote into it.
    fn is_locked(&self, server: &str, mailbox: &Ref) -> bool {
        self.book.mark(server, &mailbox.id).is_some_and(|mark| !mark.is_empty() && mark == mailbox.label)
    }

    fn mail(&mut self, server: &str) {
        let seen = self.seen;
        let mut boxes: Vec<Own<'_>> = Vec::new();
        for entry in seen.entries.iter().filter(|entry| entry.item.kind == RefKind::Mailbox) {
            let whose = match self.theirs(entry) {
                Whose::Theirs => {
                    let is_locked = self.is_locked(server, &entry.item);
                    boxes.push(Own { address: &entry.item.id, is_locked });
                    if is_locked { Whose::Locked } else { Whose::Theirs }
                }
                // a member makes no mailboxes: only somebody who ran the server may have a second one
                Whose::SomebodyElses if self.admin && !self.is_locked(server, &entry.item) && is_nobodys(self.ws, self.book, self.place, entry) => Whose::Nobodys,
                whose => whose,
            };
            self.found(&entry.item, whose, ClosedBy::Order);
        }
        let has_rights = |entry: &Entry| entry.item.kind == RefKind::MailRights && entry.person.as_deref().is_some_and(|address| boxes.iter().any(|own| own.address.eq_ignore_ascii_case(address)));
        // somebody whose mailbox administers the mail server could do what an administrator can, whatever the lists say
        let runs_mail = self.admin || (self.scope == Scope::AllOfTheirs && seen.entries.iter().any(has_rights));
        for entry in seen.entries.iter().filter(|entry| entry.item.kind != RefKind::Mailbox) {
            let kind = entry.item.kind;
            let closes = if matches!(kind, RefKind::MailSends | RefKind::MailRights) { ClosedBy::APerson } else { ClosedBy::Order };
            let own = entry.person.as_deref().and_then(|address| boxes.iter().find(|own| own.address.eq_ignore_ascii_case(address)));
            let is_theirs = self.theirs(entry);
            let whose = match (own, kind) {
                // the lock ends everything that opens the mailbox
                (Some(own), _) if !own.is_locked => Whose::WithAnother,
                // Nobody signs in at a locked mailbox. When the next person has it, its rights are that person's.
                (Some(_), RefKind::MailRights) => Whose::SomebodyElses,
                (Some(own), _) if self.is_handed_over(own.address) => Whose::SomebodyElses,
                (Some(_), _) => Whose::Theirs,
                (None, _) if is_theirs != Whose::SomebodyElses => is_theirs,
                // the person is still here, and it is on the own mailbox
                (None, _) if entry.person.as_deref().is_some_and(|address| self.is_person(address)) => Whose::SomebodyElses,
                // A new administrator's password ends all of them.
                (None, RefKind::MailGrant) => Whose::SomebodyElses,
                (None, _) if runs_mail => Whose::Nobodys,
                (None, _) => Whose::SomebodyElses,
            };
            self.found(&entry.item, whose, closes);
        }
    }

    /// The successor got a password for the mailbox: what is new in it is the successor's.
    fn is_handed_over(&self, address: &str) -> bool {
        self.book.kept(address).is_some_and(|kept| kept.is_handed_over)
    }

    // ---- a server ----

    fn shell(&mut self) {
        let (seen, admin) = (self.seen, self.admin);
        let is_key = |entry: &&Entry| entry.item.kind == RefKind::SshKey;
        // the keys of theirs that are still in a file, and the ones that were
        let here: BTreeSet<&str> = seen.entries.iter().filter(is_key).filter(|entry| self.theirs(entry) == Whose::Theirs).map(|entry| entry.item.id.as_str()).collect();
        let gone = self.book.gone.iter().filter(|gone| gone.place == *self.place && gone.item.kind == RefKind::SshKey && gone.person == self.who.id && self.counts_gone(&gone.item, gone.lost)).map(|gone| gone.item.id.as_str());
        let taken = self.job.ways.iter().filter(|way| way.way.place == *self.place && way.way.item.kind == RefKind::SshKey && way.goes()).map(|way| way.way.item.id.as_str());
        let theirs: BTreeSet<&str> = here.iter().copied().chain(gone).chain(taken).collect();
        // an account that they could sign in to
        let was_in = |account: &Account| account.keys.iter().chain(&account.had).any(|key| theirs.contains(key.as_str())) || (admin && account.usage == AccountUse::Ours);
        let is_in = |account: &Account| account.keys.iter().any(|key| here.contains(key.as_str()));
        // Somebody who leaves can know a password or have a certificate. On a lost laptop is the key that the job names.
        let may_come_without_a_key = admin || (self.scope == Scope::AllOfTheirs && !theirs.is_empty());

        for entry in &seen.entries {
            // the server does not understand the line, so no order can name it
            let is_line = entry.item.id.starts_with("line-");
            let whose = self.theirs_or_nobodys(entry);
            let ends = match entry.item.kind {
                RefKind::SshKey if whose == Whose::Theirs => self.ends_with(&entry.item),
                _ => Vec::new(),
            };
            match entry.item.kind {
                RefKind::KeySource => {
                    // a certificate of such an authority opens the server without a line in a key file
                    let whose = if may_come_without_a_key { Whose::Nobodys } else { Whose::SomebodyElses };
                    self.found(&entry.item, whose, ClosedBy::APerson);
                }
                RefKind::PasswordSignIn => {
                    let whose = if may_come_without_a_key { Whose::Theirs } else { Whose::SomebodyElses };
                    self.found(&entry.item, whose, ClosedBy::APerson);
                }
                _ => self.found_with(&entry.item, whose, if is_line { ClosedBy::APerson } else { ClosedBy::Order }, ends),
            }
        }
        for item in &seen.own {
            let entry = Entry::of(item.clone());
            if self.theirs(&entry) == Whose::Theirs {
                self.found(item, Whose::OfThisComputer, ClosedBy::APerson);
            }
        }

        match &seen.sessions {
            Sessions::NotKnown if admin || !theirs.is_empty() => self.out.part.push(Words::new("azworkspace-access-open-sessions-unread")),
            Sessions::NotKnown | Sessions::NotAsked => {}
            Sessions::Of(sessions) => {
                let in_a_file: BTreeSet<&str> = seen.accounts.iter().flat_map(|account| &account.keys).map(String::as_str).chain(seen.own.iter().map(|own| own.id.as_str())).collect();
                for session in sessions {
                    let account = seen.accounts.iter().find(|account| account.name == session.account);
                    let is_of_theirs = account.is_some_and(was_in);
                    let whose = match &session.by {
                        // every session of the account ends with the key
                        _ if account.is_some_and(is_in) => Whose::WithAnother,
                        SessionBy::Old(keys) if admin || is_of_theirs || keys.iter().any(|key| theirs.contains(key.as_str())) => Whose::Theirs,
                        SessionBy::Old(_) => Whose::SomebodyElses,
                        SessionBy::Key(key) if theirs.contains(key.as_str()) => Whose::Theirs,
                        SessionBy::Key(key) if in_a_file.contains(key.as_str()) => Whose::SomebodyElses,
                        // the key is in no file any more, and nobody knows who had it
                        SessionBy::Key(_) if admin || is_of_theirs => Whose::Nobodys,
                        SessionBy::Key(_) => Whose::SomebodyElses,
                        // no log says who typed a password
                        SessionBy::Password | SessionBy::NotKnown if may_come_without_a_key || is_of_theirs => Whose::Nobodys,
                        SessionBy::Password | SessionBy::NotKnown => Whose::SomebodyElses,
                    };
                    self.found(&session.item, whose, ClosedBy::Order);
                }
            }
        }

        let mut not_read: Vec<&str> = Vec::new();
        for account in seen.accounts.iter().filter(|account| was_in(account) && !is_in(account)) {
            let Refs::Of(starts) = &account.starts else {
                not_read.push(&account.name);
                continue;
            };
            for item in starts {
                // a file of root, and what root starts: no order changes these
                let closes = if account.usage == AccountUse::Ours || item.id.starts_with(&format!("{}/root-job/", account.name)) { ClosedBy::APerson } else { ClosedBy::Order };
                self.found(item, Whose::Nobodys, closes);
            }
        }
        if !not_read.is_empty() {
            self.out.part.push(Words::new("azworkspace-access-open-remains-unread").arg("names", crate::access::model::outside_name(&not_read.join(", "))));
        }
    }

    /// Whether a key that went from here earlier is one of the job. With a lost device only the keys on it are.
    fn counts_gone(&self, item: &Ref, lost: bool) -> bool {
        match self.scope {
            Scope::AllOfTheirs => true,
            Scope::OnlyNamed => self.is_named(item),
            // the person has the others again
            Scope::LeftBehind => lost,
        }
    }

    /// The accounts in which nobody else signs in, and the ones for which a person said that all their programs end.
    fn ends_with(&self, key: &Ref) -> Vec<String> {
        let opens = |account: &&Account| account.keys.iter().any(|one| *one == key.id);
        let leaves = matches!(self.job.cause, Cause::Removed | Cause::Changed);
        let is_decided = |account: &Account| {
            let everything = Ref::new(RefKind::ServerAccount, account.name.as_str(), "");
            self.job.decided.iter().any(|decided| decided.word == Word::Goes && decided.way.is(self.place, &everything))
        };
        let ends = |account: &&Account| match account.usage {
            AccountUse::OnePerson => leaves || is_decided(account),
            AccountUse::Shared => is_decided(account),
            AccountUse::Ours => false,
        };
        self.seen.accounts.iter().filter(opens).filter(ends).map(|account| account.name.clone()).collect()
    }
}

/// The ids of what a place without owners shows ([`Known::These`]).
#[must_use]
pub fn known_now(at: &AtPlace, seen: &Seen) -> Known {
    match &at.known {
        Known::First | Known::Again => Known::These(seen.entries.iter().map(|entry| entry.item.id.clone()).collect()),
        Known::These(ids) => Known::These(ids.clone()),
    }
}

#[cfg(test)]
#[path = "judge_test.rs"]
mod judge_test;

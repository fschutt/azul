//! What somebody with a permission link to one document reads of the two signed lists ("join me", [`crate::desk`]).
//!
//! The guest checks each line with the key of the device that wrote it, and looks up what that device might do. Both are in the lists. But the lists say much
//! more: who else is a member, which other spaces there are, which other documents have links. None of that is for the guest. So the device that serves the
//! document shows the entries that the guest needs, and in the place of each other one it says only that an entry is hidden there ([`Hidden`]).
//!
//! Example: Anna, Ben and Cleo are members, Anna and Ben have written the document "letter", and Dora has a link to it. Dora's program reads the entries about
//! Anna and Ben, and the one that made her link. In the place where Cleo was let in it reads that an entry is hidden. When Cleo writes her first line, Dora's
//! program does not know the device. It asks again, and from then on it is shown the entries about Cleo.
//!
//! Shown is:
//!
//! - what is about somebody who is needed: the member whose device serves the document, whoever has written a line that the guest asked for, has signed a key
//!   file or has the document open, everybody who ever was a manager of the space (the last one stays, and that is a rule of the list), and whoever signed an
//!   entry that is shown;
//! - the entries about the space and its keys, about the log of this document and the links to it;
//! - the entries `never`, because they say which lines count for nothing.
//!
//! **What this keeps.** With a hidden entry comes the hash that the list has after it. An entry that is shown names the hash of what lies before it, and a
//! line names the hash of both lists as its writer had read them. So nobody can leave out how many entries are hidden, show an entry at another place, or show
//! one that nobody signed: what comes next does not follow then, and the guest's program takes nothing.
//!
//! **What it does not keep.** That a hidden entry does not concern the guest is the word of the device that serves the document, and so of the person whose
//! link the guest has. This device could hide that somebody was put out. Whoever reads the folder itself ([`crate::Document::open_link`]) takes no hidden
//! entry at all.

use std::collections::BTreeSet;

use azlin_seams::{Hash48, MemberId, SpaceId};
use azlin_spaces::SpaceRole;
use azul_storage::DriveError;

use crate::{
    chain::{Chain, ChainOp, Done},
    keys::id16,
    people::People,
    util::{random, Result},
};

const HIDDEN: &[u8] = b"azlin hidden entry v1\0";

/// Where the two signed lists are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// In the folder of the account: every entry is there, and what is none is passed over.
    Drive,
    /// On the device that serves one document to a guest. Some entries are hidden there. Everything else that it shows has to hold: it has read the list itself,
    /// and says of each place that counts for nothing that it is hidden.
    Desk,
}

/// One of the two signed lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum List {
    People,
    Chain,
}

/// What a guest reads in the place of an entry that is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hidden {
    /// The hash that the list has after this place.
    pub(crate) hash: Hash48,
    /// In the chain: how many entries of the people log the last entry that holds names, up to this place. 0 in the people log.
    pub(crate) people: u64,
}

impl Hidden {
    pub(crate) fn encode(&self) -> Vec<u8> {
        [HIDDEN, self.hash.as_bytes().as_slice(), self.people.to_le_bytes().as_slice()].concat()
    }

    /// `None` for an entry, which begins with other letters.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Hidden> {
        let (hash, people) = bytes.strip_prefix(HIDDEN)?.split_first_chunk::<48>()?;
        Some(Hidden { hash: Hash48::from_bytes(*hash), people: u64::from_le_bytes(people.try_into().ok()?) })
    }
}

/// What a guest's program says of an entry that does not hold by what it was shown before. It asks once more then: somebody whose entries were hidden can be
/// needed since.
pub(crate) fn not_shown(key: &str) -> DriveError {
    DriveError::NotArrived { key: key.to_string(), what: "the entries of the list that come before it" }
}

/// Whom an entry of the people log is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Whom {
    /// Whoever reads the list needs it.
    Everybody,
    Member(MemberId),
    Space(SpaceId),
    /// The recovery code, a lockdown and its end. While the account was never locked down they change nothing in what somebody may do.
    Lockdown,
    /// It ends what is over anyway.
    Nobody,
}

/// An entry of the people log that holds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct About {
    pub(crate) seq: u64,
    /// The member whose device signed it. `None`: the key of a recovery code did.
    pub(crate) by: Option<MemberId>,
    pub(crate) whom: Whom,
}

/// What the desk answers when a guest asks which entries are shown that were hidden before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Since {
    /// Another number: the lists are other ones, or another program serves them now, and what was read of them is asked for anew.
    pub(crate) edition: u64,
    /// The entries that some guest was told are hidden, and that are shown now.
    pub(crate) shown: BTreeSet<(List, u64)>,
}

impl Since {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let place = |(list, number): &(List, u64)| {
            let list = match list {
                List::People => 1u8,
                List::Chain => 2,
            };
            [&[list][..], &number.to_le_bytes()].concat()
        };
        [self.edition.to_le_bytes().to_vec(), self.shown.iter().flat_map(place).collect()].concat()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Since> {
        let (edition, rest) = bytes.split_first_chunk::<8>()?;
        let place = |bytes: &[u8]| {
            let (list, number) = bytes.split_first()?;
            let list = match list {
                1 => List::People,
                2 => List::Chain,
                _ => return None,
            };
            Some((list, u64::from_le_bytes(number.try_into().ok()?)))
        };
        Some(Since { edition: u64::from_le_bytes(*edition), shown: rest.chunks(9).map(place).collect::<Option<_>>()? })
    }
}

/// The two lists that a desk has read, and the document that it serves.
#[derive(Clone, Copy)]
pub(crate) struct Served<'a> {
    pub(crate) people: &'a People,
    pub(crate) chain: &'a Chain,
    /// The name of the folder of the document.
    pub(crate) folder: &'a str,
    /// Another number than before: one of the lists has another history now.
    pub(crate) histories: u64,
}

impl Served<'_> {
    pub(crate) fn next(&self, list: List) -> u64 {
        match list {
            List::People => self.people.next,
            List::Chain => self.chain.next,
        }
    }

    /// What is said in the place `number`, which is there, when its entry is not shown.
    pub(crate) fn hidden(&self, list: List, number: u64) -> Option<Hidden> {
        let len = number + 1;
        match list {
            List::People => self.people.head_as_of(len).map(|hash| Hidden { hash, people: 0 }),
            List::Chain => self.chain.head_as_of(len).map(|hash| Hidden { hash, people: self.chain.people_named_before(len).unwrap_or(0) }),
        }
    }

    /// The members who ever were a manager of the space.
    fn managers(&self) -> impl Iterator<Item = MemberId> + '_ {
        let manager = |done: &Done| match &done.what {
            ChainOp::Create { manager, .. } => Some(manager.clone()),
            ChainOp::Grant { member, role } if role.parse().is_ok_and(|role: SpaceRole| role == SpaceRole::Manager) => Some(member.clone()),
            _ => None,
        };
        self.chain.done.iter().filter_map(manager).filter_map(|id| id16("a member", &id).ok()).map(MemberId::from_bytes)
    }
}

/// How far the lists were when it was worked out who is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settled {
    people: u64,
    chain: u64,
    histories: u64,
    needed: usize,
}

/// Which entries the desk of one document shows to its guests. All guests of the document are shown the same ones, and what was shown once stays so.
#[derive(Debug, Default)]
pub(crate) struct GuestLists {
    needed: BTreeSet<MemberId>,
    /// The entries that a guest was told are hidden, and those of them that are shown since.
    hidden: BTreeSet<(List, u64)>,
    shown: BTreeSet<(List, u64)>,
    /// Drawn when the first guest asks, and again when the lists have another history.
    edition: Option<u64>,
    settled: Option<Settled>,
}

impl GuestLists {
    /// Whether no guest has asked yet.
    pub(crate) fn is_new(&self) -> bool {
        self.settled.is_none()
    }

    /// The guests need the entries about this member from now on.
    pub(crate) fn need(&mut self, member: MemberId) {
        self.needed.insert(member);
    }

    /// Works out who is needed besides: whoever signed an entry that is shown.
    pub(crate) fn settle(&mut self, served: Served<'_>) -> Result<()> {
        let now = |needed: usize| Settled { people: served.people.next, chain: served.chain.next, histories: served.histories, needed };
        if self.settled == Some(now(self.needed.len())) {
            return Ok(());
        }
        if self.edition.is_none() || self.settled.is_some_and(|before| before.histories != served.histories) {
            self.edition = Some(u64::from_le_bytes(random::<8>()?));
            self.hidden.clear();
            self.shown.clear();
        }
        self.needed.extend(served.managers());
        loop {
            let signed = served.people.abouts.iter().filter(|about| self.shows(served, about)).filter_map(|about| about.by);
            let made = served.chain.done.iter().filter(|done| self.shows_done(served, done)).map(|done| done.by);
            let new: Vec<MemberId> = signed.chain(made).filter(|by| !self.needed.contains(by)).collect();
            if new.is_empty() {
                break;
            }
            self.needed.extend(new);
        }
        let (shown, hidden): (BTreeSet<_>, BTreeSet<_>) =
            std::mem::take(&mut self.hidden).into_iter().partition(|(list, number)| self.is_shown(served, *list, *number));
        self.hidden = hidden;
        self.shown.extend(shown);
        self.settled = Some(now(self.needed.len()));
        Ok(())
    }

    /// Whether the place `number` holds an entry that the guests read.
    pub(crate) fn is_shown(&self, served: Served<'_>, list: List, number: u64) -> bool {
        match list {
            List::People => {
                let abouts = &served.people.abouts;
                let there = abouts.binary_search_by_key(&number, |about| about.seq).ok().and_then(|at| abouts.get(at));
                there.is_some_and(|about| self.shows(served, about))
            }
            List::Chain => {
                let done = &served.chain.done;
                let there = done.binary_search_by_key(&number, |done| done.seq).ok().and_then(|at| done.get(at));
                there.is_some_and(|done| self.shows_done(served, done))
            }
        }
    }

    /// Notes that a guest was told that this entry is hidden.
    pub(crate) fn note_hidden(&mut self, list: List, number: u64) {
        self.hidden.insert((list, number));
    }

    pub(crate) fn since(&self) -> Since {
        Since { edition: self.edition.unwrap_or(0), shown: self.shown.clone() }
    }

    fn shows(&self, served: Served<'_>, about: &About) -> bool {
        match about.whom {
            Whom::Everybody => true,
            Whom::Member(member) => self.needed.contains(&member),
            Whom::Space(space) => space == served.chain.space,
            Whom::Lockdown => served.people.was_locked_down(),
            Whom::Nobody => false,
        }
    }

    fn shows_done(&self, served: Served<'_>, done: &Done) -> bool {
        match &done.what {
            ChainOp::Create { .. } | ChainOp::Rekey { .. } | ChainOp::Never { .. } => true,
            ChainOp::Grant { member, .. } | ChainOp::Revoke { member } => {
                id16("a member", member).is_ok_and(|id| self.needed.contains(&MemberId::from_bytes(id)))
            }
            ChainOp::Logs { folders } => folders.iter().any(|folder| folder == served.folder),
            ChainOp::Link { doc, .. } => doc == served.folder,
            ChainOp::LinkEnd { link, .. } => served.chain.doors.get(link).is_some_and(|door| door.doc == served.folder),
            ChainOp::Sealed { .. }
            | ChainOp::Seen
            | ChainOp::Arrived { .. }
            | ChainOp::Taken { .. }
            | ChainOp::TakenIn { .. }
            | ChainOp::Accept { .. } => false,
        }
    }
}

#[cfg(test)]
#[path = "guest_lists_test.rs"]
mod guest_lists_test;

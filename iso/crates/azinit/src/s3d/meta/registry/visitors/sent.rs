//! What goes out over the links is counted by the leader of the metadata group.
//!
//! ```text
//!  a server sends a piece of a file ──► the leader: which things of the link has this visitor had now?
//!                                          │
//!                                          ├── all of them, and the link opens for a number of downloads:
//!                                          │     an entry of the log at once. The last piece goes out after it
//!                                          │
//!                                          └── any other piece: it waits for the next entry about the links of its account
//! ```
//!
//! An example. A link for one download shows two photos, and Bob and Carl have both opened it. Both get the first photo. Bob is the first who
//! asks for the end of the second one: his download is written down, and he gets it. A moment later Carl asks for it, and hears that the link has
//! no download left.
//!
//! What a visitor has had is remembered for as long as he goes on, by the number of the first credential that he got for the link. With the leader goes
//! this memory. The visitor then gets his file all the same, and the link has one download more than its maker said. What waits for an entry goes
//! too: the bytes of some seconds.

use std::collections::BTreeMap;
use std::mem;

use azlin_links::credential::CREDENTIAL_TTL;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, CredentialNonce, LeaderTime};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::Known;
use azlin_registry::dispatch::links::sent::{shows, Downloads, Piece, Shows, Stands};
use azlin_registry::dispatch::links::shown::link_in;
use azlin_registry::dispatch::links::{Counted, LinksCmd, LinksReply, Went, DOWNLOADS_MOST};
use azlin_registry::dispatch::{Answer, Command};
use azlin_seams::{ByteCount, Span};
use serde::{Deserialize, Serialize};

use super::{Kept, Opens, Visited, Visits};
use crate::s3d::NodeError;

/// The links of an account get at most one entry in this time, however many visitors they have (est.). A download that its link has only a number of
/// does not wait for it.
const TOGETHER: Span = Span::secs(10);
/// So many links of one account wait for the same entry (est.). With one more the entry is written at once.
const LINKS_WAIT: usize = 32;

/// A piece, on its way from the server that sends it to the leader.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Told {
    object: Vec<u8>,
    from: u64,
    to: u64,
    whole: u64,
}

impl Told {
    pub(super) fn of(piece: &Piece) -> Told {
        Told {
            object: to_vec(&piece.object),
            from: piece.from.get(),
            to: piece.to.get(),
            whole: piece.whole.get(),
        }
    }

    fn piece(&self) -> Result<Piece, NodeError> {
        let object = from_slice(&self.object);
        // the server in between has written it, so it is a fault of that server
        let object = object
            .map_err(|_| NodeError::Internal("the name of a piece does not read".to_string()))?;
        Ok(Piece {
            object,
            from: ByteCount::new(self.from),
            to: ByteCount::new(self.to),
            whole: ByteCount::new(self.whole),
        })
    }
}

/// Counts a piece, and says whether it may go out.
pub(super) async fn sent(
    leader: &impl Opens,
    visits: &Visits,
    known: &Known,
    told: &Told,
) -> Result<Visited, NodeError> {
    let now = leader.now()?;
    let piece = told.piece()?;
    let Some(link) = link_in(known) else {
        return Ok(Visited::NotThere);
    };
    let account = known.who.account;
    let bytes = piece.to.saturating_sub(piece.from);
    let found = leader
        .look_with(move |view, checks| shows(view, checks.teams, &account, &link, &piece, now));
    // it has got a new key since, and its counts began again
    let Some(shows) = found.await? else {
        return Ok(Visited::NotThere);
    };
    let step = visits.held().sent.step(known.nonce, &shows, told, now);
    let mut tally = Tally {
        bytes,
        downloads: 0,
    };
    match (step, shows.stands, shows.limits.downloads) {
        (Step::Again, _, _) => {}
        (Step::GoesOn | Step::Complete, Stands::Shut, _) => {
            // it was shut in the middle of a file. What went out before counts, and the rest stays here
            return Ok(Visited::NoMore);
        }
        (Step::Complete, Stands::Open, Downloads::Numbered) => {
            let before = visits.held().sent.take(&account, &link, now);
            tally.add(before);
            // no server sends more bytes than the maker of the link has allowed, also not for the last download
            if shows.limits.bytes.is_some_and(|left| tally.bytes > left) {
                write(leader, account, vec![tally.of(link)]).await?;
                return Ok(Visited::NoMore);
            }
            let said = write(leader, account, vec![tally.of(link)]).await?;
            return Ok(match said.as_slice() {
                [Counted::Yes] => {
                    visits.held().sent.had_all(known.nonce, &shows, told, now);
                    Visited::GoesOn
                }
                // somebody else had the last one, or the link was ended in this moment
                [_] => Visited::NoMore,
                _ => Visited::NotNow,
            });
        }
        (Step::Complete, Stands::Open, Downloads::AsManyAsCome) => {
            visits.held().sent.had_all(known.nonce, &shows, told, now);
            tally.downloads = 1;
        }
        (Step::GoesOn, Stands::Open, _) => {}
    }
    let (left, due) = {
        let mut visits = visits.held();
        visits
            .sent
            .waits(account, link, tally, shows.limits.bytes, now)
    };
    let said = match due {
        Due::Now(went) => {
            write(leader, account, went).await?;
            Visited::GoesOn
        }
        Due::In(seconds) => Visited::Later { seconds },
        Due::WithAnother => Visited::GoesOn,
    };
    Ok(match left {
        Left::Some => said,
        Left::TooLittle => Visited::NoMore,
    })
}

/// Writes what waits for the links of this account. A server asks for it when the leader has said [`Visited::Later`].
pub(super) async fn write_what_waits(
    leader: &impl Opens,
    visits: &Visits,
    known: &Known,
) -> Result<Visited, NodeError> {
    let now = leader.now()?;
    let account = known.who.account;
    let went = visits.held().sent.all_that_waits(&account, now);
    if !went.is_empty() {
        write(leader, account, went).await?;
    }
    Ok(Visited::GoesOn)
}

/// The entry of the log. It is not written again when its answer is lost: then it would count twice.
async fn write(
    leader: &impl Opens,
    account: AccountId,
    went: Vec<Went>,
) -> Result<Vec<Counted>, NodeError> {
    let order = Command::Links(LinksCmd::Count { account, went });
    match leader.log(&order).await? {
        Answer::Links(LinksReply::Counted(said)) => Ok(said),
        other => {
            log::warn!(target: "azlin::registry", "what went out over links was not counted: {other:?}");
            Ok(Vec::new())
        }
    }
}

// ---- the memory ----

/// What went out over one link and stands in no entry yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    bytes: ByteCount,
    downloads: u32,
}

impl Tally {
    fn add(&mut self, more: Tally) {
        self.bytes = self.bytes.saturating_add(more.bytes);
        self.downloads = self.downloads.saturating_add(more.downloads);
    }

    fn of(self, link: PublicLinkId) -> Went {
        Went {
            link,
            downloads: self.downloads,
            bytes: self.bytes,
        }
    }
}

/// Whether the limit of a link has room for a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Some,
    TooLittle,
}

/// When what was told now gets its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Due {
    Now(Vec<Went>),
    /// Whoever told it comes back after so many seconds.
    In(u64),
    /// Another server comes back for it.
    WithAnother,
}

/// What a piece is for the visitor who gets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    GoesOn,
    /// With it he has had all that the link shows.
    Complete,
    /// He asks once more for the piece with which his download was complete, because it did not reach him. It is still the same download.
    Again,
}

/// What a visitor has had of a link.
#[derive(Clone)]
struct Had {
    /// The number of the last change of the link. After another one it can show other things, and he begins again.
    changed: u64,
    things: Things,
    /// The piece with which his last download was complete.
    last: Option<Told>,
}

/// Some of the things that a link shows, by their place in its list. A link shows 16,384 at the most, so they fit into 2 KiB.
#[derive(Clone, Default)]
struct Things {
    bits: Vec<u64>,
    count: usize,
}

impl Things {
    fn add(&mut self, n: usize) {
        let (word, bit) = (n / 64, 1_u64 << (n % 64));
        if self.bits.len() <= word {
            self.bits.resize(word + 1, 0);
        }
        if let Some(bits) = self.bits.get_mut(word) {
            if *bits & bit == 0 {
                *bits |= bit;
                self.count += 1;
            }
        }
    }
}

/// The links of an account that wait for their entry.
#[derive(Default)]
struct Waiting {
    /// When their last entry was written.
    last: Option<LeaderTime>,
    links: BTreeMap<PublicLinkId, Tally>,
}

impl Waiting {
    fn all(&mut self, now: LeaderTime) -> Vec<Went> {
        self.last = Some(now);
        let links = mem::take(&mut self.links).into_iter();
        links.map(|(link, tally)| tally.of(link)).collect()
    }
}

/// See the top of this file.
pub(super) struct Sent {
    /// The first credential of a visitor who has a newer one now.
    first: Kept<CredentialNonce, CredentialNonce>,
    /// What visitors have had of links for a number of downloads. The visitors of all other links have a table of their own: however many come to
    /// a public picture, they push nobody out of this one.
    numbered: Kept<CredentialNonce, Had>,
    others: Kept<CredentialNonce, Had>,
    waiting: Kept<AccountId, Waiting>,
}

impl Sent {
    pub(super) fn new() -> Sent {
        Sent {
            first: Kept::new(CREDENTIAL_TTL),
            numbered: Kept::new(CREDENTIAL_TTL),
            others: Kept::new(CREDENTIAL_TTL),
            waiting: Kept::new(CREDENTIAL_TTL),
        }
    }

    /// A visitor goes on with a new credential for the same link.
    pub(super) fn goes_on(&mut self, old: &CredentialNonce, new: CredentialNonce, now: LeaderTime) {
        let first = self.first_of(old, now);
        for table in [&mut self.numbered, &mut self.others] {
            // so it lasts as long as the new one
            if let Some(had) = table.take(&first, now) {
                table.put(first, had, now);
            }
        }
        self.first.put(new, first, now);
    }

    fn first_of(&mut self, nonce: &CredentialNonce, now: LeaderTime) -> CredentialNonce {
        self.first.get(nonce, now).copied().unwrap_or(*nonce)
    }

    fn table(&mut self, downloads: Downloads) -> &mut Kept<CredentialNonce, Had> {
        match downloads {
            Downloads::Numbered => &mut self.numbered,
            Downloads::AsManyAsCome => &mut self.others,
        }
    }

    fn step(
        &mut self,
        nonce: CredentialNonce,
        shows: &Shows,
        told: &Told,
        now: LeaderTime,
    ) -> Step {
        let first = self.first_of(&nonce, now);
        let table = self.table(shows.limits.downloads);
        let had = table.take(&first, now);
        let had = had.filter(|had| had.changed == shows.changed);
        let mut had = had.unwrap_or_else(|| Had {
            changed: shows.changed,
            things: Things::default(),
            last: None,
        });
        let step = if had.last.as_ref() == Some(told) {
            Step::Again
        } else {
            for &n in &shows.ends {
                had.things.add(n);
            }
            if had.things.count >= shows.things {
                Step::Complete
            } else {
                Step::GoesOn
            }
        };
        table.put(first, had, now);
        step
    }

    /// His download is written down, and what he asks for from now on belongs to another one.
    fn had_all(&mut self, nonce: CredentialNonce, shows: &Shows, told: &Told, now: LeaderTime) {
        let first = self.first_of(&nonce, now);
        let had = Had {
            changed: shows.changed,
            things: Things::default(),
            last: Some(told.clone()),
        };
        self.table(shows.limits.downloads).put(first, had, now);
    }

    /// Takes out what waits for one link.
    fn take(&mut self, account: &AccountId, link: &PublicLinkId, now: LeaderTime) -> Tally {
        let waiting = self.waiting.get(account, now);
        let tally = waiting.and_then(|waiting| waiting.links.remove(link));
        tally.unwrap_or_default()
    }

    /// Adds a piece to what waits. `left` is what the limit of the link has left by its row, where it has one.
    fn waits(
        &mut self,
        account: AccountId,
        link: PublicLinkId,
        tally: Tally,
        left: Option<ByteCount>,
        now: LeaderTime,
    ) -> (Left, Due) {
        let mut waiting = self.waiting.take(&account, now).unwrap_or_default();
        let is_first = waiting.links.is_empty();
        let sum = waiting.links.entry(link).or_default();
        sum.add(tally);
        let sum = *sum;
        let room = match left {
            Some(left) if sum.bytes > left => Left::TooLittle,
            Some(_) | None => Left::Some,
        };
        // from then on every server asks the row, and the row says no
        let is_used_up = left.is_some_and(|left| sum.bytes >= left);
        let is_full = waiting.links.len() > LINKS_WAIT || sum.downloads >= DOWNLOADS_MOST;
        let next = waiting.last.and_then(|last| last.checked_add(TOGETHER));
        let due = match next {
            Some(next) if now < next && !is_used_up && !is_full => {
                if is_first {
                    Due::In(next.as_secs().saturating_sub(now.as_secs()))
                } else {
                    Due::WithAnother
                }
            }
            Some(_) | None => Due::Now(waiting.all(now)),
        };
        self.waiting.put(account, waiting, now);
        (room, due)
    }

    fn all_that_waits(&mut self, account: &AccountId, now: LeaderTime) -> Vec<Went> {
        let waiting = self.waiting.get(account, now);
        waiting.map_or_else(Vec::new, |waiting| {
            if waiting.links.is_empty() {
                Vec::new()
            } else {
                waiting.all(now)
            }
        })
    }
}

#[cfg(test)]
#[path = "sent_test.rs"]
mod tests;

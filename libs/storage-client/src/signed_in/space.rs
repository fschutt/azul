//! The member list of a space, as this device has read and checked it.

use std::sync::Arc;

use azlin_chain::{ChainRefusal, Restores};
use azlin_known::{Read, Why};
use azlin_regbase::{
    document_verifier, CosignedBy, EntryRead, Kept, PasskeyProof, Place, ReadList,
};
use azlin_seams::{signing_input, ChainSeq, RestoreEpoch, SpaceId, Stamp};
use azlin_space_log::{Author, KeyChange, Members, Position, Writer};
use azlin_spaces::{
    admit, apply, settle, verify_entry, AccountView, Cosig, SpaceEntry, SpaceProposal,
    SpaceRefusal, SpaceState, Writers, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::TeamState;
use azlin_wire::verbs::{SpaceEntry as SentEntry, SpaceRow};

use super::{
    bad::{BadList, WhyNot},
    team::{check_end, TeamLog, Walk},
    view::View,
};

/// The member list of one space from its first entry on.
#[derive(Clone, Debug)]
pub struct MemberList {
    state: SpaceState,
    /// The time of the newest signed head with which it was read.
    signed: Option<Stamp>,
}

impl MemberList {
    /// Nothing is read yet. The space belongs to the account whose team log is used to read the list.
    #[must_use]
    pub fn new(space: SpaceId, team: &TeamLog) -> MemberList {
        MemberList {
            state: SpaceState::new(space, team.account()),
            signed: None,
        }
    }

    #[must_use]
    pub fn space(&self) -> SpaceId {
        self.state.id()
    }

    /// Who may do what, and which keys count.
    #[must_use]
    pub const fn state(&self) -> &SpaceState {
        &self.state
    }

    /// The last entry that was read. `None`: nothing was.
    #[must_use]
    pub fn place(&self) -> Option<Place> {
        let head = self.state.chain_head()?;
        Some(Place {
            seq: head.seq,
            hash: head.hash,
            restores: self.state.chain().epoch(),
        })
    }

    /// When the servers signed the newest head with which this list was read. See [`TeamLog::signed`].
    #[must_use]
    pub const fn signed(&self) -> Option<Stamp> {
        self.signed
    }

    /// The number of the entry that comes next. `None`: every number is used.
    #[must_use]
    pub fn next(&self) -> Option<ChainSeq> {
        self.state.chain().tip().next_seq()
    }

    /// Checks the entries that a server has sent, and adds them. They follow the last one that was read. Each is judged
    /// by the team as it was when the servers took the entry. `head` is the time of the signed head that came with them.
    ///
    /// # Errors
    ///
    /// One of them does not count, or it names an entry of the team log that `team` does not have yet. Then none of
    /// them is added.
    pub fn take(&mut self, rows: &[SpaceRow], team: &TeamLog, head: Stamp) -> Result<(), BadList> {
        if rows.is_empty() {
            self.signed = self.signed.max(Some(head));
            return Ok(());
        }
        let mut state = self.state.clone();
        let mut past = team.walk();
        for row in rows {
            if row.time > head {
                return Err(BadList::Entry {
                    at: row.seq,
                    why: WhyNot::AfterHead {
                        stamp: row.time,
                        head,
                    },
                });
            }
            add(&mut state, row, team, &mut past)?;
        }
        self.state = state;
        // A server that is a second behind may have signed this head a second before the last one.
        self.signed = self.signed.max(Some(head));
        Ok(())
    }

    /// The list as it is at `now`. An order can wait: a program makes Mallory a manager without a passkey, and that
    /// counts a day later, if nobody has stopped it and if whoever signed it is still in the team then.
    ///
    /// # Errors
    ///
    /// [`BadList::NotReadSoFar`]: a wait is over, and `team` does not say what became of it.
    fn at(&self, team: &TeamLog, team_now: &TeamState, now: Stamp) -> Result<MemberList, BadList> {
        let not_read = |at: Option<Place>| BadList::NotReadSoFar {
            at: at.map_or(ChainSeq::MIN, |at| at.seq),
        };
        let mut state = self.state.clone();
        let view = View::of_nobody(team, team_now, now).ok_or(not_read(self.place()))?;
        settle(&mut state, &view, now).map_err(|_why| {
            let first = self
                .state
                .waiting()
                .min_by_key(|waiting| waiting.counts_from);
            not_read(first.map(|waiting| waiting.place))
        })?;
        Ok(MemberList {
            state,
            signed: self.signed,
        })
    }

    /// The team and this list as they were at `now`, and that time. When one of the two is known only up to an earlier time, it is that one: no wait
    /// ends in the meantime, because somebody may have stopped it. Example: see [`TeamLog::at`].
    ///
    /// # Errors
    ///
    /// See [`Who::new`].
    pub(crate) fn both_at(
        &self,
        team: &TeamLog,
        now: Stamp,
    ) -> Result<(TeamState, MemberList, Stamp), BadList> {
        let now = team.known_until(self.signed.map_or(now, |signed| signed.min(now)));
        let team_now = team.at(now);
        let list = self.at(team, &team_now, now)?;
        Ok((team_now, list, now))
    }

    /// Whether the list goes as far as it has to. See [`TeamLog::check_end`].
    ///
    /// # Errors
    ///
    /// See [`BadList`].
    pub fn check_end(&self, head: &Place, known: Option<&Place>) -> Result<(), BadList> {
        check_end(self, self.place(), head, known)
    }
}

impl ReadList for MemberList {
    fn restores(&self) -> RestoreEpoch {
        self.state.chain().epoch()
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        match self.state.chain().get(seq) {
            Some(entry) => EntryRead::Hash(entry.hash()),
            None => EntryRead::NotReadYet,
        }
    }

    /// Only the signed notices of the restores say it, and they are not read here yet.
    fn kept_since(&self, _restores: RestoreEpoch) -> Kept {
        Kept::NotKnown
    }
}

/// Checks one entry as the servers did when it came, and applies it.
fn add(
    state: &mut SpaceState,
    row: &SpaceRow,
    team: &TeamLog,
    past: &mut Walk<'_>,
) -> Result<(), BadList> {
    let at = row.seq;
    let bad = |why: WhyNot| BadList::Entry { at, why };
    let entry = read(&row.entry).filter(|entry| entry.text.seq == at);
    let entry = entry.ok_or(bad(WhyNot::NoEntry))?;
    let signer = entry.text.signer;
    let then = past.go_to(row.time, entry.text.team.seq)?;
    let view = View::new(team, then, &signer, row.time).ok_or(BadList::NotReadSoFar { at })?;
    let judged = || -> Result<_, SpaceRefusal> {
        let proposal: SpaceProposal = verify_entry(&entry, &view, &document_verifier(), row.time)?;
        let who = view
            .signer_facts(signer)
            .ok_or(SpaceRefusal::SignerUnknown)?;
        admit(state, &proposal, &who, &view, row.time)
    };
    let admitted = judged().map_err(|why| refused(at, why))?;
    if apply(state, admitted).applied {
        Ok(())
    } else {
        // The rules took it, and the list does not: its number does not follow.
        Err(bad(SpaceRefusal::Chain(ChainRefusal::Corrupt).into()))
    }
}

/// Not every refusal says that the entry is bad. Some say that this device has not read enough.
fn refused(at: ChainSeq, why: SpaceRefusal) -> BadList {
    match why {
        SpaceRefusal::TeamLogNotRead { .. }
        | SpaceRefusal::TeamLogUnreadable
        | SpaceRefusal::GuestLogNotRead { .. }
        | SpaceRefusal::PasskeysNotKnown
        | SpaceRefusal::KeyUnavailable => BadList::NotReadSoFar { at },
        why => BadList::Entry {
            at,
            why: why.into(),
        },
    }
}

/// The entry of a message. Its signatures are not checked yet. `None`: the bytes are no entry.
fn read(sent: &SentEntry) -> Option<SpaceEntry> {
    let domain = signing_input(&SPACE_CHAIN_DOMAIN, &[]);
    let text = sent.entry.as_bytes().strip_prefix(domain.as_slice())?;
    let cosigners = sent.cosigners.as_slice().iter().map(|cosigner| {
        match cosigner.by {
            CosignedBy::Device { device } => Some(Cosig {
                device,
                sig: cosigner.signatures.as_bytes().to_vec(),
            }),
            // A way back signs for a person who lost her devices. No entry of a space needs that.
            CosignedBy::Recovery { .. } => None,
        }
    });
    let passkeys: Vec<PasskeyProof> = sent.passkeys.as_slice().to_vec();
    let signatures = sent.signatures.as_bytes().to_vec();
    SpaceEntry::read(
        text,
        signatures,
        cosigners.collect::<Option<_>>()?,
        passkeys,
    )
    .ok()
}

/// Who may write in one space, for the check of its files ([`Members`]). It holds both lists as they were when this
/// device has read them, so an entry that names a later place is "not known", and whoever asks reads the lists again.
#[derive(Clone, Debug)]
pub struct Who {
    team: TeamState,
    list: MemberList,
    restores: Arc<Restores>,
    now: Stamp,
}

impl Who {
    /// `restores` are the announced restores that this device has read. When an entry was made after one that is missing
    /// here, nobody can say which places of the lists it means, and its writer is not known.
    ///
    /// When one of the lists is known only up to an earlier time than `now`, the answers are those of that time. No wait
    /// ends in the meantime, neither that of an order nor that of a new device: somebody may have stopped it. Example: see
    /// [`TeamLog::at`].
    ///
    /// # Errors
    ///
    /// [`BadList::NotReadSoFar`]: the time of an order has come that waited, and the team log does not say whether it
    /// counts.
    pub fn new(
        team: &TeamLog,
        list: &MemberList,
        restores: Arc<Restores>,
        now: Stamp,
    ) -> Result<Who, BadList> {
        let (team, list, now) = list.both_at(team, now)?;
        Ok(Who {
            list,
            team,
            restores,
            now,
        })
    }

    /// The list at that time, with the orders that waited and count by now.
    #[must_use]
    pub const fn list(&self) -> &MemberList {
        &self.list
    }

    #[must_use]
    pub const fn team(&self) -> &TeamState {
        &self.team
    }

    /// The time with which the holds of new devices are compared: that of the question, or of the older one of the lists.
    #[must_use]
    pub const fn now(&self) -> Stamp {
        self.now
    }

    /// Asks both lists about one thing.
    pub fn ask<T>(&self, question: impl FnOnce(&Writers<'_>) -> T) -> T {
        let teams = [&self.team];
        question(&Writers::new(
            &self.list.state,
            &teams,
            &self.restores,
            self.now,
        ))
    }
}

impl Members for Who {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        self.ask(|lists| lists.writer(author, at))
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        if self.list.state.is_created() {
            Read::Known(self.list.state.key_changes())
        } else {
            Read::NotKnown(Why::NoAnswer)
        }
    }
}

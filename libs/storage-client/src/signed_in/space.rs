//! The member list of a space, as this device has read and checked it.

use std::{collections::BTreeMap, sync::Arc};

use azlin_chain::{ChainId, ChainRefusal, Restores, SeenHead};
use azlin_guest_proof::KeyNow;
use azlin_known::{Read, Why};
use azlin_regbase::{
    document_verifier, CosignedBy, EndOfList, EntryRead, Fits, Kept, PasskeyProof, Place, ReadList,
};
use azlin_seams::{
    signing_input, AccountId, ChainSeq, Hash48, MemberId, RestoreEpoch, SpaceId, Stamp,
};
use azlin_space_log::{Author, KeyChange, Members, Position, ReadSoFar, WhichList, Writer};
use azlin_spaces::{
    admit, apply, fits_the_heads, guest_let_in, settle, settle_by_proofs, signed_by_a_guest,
    take_by_proofs, verify_entry, AccountView, ByProofs, Cosig, HeadsOf, NotTaken, SignerFacts,
    SpaceEntry, SpaceProposal, SpaceRefusal, SpaceState, ToAsk, Writers, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{Heads, TeamState};
use azlin_wire::verbs::{SpaceEntry as SentEntry, SpaceRow};

use super::{
    after_restore::History,
    bad::{BadList, WhyNot},
    others::Others,
    team::{check_end, check_times, LogRead, TeamLog, Walk},
    view::View,
};

/// The member list of one space from its first entry on.
///
/// The space belongs to the own account, or this person is a guest in it. In the first case each entry is judged by the log
/// of the team. In the second it is judged by proofs about the people who signed it, because a guest may not read that log.
/// The account of the space tells the two apart, so every function here takes the log of the *own* team.
#[derive(Clone, Debug)]
pub struct MemberList {
    state: SpaceState,
    /// For each entry the times of all entries up to it, as a signed head names them (`azlin_chain::list_times`).
    times: Vec<(ChainSeq, Hash48)>,
    /// The time of the newest signed head with which it was read.
    signed: Option<Stamp>,
    /// The newest signed head that this device knows, also from before it was started.
    seen: Option<SeenHead>,
    /// What this device was shown of the accounts of the guests, and for a guest also of the one of the space.
    others: Others,
    /// Where the restores of the storage have cut it.
    history: History,
}

impl MemberList {
    /// Nothing is read yet. The space belongs to the account whose team log is used to read the list.
    #[must_use]
    pub fn new(space: SpaceId, team: &TeamLog) -> MemberList {
        MemberList {
            state: SpaceState::new(space, team.account()),
            times: Vec::new(),
            signed: None,
            seen: None,
            others: Others::default(),
            history: History::new(ChainId::space(space)),
        }
    }

    /// The same for a space of the account `host`, in which the person of this device is a guest. `first_entry` is the hash
    /// of the first entry of the team log of `host`.
    ///
    /// Both come from the invitation. Whoever takes them from a server believes in every company that the server makes up.
    #[must_use]
    pub fn of_another(space: SpaceId, host: AccountId, first_entry: Hash48) -> MemberList {
        let mut others = Others::default();
        others.begin(host, first_entry);
        MemberList {
            state: SpaceState::new(space, host),
            times: Vec::new(),
            signed: None,
            seen: None,
            others,
            history: History::new(ChainId::space(space)),
        }
    }

    /// The same list from its beginning, by the signed records of the restores that this device has read now. `own` is the
    /// account of this device. See [`TeamLog::by`].
    ///
    /// # Errors
    ///
    /// The number of a restore whose record is missing.
    pub(super) fn by(
        &self,
        restores: Arc<Restores>,
        own: AccountId,
    ) -> Result<MemberList, RestoreEpoch> {
        let space = self.space();
        let history = History::by(ChainId::space(space), restores)?;
        Ok(MemberList {
            state: SpaceState::new(space, self.account()),
            times: Vec::new(),
            signed: None,
            seen: self.seen,
            others: self.others.by(history.newest(), own),
            history,
        })
    }

    /// See [`TeamLog::restores`]. These have the rows of the space with them, and for a member of its account also the row of
    /// the team log.
    #[must_use]
    pub const fn restores(&self) -> &Arc<Restores> {
        self.history.restores()
    }

    /// See [`History::knows_restore_of`].
    pub(super) fn knows_restore_of(&self, head: &Place) -> Result<(), BadList> {
        self.history.knows_restore_of(head)
    }

    #[must_use]
    pub fn space(&self) -> SpaceId {
        self.state.id()
    }

    /// The account to which the space belongs.
    #[must_use]
    pub fn account(&self) -> AccountId {
        self.state.account()
    }

    /// Whether the space belongs to the account of this log. If not, the people of that account are guests in it.
    fn is_of(&self, team: &TeamLog) -> bool {
        self.account() == team.account()
    }

    /// The list, and what is known of the other accounts, for whoever asks the servers about these.
    pub(super) fn with_others(&mut self) -> (&SpaceState, &mut Others) {
        (&self.state, &mut self.others)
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
            restores: self.history.newest(),
        })
    }

    /// The end of the list by the newest signed head with which it was read.
    fn end(&self) -> Option<EndOfList> {
        Some(EndOfList {
            last: self.place()?,
            signed_at: self.signed?,
        })
    }

    /// When the servers signed the newest head with which this list was read. See [`TeamLog::signed`].
    #[must_use]
    pub const fn signed(&self) -> Option<Stamp> {
        self.signed
    }

    /// See [`TeamLog::seen`].
    pub(super) const fn seen(&self) -> Option<SeenHead> {
        self.seen
    }

    /// See [`TeamLog::sees`].
    pub(super) fn sees(&mut self, head: SeenHead) {
        self.seen = Some(SeenHead::newer(self.seen, head));
    }

    /// The number of the entry that comes next. `None`: every number is used.
    #[must_use]
    pub fn next(&self) -> Option<ChainSeq> {
        self.state.chain().tip().next_seq()
    }

    /// The earliest time that the servers can give to the next entry, as far as this device knows: `now`, or that of the
    /// newest entry or of the newest signed head when one of these is later.
    ///
    /// Example: the head of the team log is from 12:00, and that of this list from 12:05. An own entry that is tried with
    /// 12:00 would seem to be one that somebody has dated back.
    pub(crate) fn time_of_the_next(&self, now: Stamp) -> Stamp {
        let head = self.seen.map(|head| head.signed);
        let known = [self.state.chain().tip().last_at(), head, self.signed];
        known.into_iter().flatten().fold(now, Stamp::max)
    }

    /// Checks the entries that a server has sent, and adds them. They follow the last one that was read. Each is judged
    /// by the team as it was when the servers took the entry. `head` is the time of the signed head that came with them: an
    /// entry that is said to be later is an alarm. So is one that is said to be older than a head without it that this
    /// device has seen. `team` is the log of the own team, also for a guest.
    ///
    /// # Errors
    ///
    /// One of them does not count, or it names an entry of the team log that `team` does not have yet. Then none of
    /// them is added. After [`BadList::AskFirst`] those before the one that it names are in the list.
    pub fn take(&mut self, rows: &[SpaceRow], team: &TeamLog, head: Stamp) -> Result<(), BadList> {
        if !rows.is_empty() {
            self.add_all(rows, team, head)?;
        }
        // A server that is a second behind may have signed this head a second before the last one.
        self.signed = self.signed.max(Some(head));
        Ok(())
    }

    fn add_all(&mut self, rows: &[SpaceRow], team: &TeamLog, head: Stamp) -> Result<(), BadList> {
        let mut next = self.clone();
        let mut by = if self.is_of(team) {
            JudgedBy::TheLog(Box::new(team.walk()))
        } else {
            JudgedBy::Proofs(Box::new(team.at(head)))
        };
        for row in rows {
            match next.add(row, team, &mut by, head) {
                Ok(()) => {}
                Err(why @ BadList::AskFirst { .. }) => {
                    // The entries before this one are right, whatever the servers answer now.
                    *self = next;
                    return Err(why);
                }
                Err(why) => return Err(why),
            }
        }
        *self = next;
        Ok(())
    }

    /// Checks one entry as the servers did when it came, and applies it.
    fn add(
        &mut self,
        row: &SpaceRow,
        team: &TeamLog,
        by: &mut JudgedBy<'_>,
        head: Stamp,
    ) -> Result<(), BadList> {
        let at = row.seq;
        let entry = read(&row.entry).filter(|entry| entry.text.seq == at);
        let entry = entry.ok_or(BadList::Entry {
            at,
            why: WhyNot::NoEntry,
        })?;
        let heads = Heads {
            seen: self.seen,
            now: head,
        };
        fits_the_heads(&entry.text, row.time, heads).map_err(|why| refused(at, why))?;
        // Who names a restore that never was would lift the list above every honest entry. One that names none is from the
        // time before a restore, which has taken it away.
        let (got, floor) = (entry.text.epoch, self.history.number_at(at));
        if got != floor {
            let other = ChainRefusal::BelowRestoreEpoch { got, floor };
            return Err(refused(at, SpaceRefusal::Chain(other)));
        }
        match by {
            JudgedBy::TheLog(past) => {
                let then = past.go_to(row.time, entry.text.team.seq)?;
                self.add_by_the_log(&entry, row.time, team, then)?;
            }
            JudgedBy::Proofs(own) => self.add_by_proofs(&entry, row.time, team, own, head)?,
        }
        let times = self.state.chain().tip().times();
        self.times.extend(times.map(|times| (at, times)));
        // The log of the own team is here, so nobody has to show anything of it.
        let guest = guest_let_in(&entry.text.op).filter(|of| of.who.account != team.account());
        if let Some(guest) = guest {
            self.others.has_come(&guest);
        }
        match self.state.chain_head() {
            Some(end) => self.history.is_cut_at(&end),
            None => Ok(()),
        }
    }

    /// `then` is the team as it was at `time`, when the servers took the entry.
    fn add_by_the_log(
        &mut self,
        entry: &SpaceEntry,
        time: Stamp,
        team: &TeamLog,
        then: &TeamState,
    ) -> Result<(), BadList> {
        let (at, signer) = (entry.text.seq, entry.text.signer);
        let short = BadList::NotReadSoFar { at };
        let view = View::new(team, then, &signer, time).ok_or(short.clone())?;
        let view = view.judging(&entry.text.op);
        let admitted = match verify_entry(entry, &view, &document_verifier(), time) {
            Ok(proposal) => {
                let who = view.signer_facts(signer);
                let who = who.ok_or(refused(at, SpaceRefusal::SignerUnknown))?;
                admit(&self.state, &proposal, &who, &view, time)
            }
            Err(why) => {
                let (who, proposal) = self.by_a_guest(entry, time, then, why)?;
                // He is in no group of this company, so only the rules for everybody hold for him.
                let view = View::of_nobody(team, then, time).ok_or(short)?;
                admit(
                    &self.state,
                    &proposal,
                    &who,
                    &view.judging(&entry.text.op),
                    time,
                )
            }
        };
        let admitted = admitted.map_err(|why| refused(at, why))?;
        if apply(&mut self.state, admitted).applied {
            Ok(())
        } else {
            // The rules took it, and the list does not: its number does not follow.
            Err(refused(at, SpaceRefusal::Chain(ChainRefusal::Corrupt)))
        }
    }

    /// Which guest signed the entry, when no device of the team did. `why` says why none of these fits, and it stays the
    /// answer when no guest fits either.
    ///
    /// Example: Carol leaves the folder. Her phone signs that, and it stands in no entry of this team.
    fn by_a_guest(
        &self,
        entry: &SpaceEntry,
        time: Stamp,
        then: &TeamState,
        why: SpaceRefusal,
    ) -> Result<(SignerFacts, SpaceProposal), BadList> {
        let at = entry.text.seq;
        let others = self.others.all();
        if others.is_empty() {
            return Err(refused(at, why));
        }
        let known = ByProofs {
            logs: &[then],
            others: &others,
            restores: &self.others.restores(),
            now: time,
        };
        let otherwise = || match then.device(&entry.text.signer) {
            // The team has a device with this number, and it did not sign this, or it had no right to.
            Some(_) => refused(at, why.clone()),
            None => BadList::NotReadSoFar { at },
        };
        let signed = signed_by_a_guest(&self.state, entry, time, &known, &document_verifier());
        signed.map_err(|not_taken| match not_taken {
            NotTaken::Refused(_) => refused(at, why.clone()),
            NotTaken::Ask(who) => BadList::AskFirst {
                at,
                who,
                otherwise: Box::new(otherwise()),
            },
            NotTaken::NotShown => otherwise(),
        })
    }

    /// The same for a guest. `own` is his own team: a colleague of his can be a guest here too.
    fn add_by_proofs(
        &mut self,
        entry: &SpaceEntry,
        time: Stamp,
        team: &TeamLog,
        own: &TeamState,
        head: Stamp,
    ) -> Result<(), BadList> {
        let at = entry.text.seq;
        if team.signed().is_none_or(|signed| signed < time) {
            // The colleague may have got a new phone a minute ago, and signs with it. The own log has to say so first.
            return Err(BadList::NotReadSoFar { at });
        }
        let known = ByProofs {
            logs: &[own],
            others: &self.others.all(),
            restores: &self.others.restores(),
            now: head,
        };
        let taken = take_by_proofs(&mut self.state, entry, time, &known, &document_verifier());
        taken.map_err(|why| not_taken(at, why))
    }

    /// The list as it is at `now`. An order can wait: a program makes Mallory a manager without a passkey, and that
    /// counts a day later, if nobody has stopped it and if whoever signed it is still in the team then.
    ///
    /// For a guest no wait ends after the newest proof about the company of the space. See [`MemberList::check_waits`].
    ///
    /// # Errors
    ///
    /// [`BadList::NotReadSoFar`] or [`BadList::AskFirst`]: a wait is over, and nobody here can say what became of it.
    fn at(&self, team: &TeamLog, team_now: &TeamState, now: Stamp) -> Result<MemberList, BadList> {
        let mut next = self.clone();
        let first = self.state.waiting().min_by_key(|order| order.counts_from);
        let first = first.map(|order| order.place).or(self.place());
        let at = first.map_or(ChainSeq::MIN, |place| place.seq);
        let short = BadList::NotReadSoFar { at };
        if self.is_of(team) {
            let view = View::of_nobody(team, team_now, now).ok_or(short.clone())?;
            settle(&mut next.state, &view, now).map_err(|_why| short)?;
            return Ok(next);
        }
        let shown = self.others.signed(self.account());
        let (Some(list), Some(shown)) = (self.signed, shown) else {
            return Err(short);
        };
        let heads = HeadsOf {
            list,
            team: shown.min(now),
        };
        let known = ByProofs {
            logs: &[team_now],
            others: &self.others.all(),
            restores: &self.others.restores(),
            now,
        };
        settle_by_proofs(&mut next.state, heads, &known).map_err(|why| not_taken(at, why))?;
        Ok(next)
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

    /// For a guest: what to ask because the wait of an order is over, and the newest proof about the company of the space is
    /// from before its end. `None`: no wait is.
    ///
    /// Example: a program on Anna's laptop makes Mallory a manager on Monday. On Tuesday the list is as it was, and Carol's
    /// phone has asked about Anna's company last on Monday morning. The laptop may have been taken out since.
    pub(super) fn ended_wait(&self, team: &TeamLog) -> Option<ToAsk> {
        if self.is_of(team) {
            return None;
        }
        let account = self.account();
        let shown = self.others.signed(account);
        let is_open = |end: Stamp| Some(end) <= self.signed && shown < Some(end);
        let mut waiting = self.state.waiting();
        let is_open = waiting.any(|order| is_open(order.counts_from));
        is_open.then_some(ToAsk::HowFar { account })
    }

    /// Whether this device can say of each wait that is over by the head of the list what became of it.
    ///
    /// # Errors
    ///
    /// [`BadList::AskFirst`]: a guest has to ask about somebody first.
    pub(super) fn check_waits(&self, team: &TeamLog) -> Result<(), BadList> {
        match self.signed {
            Some(signed) if !self.is_of(team) => self.both_at(team, signed).map(drop),
            Some(_) | None => Ok(()),
        }
    }

    /// Whether the list goes as far as it has to. See [`TeamLog::check_end`].
    ///
    /// # Errors
    ///
    /// See [`BadList`].
    pub fn check_end(&self, head: &Place, known: Option<&Place>) -> Result<(), BadList> {
        check_end(self, (self.place(), &self.history), head, known)
    }

    /// Whether the entries up to the newest one of this head have the times that it names. See [`TeamLog::check_times`].
    /// Ask it for the head that this device has seen last, and for the one that came with the list.
    ///
    /// # Errors
    ///
    /// [`BadList::OtherTimes`], an alarm.
    pub(super) fn check_times(&self, head: &SeenHead) -> Result<(), BadList> {
        let up_to = |at: ChainSeq| {
            let found = self.times.binary_search_by_key(&at, |(seq, _)| *seq).ok()?;
            self.times.get(found).map(|(_, times)| *times)
        };
        check_times(self, up_to, head)
    }
}

impl ReadList for MemberList {
    fn restores(&self) -> RestoreEpoch {
        self.history.newest()
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        match self.state.chain().get(seq) {
            Some(entry) => EntryRead::Hash(entry.hash()),
            None => EntryRead::NotReadYet,
        }
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        self.history.kept_since(restores)
    }
}

/// By what the entries of a list are judged.
enum JudgedBy<'a> {
    /// The team of the space, at one moment after the other.
    TheLog(Box<Walk<'a>>),
    /// What the servers have shown of the people who signed. Here is the own team of the guest.
    Proofs(Box<TeamState>),
}

fn not_taken(at: ChainSeq, why: NotTaken) -> BadList {
    match why {
        NotTaken::Refused(why) => refused(at, why),
        NotTaken::Ask(who) => BadList::AskFirst {
            at,
            who,
            otherwise: Box::new(BadList::NotReadSoFar { at }),
        },
        // Everything was asked, and no answer says it. A server can leave something out by a fault.
        NotTaken::NotShown => BadList::NotReadSoFar { at },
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
pub(super) fn read(sent: &SentEntry) -> Option<SpaceEntry> {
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
///
/// Somebody of another account is "not known" until the servers have shown him: see
/// [`read_guests`](super::read_guests).
#[derive(Clone, Debug)]
pub struct Who {
    team: TeamState,
    /// The entries of the log that gives this team.
    log: LogRead,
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
        let log = team.read().clone();
        let (team, list, now) = list.both_at(team, now)?;
        Ok(Who {
            list,
            team,
            log,
            restores,
            now,
        })
    }

    /// The list at that time, with the orders that waited and count by now.
    #[must_use]
    pub const fn list(&self) -> &MemberList {
        &self.list
    }

    /// The team of this device's own account. A guest has no other one.
    #[must_use]
    pub const fn team(&self) -> &TeamState {
        &self.team
    }

    /// Takes what `list` was shown of the other accounts since.
    pub(super) fn has_heard(&mut self, list: &MemberList) {
        self.list.others = list.others.clone();
    }

    /// The time with which the holds of new devices are compared: that of the question, or of the older one of the lists.
    #[must_use]
    pub const fn now(&self) -> Stamp {
        self.now
    }

    /// To which key the next key of the space is sealed for this guest. `now` is the time of the servers at this moment, and not
    /// the one of the lists.
    ///
    /// [`Read::NotKnown`]: nobody has shown it just now ([`read_guest_keys`](super::read_guest_keys)). [`Read::NotThere`]: his
    /// company has let him go, so nothing is sealed to him. [`KeyNow::Due`]: he gets the key of the space later, when he has a new
    /// key himself.
    pub fn key_of_guest(
        &self,
        account: &AccountId,
        member: &MemberId,
        now: Stamp,
    ) -> Read<KeyNow<'_>> {
        self.list.others.key_now(account, member, now)
    }

    /// For each account with a guest in this space: the highest place of its log that this device knows. The next key of the
    /// space names them, so that no device takes an older answer about those accounts from then on.
    #[must_use]
    pub fn places_of_guests(&self) -> BTreeMap<AccountId, Place> {
        self.list.others.places_of_guests(&self.list.state)
    }

    /// Asks both lists about one thing.
    pub fn ask<T>(&self, question: impl FnOnce(&Writers<'_>) -> T) -> T {
        let teams = [&self.team];
        let others = self.list.others.all();
        let of_others = self.list.others.restores();
        // The records of a space say nothing about the log of a guest.
        let own = if self.is_guest() {
            &*of_others
        } else {
            &*self.restores
        };
        let lists = Writers::new(&self.list.state, &teams, own, self.now);
        let lists = lists.with_others(&others, &of_others);
        question(&lists)
    }

    fn is_guest(&self) -> bool {
        self.list.account() != self.team.account()
    }

    /// The account to whose team log a place in this list belongs. `None`: it is the member list.
    fn whose(&self, list: WhichList) -> Option<AccountId> {
        match list {
            WhichList::Members => None,
            WhichList::Team => Some(self.list.account()),
            WhichList::Guest(account) => Some(account),
        }
    }
}

/// How far this device has read the lists. The own log and the member list say it for each entry. Of the log of another account
/// only the newest head was shown and some entries, so there a place before that head is taken on trust
/// ([`azlin_spaces::OtherTeam::fits`]).
impl ReadSoFar for Who {
    fn fits(&self, list: WhichList, place: &Place) -> Fits {
        match self.whose(list) {
            None => place.fits(&self.list),
            Some(account) if account == self.team.account() => place.fits(&self.log),
            Some(account) => self.list.others.fits(&account, place),
        }
    }

    fn end(&self, list: WhichList) -> Option<EndOfList> {
        match self.whose(list) {
            None => self.list.end(),
            Some(account) if account == self.team.account() => self.log.end(),
            Some(account) => self.list.others.end(&account, self.list.end()),
        }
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

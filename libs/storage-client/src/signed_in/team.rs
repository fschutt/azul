//! The team log, as this device has read and checked it.

use std::{fmt, sync::Arc};

use azlin_chain::{list_times, ChainId, Restores, SeenHead, Signed, TeamHead};
use azlin_guest_proof::{compare, OwnRoot};
use azlin_keys::strong::person::PersonKey;
use azlin_known::{Read, Why};
use azlin_regbase::{
    document_verifier, Beside, EndOfList, EntryRead, Fits, Kept, PasskeyProof, Place, ReadList,
};
use azlin_seams::{AccountId, ChainSeq, DeviceId, Hash48, MemberId, RestoreEpoch, Stamp};
use azlin_spaces::PersonSays;
use azlin_teamlog::{
    apply_stored, read_entry, replay, settle, Effects, EntryCodec, Heads, NotAnEntry, Op,
    OrderInIt, PasskeyParty, RawEntry, RegistryDelta, SentEntry, TeamState, TrustedKeys, WaitEnd,
};
use azlin_wire::{
    values::Setting,
    verbs::{TeamEntry, TeamRow},
};

use super::{
    after_restore::History,
    bad::{BadList, WhyNot},
    keys::strong_of,
};

/// An entry and the time at which the servers took it.
struct Line {
    entry: RawEntry,
    time: Stamp,
    /// The times of all entries up to this one, as a signed head names them ([`list_times`]).
    times: Hash48,
}

/// What has become of a signed order, by the log as this device has read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Became {
    /// It is not in the log.
    NotThere,
    /// It counts, or it has counted. A later order can have changed the same thing since.
    Counts,
    /// It counts from this time on, if nobody stops it before.
    Waits { until: Stamp },
    /// Somebody has stopped it, so it never counts.
    Stopped,
    /// A later order for the same thing took its place while it waited.
    Replaced,
    /// It waited, and at the end the rules did not allow it any more. Example: whoever was to be an admin was out by then.
    NotAllowedAnyMore,
}

impl From<WaitEnd> for Became {
    fn from(how: WaitEnd) -> Became {
        match how {
            WaitEnd::Counts => Became::Counts,
            WaitEnd::Stopped => Became::Stopped,
            WaitEnd::Replaced => Became::Replaced,
            // Whoever began it alone has no say any more, so his order has none either.
            WaitEnd::DeviceOut | WaitEnd::NotAllowedAnyMore => Became::NotAllowedAnyMore,
        }
    }
}

/// The log of one team from its first entry on.
///
/// The number of the account is made of the keys in the first entry, so a server cannot show the log of another account.
#[derive(Clone)]
pub struct TeamLog {
    /// After the last entry, without those orders that wait and count by now.
    state: TeamState,
    /// Shared between the copies: a reader checks a longer copy, and only then takes it.
    lines: Vec<Arc<Line>>,
    /// The time of the newest signed head with which it was read.
    signed: Option<Stamp>,
    /// The newest signed head that this device knows, also from before it was started.
    seen: Option<SeenHead>,
    trusted: TrustedKeys,
    /// Where the restores of the storage have cut it.
    history: History,
}

impl TeamLog {
    /// Nothing is read yet. `trusted` are the keys that stand in no log: those of the payments service, and the name
    /// for which passkeys are made.
    #[must_use]
    pub fn new(account: AccountId, trusted: TrustedKeys) -> TeamLog {
        TeamLog {
            state: TeamState::empty(account),
            lines: Vec::new(),
            signed: None,
            seen: None,
            trusted,
            history: History::new(ChainId::team_log(account)),
        }
    }

    /// The same log from its beginning, by the signed records of the restores that this device has read now. A restore can
    /// have taken away entries that were read before, so everything is read anew.
    ///
    /// # Errors
    ///
    /// The number of a restore whose record is missing.
    pub(super) fn by(&self, restores: Arc<Restores>) -> Result<TeamLog, RestoreEpoch> {
        let account = self.account();
        Ok(TeamLog {
            state: TeamState::empty(account),
            lines: Vec::new(),
            signed: None,
            seen: self.seen,
            trusted: self.trusted.clone(),
            history: History::by(ChainId::team_log(account), restores)?,
        })
    }

    /// The signed records of the restores by which it was read, for whoever judges a space with it.
    #[must_use]
    pub const fn restores(&self) -> &Arc<Restores> {
        self.history.restores()
    }

    /// See [`History::knows_restore_of`].
    pub(super) fn knows_restore_of(&self, head: &Place) -> Result<(), BadList> {
        self.history.knows_restore_of(head)
    }

    /// For a place that a restore took away: the last entry of what its author had read that the log still has.
    pub(super) fn last_common(&self, place: &Place) -> Read<ChainSeq> {
        match self.history.kept_since(place.restores) {
            Kept::UpTo(last) => Read::Known(last.min(place.seq)),
            Kept::Nothing => Read::NotThere,
            Kept::NotKnown => Read::NotKnown(Why::NoAnswer),
        }
    }

    #[must_use]
    pub fn account(&self) -> AccountId {
        self.state.account()
    }

    /// The team as it is at `now`. An order can wait: a second owner is taken out on Friday, and that counts on Sunday.
    /// Nobody writes an entry on Sunday, so whoever asks says what time it is.
    ///
    /// No wait ends after the time of the signed head that came last. Example: an order of Mallory waits until noon.
    /// Anna stops it at 11:59, and this log was read at 11:58. Whoever asks at 12:02 would take the order for one that
    /// counts. It waits until the log is read again.
    #[must_use]
    pub fn at(&self, now: Stamp) -> TeamState {
        let mut state = self.state.clone();
        settle(&mut state, self.known_until(now));
        state
    }

    /// `now`, or the time up to which this log is known when that is earlier.
    pub(super) fn known_until(&self, now: Stamp) -> Stamp {
        self.signed.map_or(now, |signed| signed.min(now))
    }

    /// For which programs our passkeys are made. `None`: this program checks none.
    pub(crate) fn passkeys(&self) -> Option<&PasskeyParty> {
        self.trusted.party()
    }

    /// The last entry that was read. `None`: nothing was.
    #[must_use]
    pub fn place(&self) -> Option<Place> {
        let head = self.state.head()?;
        Some(Place {
            seq: head.seq,
            hash: head.hash,
            restores: self.history.newest(),
        })
    }

    /// When the servers signed the newest head with which this log was read. `None`: nothing was read. A key is sealed only
    /// by a log that was read a moment ago: by an older one it could go to somebody who is out since.
    #[must_use]
    pub const fn signed(&self) -> Option<Stamp> {
        self.signed
    }

    /// The number of the entry that comes next. `None`: every number is used.
    #[must_use]
    pub fn next(&self) -> Option<ChainSeq> {
        self.state.tip().next_seq()
    }

    /// When the servers took this entry.
    #[must_use]
    pub fn time_of(&self, at: ChainSeq) -> Option<Stamp> {
        self.line(at).map(|line| line.time)
    }

    /// The hash of the note that came beside the entry which let this device in. `None`: no such entry was read, or it
    /// names no note.
    #[must_use]
    pub fn note_for(&self, new: &DeviceId) -> Option<Hash48> {
        let let_in = self
            .lines
            .iter()
            .rev()
            .find_map(|line| match line.entry.order_in_it().op {
                Op::DeviceAdd { device, note, .. } if device == new => Some(*note),
                _other_order => None,
            });
        let_in.flatten()
    }

    /// Whether the entry with this hash was read, or an entry that carries the order with this hash. A device asks that about an
    /// entry of its own whose answer got lost, and about an order that somebody else who signed it may have sent.
    #[must_use]
    pub fn has(&self, entry: &Hash48) -> bool {
        self.entry_with(entry).is_some()
    }

    /// The hash of the entry in which the order with this hash stands. It is the same one, unless a device has carried the order in. An order that
    /// waits has the hash of its entry ([`Waiting::place`](azlin_teamlog::Waiting)).
    #[must_use]
    pub fn entry_with(&self, order: &Hash48) -> Option<Hash48> {
        let mut lines = self.lines.iter().rev().map(|line| &line.entry);
        let found = lines.find(|entry| entry.hash == *order || entry.order_in_it().hash == *order);
        found.map(|entry| entry.hash)
    }

    /// What has become of the order with this hash, at `now`. An order that stands in the log does not count yet when it waits, and never when somebody
    /// has stopped it. So a program asks this before it says "done".
    ///
    /// Example: Anna and Bob have signed that Carol becomes an admin, and Bob's laptop has sent it. It waits for a day, and in the evening Dora stops
    /// it. The next morning Anna's program reads the text once more, and it says "stopped" and not "Carol is an admin".
    ///
    /// Every entry is read anew for that, as in [`TeamLog::at`], because the team as it is now does not say how a wait has ended.
    ///
    /// # Errors
    ///
    /// An entry does not count that has counted when it was read. That is a fault of this program.
    pub fn became(&self, order: &Hash48, now: Stamp) -> Result<Became, BadList> {
        let Some(entry) = self.entry_with(order) else {
            return Ok(Became::NotThere);
        };
        let mut state = TeamState::empty(self.account());
        let mut asked = None;
        for line in &self.lines {
            self.history.raise(&mut state, line.entry.epoch);
            let effects = apply_stored(&mut state, &line.entry, line.time);
            let effects = effects.map_err(|why| BadList::Entry {
                at: line.entry.seq,
                why: why.into(),
            })?;
            if line.entry.hash == entry {
                asked = Some(line.entry.seq);
            }
            if let Some(how) = asked.and_then(|asked| end_of_the_wait(asked, &effects)) {
                return Ok(how.into());
            }
        }
        let effects = settle(&mut state, self.known_until(now));
        if let Some(how) = asked.and_then(|asked| end_of_the_wait(asked, &effects)) {
            return Ok(how.into());
        }
        let waits = state.waiting().find(|waiting| waiting.place.hash == entry);
        Ok(waits.map_or(Became::Counts, |waiting| Became::Waits {
            until: waiting.counts_from,
        }))
    }

    /// What the entry at this place orders, and who has signed that first. `None`: this device has not read so far.
    ///
    /// Example: an order that Bob has to sign too is no longer good since entry 21 ([`Refusal::ChangedSince`](azlin_teamlog::Refusal)). His program
    /// says what that entry is: "Anna has suspended Carol".
    #[must_use]
    pub fn order_at(&self, at: ChainSeq) -> Option<OrderInIt<'_>> {
        self.line(at).map(|line| line.entry.order_in_it())
    }

    /// The entries that were read, the first one first.
    pub(crate) fn entries(&self) -> impl Iterator<Item = &RawEntry> {
        self.lines.iter().map(|line| &line.entry)
    }

    fn line(&self, at: ChainSeq) -> Option<&Line> {
        line(&self.lines, at)
    }

    /// The entries as they were read, without the team that comes out of them.
    pub(super) fn read_so_far(&self) -> TeamEntries {
        TeamEntries {
            lines: self.lines.clone(),
            seen: self.seen,
            history: self.history.clone(),
        }
    }

    /// The newest signed head that this device knows. It goes to the disk, so that a list which leaves something out is
    /// an alarm after a new start too.
    pub(super) const fn seen(&self) -> Option<SeenHead> {
        self.seen
    }

    /// Keeps a signed head: one that lies on the disk, before anything is read, or the one that came at the end, once
    /// every entry up to it was read and checked ([`TeamLog::check_end`]).
    pub(super) fn sees(&mut self, head: SeenHead) {
        self.seen = Some(SeenHead::newer(self.seen, head));
    }

    /// Checks the entries that a server has sent, and adds them. They follow the last one that was read. `head` is the
    /// time of the signed head that came with them: an entry that is said to be later is an alarm. So is one that is said
    /// to be older than a head without it that this device has seen ([`SeenHead::check`]).
    ///
    /// # Errors
    ///
    /// One of them does not count. Then none of them is added.
    pub fn take(&mut self, rows: &[TeamRow], head: Stamp) -> Result<(), BadList> {
        let mut entries = Vec::with_capacity(rows.len());
        let mut times = Vec::with_capacity(rows.len());
        for row in rows {
            let entry = raw(&row.entry).ok().filter(|entry| entry.seq == row.seq);
            let entry = entry.ok_or(BadList::Entry {
                at: row.seq,
                why: WhyNot::NoEntry,
            })?;
            entries.push(entry);
            times.push(row.time);
        }
        self.state = self.replayed(&entries, &times, head)?;
        // A server that is a second behind may have signed this head a second before the last one.
        self.signed = self.signed.max(Some(head));
        let mut before = self.lines.last().map(|line| line.times);
        for (entry, time) in entries.into_iter().zip(times) {
            let times = list_times(before.as_ref(), entry.seq, &entry.hash, time);
            before = Some(times);
            self.lines.push(Arc::new(Line { entry, time, times }));
        }
        Ok(())
    }

    /// The team after these entries. A restore can have cut the log between two of them: the ones behind the cut name it, and
    /// the ones before do not.
    fn replayed(
        &self,
        mut entries: &[RawEntry],
        mut times: &[Stamp],
        head: Stamp,
    ) -> Result<TeamState, BadList> {
        let verifier = document_verifier();
        let heads = Heads {
            seen: self.seen,
            now: head,
        };
        let mut state = self.state.clone();
        loop {
            self.history.go_on(&mut state)?;
            if entries.is_empty() {
                return Ok(state);
            }
            let read = state.head().map(|last| last.seq);
            let numbers = entries.iter().map(|entry| entry.seq);
            // At least one: when a server leaves some out, the rules of the log say so.
            let part = self.history.up_to_the_next_cut(read, numbers).max(1);
            let (now, later) = entries.split_at(part);
            let (stamps, later_stamps) = times.split_at(part);
            let after = replay(
                state,
                now,
                &verifier,
                &self.trusted,
                &EntryCodec,
                stamps,
                heads,
            );
            state = after.map_err(|(index, why)| BadList::Entry {
                // `replay` names one of the entries that it got.
                at: now.get(index).map_or(ChainSeq::MIN, |entry| entry.seq),
                why: why.into(),
            })?;
            (entries, times) = (later, later_stamps);
        }
    }

    /// Whether the log goes as far as it has to, once the server has said that there is no further entry. `head` is the
    /// place that the servers have signed, and `known` the last one that this device remembers from earlier.
    ///
    /// # Errors
    ///
    /// See [`BadList`].
    pub fn check_end(&self, head: &Place, known: Option<&Place>) -> Result<(), BadList> {
        check_end(self, (self.place(), &self.history), head, known)
    }

    /// Whether the entries up to the newest one of this head have the times that it names. Ask it for the head that this
    /// device has seen last, once [`TeamLog::check_end`] has found no other fault.
    ///
    /// # Errors
    ///
    /// [`BadList::OtherTimes`], an alarm.
    pub(super) fn check_times(&self, head: &SeenHead) -> Result<(), BadList> {
        check_times(self, |at| self.line(at).map(|line| line.times), head)
    }

    /// Whether these entries, with the times that the server has put beside them, give the team that the metadata group has
    /// signed. Ask it when the log ends at this head ([`TeamLog::check_end`]).
    ///
    /// # Errors
    ///
    /// [`BadList::OtherTimes`], [`BadList::AnotherTeam`] and [`BadList::TwoHistories`], all of them alarms.
    pub(super) fn check_team(&self, head: &Signed<TeamHead>) -> Result<(), BadList> {
        let at = head.told().place.seq;
        match compare(&self.state, head) {
            Ok(OwnRoot::Right) => Ok(()),
            Ok(OwnRoot::OtherEntry) => Err(BadList::TwoHistories { at }),
            Ok(OwnRoot::OtherTimes(other)) => Err(BadList::OtherTimes { at: other.at }),
            Ok(OwnRoot::NotThere | OwnRoot::LaterThanTheHead(_) | OwnRoot::Lie) => {
                Err(BadList::AnotherTeam { at })
            }
            // This device cannot make the tree, and that says nothing about the servers.
            Err(_) => Err(BadList::NotReadSoFar { at }),
        }
    }

    /// Every key that this member had, the first one first. The log names each with its public half.
    pub(super) fn keys_of(&self, member: &MemberId) -> Vec<PersonKey> {
        let mut state = TeamState::empty(self.account());
        let mut keys: Vec<PersonKey> = Vec::new();
        for line in &self.lines {
            // Each of these entries has counted before, when it was read.
            self.history.raise(&mut state, line.entry.epoch);
            if apply_stored(&mut state, &line.entry, line.time).is_err() {
                break;
            }
            let Some(row) = state.member(member) else {
                continue;
            };
            if keys.last().is_some_and(|last| last.epoch == row.key_epoch) {
                continue;
            }
            if let Some(Ok(public)) = row.keys.as_ref().map(strong_of) {
                keys.push(PersonKey {
                    epoch: row.key_epoch,
                    keys: public,
                });
            }
        }
        keys
    }

    /// Whether this person said yes to the entry of a space with one of the passkeys that `team` has for her.
    pub(super) fn person_says(
        &self,
        team: &TeamState,
        member: &MemberId,
        entry: &Hash48,
        answers: &[PasskeyProof],
    ) -> PersonSays {
        let Some(member) = team.member(member) else {
            return PersonSays::NotKnown;
        };
        if member.passkeys.is_empty() {
            return PersonSays::HasNone;
        }
        // Without the name for which our passkeys are made nobody can check one.
        let Some(party) = self.passkeys() else {
            return PersonSays::NotKnown;
        };
        let said_yes = answers.iter().any(|answer| {
            let key = member.passkeys.get(&answer.passkey);
            key.is_some_and(|key| key.said_yes(answer, entry.as_bytes(), party).is_ok())
        });
        if said_yes {
            PersonSays::Yes
        } else {
            PersonSays::No
        }
    }

    /// The team at one moment after the other, from the first entry on.
    pub(super) fn walk(&self) -> Walk<'_> {
        Walk {
            log: self,
            next: 0,
            state: TeamState::empty(self.account()),
        }
    }
}

/// How the wait of the order at this place has ended with these effects. `None`: it has not.
fn end_of_the_wait(asked: ChainSeq, effects: &Effects) -> Option<WaitEnd> {
    effects.registry.iter().find_map(|delta| match delta {
        RegistryDelta::WaitingOver { seq, how } if *seq == asked => Some(*how),
        _of_something_else => None,
    })
}

/// [`TeamLog::check_end`], for both lists. `last` is the last entry that was read, and `history` what the list was read by.
pub(super) fn check_end(
    list: &impl ReadList,
    (last, history): (Option<Place>, &History),
    head: &Place,
    known: Option<&Place>,
) -> Result<(), BadList> {
    if let Some(known) = known {
        match known.fits(list) {
            Fits::Same | Fits::LostWithRestore => {}
            Fits::OtherHash => return Err(BadList::TwoHistories { at: known.seq }),
            // There was a restore after the one that this device knows of, and it may have taken the place away.
            Fits::NotReadYet if head.restores > known.restores => {
                return Err(BadList::SetBack {
                    restores: head.restores,
                });
            }
            // By the word of the servers there was none, so the place has to be there.
            Fits::NotReadYet => {
                return Err(BadList::EndsBefore {
                    known: *known,
                    shown: last.map(|last| last.seq),
                });
            }
            // The place is from before a restore, and this device has not read what the restore took away.
            Fits::NotKnown => {
                return Err(BadList::SetBack {
                    restores: list.restores(),
                });
            }
        }
    }
    let Some(last) = last else {
        return Err(BadList::LeavesOut { head: head.seq });
    };
    history.reaches_the_cut(&last)?;
    match last.beside(head) {
        Beside::Same => Ok(()),
        Beside::OtherHash => Err(BadList::TwoHistories { at: head.seq }),
        Beside::Before => Err(BadList::LeavesOut { head: head.seq }),
        // The entries came from a server that knows more than the one that gave the head.
        Beside::After | Beside::LaterRestore => Err(BadList::EndsBefore {
            known: last,
            shown: Some(head.seq),
        }),
        Beside::EarlierRestore => Err(BadList::SetBack {
            restores: head.restores,
        }),
    }
}

/// [`TeamLog::check_times`], for both lists. `times` gives the times of all entries up to one that was read, as
/// [`list_times`] adds them up.
///
/// The leader gives an entry its time, and nobody signs the two together. Example: somebody has broken into one server. It
/// shows the entry that takes Bob's laptop out, and writes last month beside it. The head that came with the list says that
/// it was today. If he holds the keys of the whole metadata group, he signs a head that fits, and the one that this device
/// has seen last night does not.
pub(super) fn check_times(
    list: &impl ReadList,
    times: impl FnOnce(ChainSeq) -> Option<Hash48>,
    head: &SeenHead,
) -> Result<(), BadList> {
    let at = head.place.seq;
    match list.entry(at) {
        EntryRead::Hash(entry) => {
            let fits = head.check_times(at, &entry, times(at));
            fits.map_err(|other| BadList::OtherTimes { at: other.at })
        }
        // Whether the list has to go as far as this head is what `check_end` says.
        EntryRead::NotReadYet | EntryRead::NotKnown => Ok(()),
    }
}

impl ReadList for TeamLog {
    fn restores(&self) -> RestoreEpoch {
        self.history.newest()
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        entry(&self.lines, seq)
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        self.history.kept_since(restores)
    }
}

/// The entries of a team log, for whoever compares places with them ([`Place::fits`]). A copy costs little: the entries themselves are
/// shared with the log.
#[derive(Clone)]
pub(super) struct TeamEntries {
    lines: Vec<Arc<Line>>,
    seen: Option<SeenHead>,
    history: History,
}

impl TeamEntries {
    /// The end of the log by the newest signed head that this device knows.
    pub(super) fn end(&self) -> Option<EndOfList> {
        self.seen.map(end_by)
    }
}

impl ReadList for TeamEntries {
    fn restores(&self) -> RestoreEpoch {
        self.history.newest()
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        entry(&self.lines, seq)
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        self.history.kept_since(restores)
    }
}

impl fmt::Debug for TeamEntries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TeamEntries({})", self.lines.len())
    }
}

fn line(lines: &[Arc<Line>], at: ChainSeq) -> Option<&Line> {
    let found = lines.binary_search_by_key(&at, |line| line.entry.seq);
    lines.get(found.ok()?).map(Arc::as_ref)
}

fn entry(lines: &[Arc<Line>], seq: ChainSeq) -> EntryRead {
    match line(lines, seq) {
        Some(line) => EntryRead::Hash(line.entry.hash),
        None => EntryRead::NotReadYet,
    }
}

/// How far a list goes by a signed head of it.
pub(super) const fn end_by(head: SeenHead) -> EndOfList {
    EndOfList {
        last: head.place,
        signed_at: head.signed,
    }
}

/// The names in the log are left out.
impl fmt::Debug for TeamLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TeamLog({}, {} entries)",
            self.account(),
            self.lines.len()
        )
    }
}

/// The team at one moment after the other. The member list of a space is read with it: each of its entries is judged by
/// the team and by the rules of its own time.
///
/// Example: in March the company allows guests, and Anna lets one in. In May it forbids them. Whoever reads the list in
/// June with the rules of June would refuse the entry of March, and with it everything after it.
pub(super) struct Walk<'a> {
    log: &'a TeamLog,
    next: usize,
    state: TeamState,
}

impl Walk<'_> {
    /// The team for an entry that the servers took at `time`, and whose author had read the team log up to `read`:
    /// everything from before that time, and everything that he had read.
    ///
    /// A removal in the same second that he had not read is left out. Nobody can say which of the two was first, and
    /// when it was the removal, the servers have refused the entry already.
    ///
    /// `time` never falls from one call to the next, for the times of a list never do.
    pub(super) fn go_to(&mut self, time: Stamp, read: ChainSeq) -> Result<&TeamState, BadList> {
        while let Some(line) = self.log.lines.get(self.next) {
            if line.time >= time && line.entry.seq > read {
                break;
            }
            let history = &self.log.history;
            history.raise(&mut self.state, line.entry.epoch);
            apply_stored(&mut self.state, &line.entry, line.time).map_err(|why| {
                BadList::Entry {
                    at: line.entry.seq,
                    why: why.into(),
                }
            })?;
            self.next += 1;
        }
        settle(&mut self.state, time);
        Ok(&self.state)
    }
}

/// The entry of a message, as the rules of the log read it. Its signatures are not checked yet.
fn raw(sent: &TeamEntry) -> Result<RawEntry, NotAnEntry> {
    read_entry(SentEntry {
        entry: sent.entry.as_bytes().to_vec(),
        signatures: sent.signatures.as_bytes().to_vec(),
        cosigners: sent
            .cosigners
            .as_slice()
            .iter()
            .map(|cosigner| (cosigner.by, cosigner.signatures.as_bytes().to_vec()))
            .collect(),
        passkeys: sent.passkeys.as_slice().to_vec(),
        names: match &sent.names {
            Setting::Is(names) => Some(names.as_bytes().to_vec()),
            Setting::Unset => None,
        },
    })
}

#[cfg(test)]
#[path = "team_test.rs"]
mod tests;

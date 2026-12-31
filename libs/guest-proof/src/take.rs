//! Takes an answer to `member_get`, or refuses it whole.
//!
//! An answer is checked in this order, and what does not hold changes the memory in no way:
//!
//! 1. The head: it is about the account, the metadata group signed it, at most 10 minutes ago, and it goes on
//!    from everything that this device has seen of the log.
//! 2. Each row leads to the root in the head.
//! 3. The entries, from the lowest place up (`entries.rs`). Then the rows: each is about somebody whom an entry
//!    brought in.
//! 4. Everybody who signed one of the entries, by his row: he was there before the entry.
//! 5. The answer is about the one that was asked for.

use azlin_chain::{
    DocumentRefusal, DocumentVerifier, GroupTime, HeadPin, NotByTheGroup, PinVerdict, Restores,
    Running, Signed, TeamHead,
};
use azlin_known::Read;
use azlin_regbase::Beside;
use azlin_seams::{ChainSeq, GroupId, MemberId, SignatureVerifier, Stamp};
use azlin_spaces::{InGroup, Moment, OtherTeam};
use azlin_teamlog::rows::{self, DeviceRow, KeyIs, MemberRow, NoRow, Row, RowId, RowWay};
use azlin_teamlog::{Away, DeviceState, LogMoment, MemberState};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{MemberProof, Neighbours, ProvenRow, WhoIs};

use crate::account::{Account, Direct, GroupHeld, Seen, Was};
use crate::entries::{read, Check, Hand, RolesBy, Rows};
use crate::refuse::{NoProof, SignedLie};

/// What checks the signatures.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `Account::take`.
#[derive(Clone, Copy)]
pub struct Keys<'a> {
    /// The metadata groups of the signed map, and their keys. The group that keeps the account is one of them. Whoever
    /// has no map with it yet hears [`NoProof::KeyNotKnown`].
    pub documents: DocumentVerifier<'a>,
    /// The signatures of people and devices.
    pub signatures: &'a dyn SignatureVerifier,
}

/// Where a head comes from.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `Account::take`.
#[derive(Debug)]
pub enum Head<'a> {
    /// It has just come with an answer.
    New {
        /// The newest heads that this device has seen from the metadata group of the account.
        pin: &'a mut HeadPin,
        /// The records of the restores that this device has read, of that same group.
        known: &'a Restores,
        /// The time that the group has signed.
        now: GroupTime,
        /// A new reading of the clock that only runs forward.
        running: Running,
    },
    /// It was new when it came, and this device kept the answer. The kept answers are taken in the order in
    /// which they came.
    ///
    /// What such an answer says holds up to its place. Somebody who has left after it is still in there, so
    /// after a start the program asks again before it gives anybody a key. The group changes its key from time to
    /// time, and the map does not name the old ones for good: then this is [`NoProof::KeyNotKnown`], and the
    /// program asks for a new answer. A new one shows the same people.
    Kept,
}

impl Account {
    /// Checks an answer and remembers what it shows. `who` is what was asked.
    ///
    /// Example: a file in the shared folder is signed by a device of which nobody knows anything. The client
    /// asks for it, gives the answer in here, and asks `Writers::writer` again.
    ///
    /// # Errors
    ///
    /// [`NoProof`]: the answer is not taken, and this account is as it was before. Whoever was asked about
    /// stays "not known". [`NoProof::who_is_wrong`] says whether to ask again.
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: the client.
    pub fn take(
        &mut self,
        who: &WhoIs,
        head: &Signed<TeamHead>,
        proof: &MemberProof,
        how: Head<'_>,
        keys: &Keys<'_>,
    ) -> Result<(), NoProof> {
        self.is_signed(head, how, keys)?;
        let mut then = self.clone();
        then.goes_on_to(head)?;
        let says = head.told();
        let rows = open_rows(says, proof)?;
        let hands = then.take_entries(says, proof, &rows, keys)?;
        for row in rows {
            then.take_row(row, says)?;
        }
        then.take_neighbours(who, says, proof)?;
        for hand in &hands {
            then.was_there(hand, says)?;
        }
        then.is_about(who, says, proof)?;
        if let WhoIs::InGroup { member, group } = who {
            let asked = then.asked.entry((*member, *group));
            let head = asked.or_insert(says.place.seq);
            *head = says.place.seq.max(*head);
        }
        let when = |head: &TeamHead| (head.place.seq, head.signed);
        let newest = then.newest.as_ref().map(|newest| when(newest.told()));
        if newest.is_none_or(|newest| newest <= when(says)) {
            then.newest = Some(head.clone());
        }
        *self = then;
        Ok(())
    }

    fn is_signed(
        &self,
        head: &Signed<TeamHead>,
        how: Head<'_>,
        keys: &Keys<'_>,
    ) -> Result<(), NoProof> {
        if head.told().account != self.account {
            return Err(NoProof::OtherAccount);
        }
        let checked = head.check(self.account, keys.documents);
        let checked = checked.map_err(|why| match why {
            DocumentRefusal::OtherList => NoProof::OtherAccount,
            DocumentRefusal::NotSigned(NotByTheGroup::KeyNotKnown) => NoProof::KeyNotKnown,
            DocumentRefusal::NotSigned(NotByTheGroup::BadSignature(_)) => NoProof::HeadNotSigned,
        })?;
        let (pin, known, now, running) = match how {
            Head::New {
                pin,
                known,
                now,
                running,
            } => (pin, known, now, running),
            Head::Kept => return Ok(()),
        };
        checked.fresh(&now, running).map_err(NoProof::NotFresh)?;
        match pin.offer_team(self.account, head.clone(), known, keys.documents) {
            PinVerdict::Advanced | PinVerdict::Unchanged => Ok(()),
            PinVerdict::BadSignature => Err(NoProof::HeadNotSigned),
            PinVerdict::OtherList => Err(NoProof::OtherAccount),
            verdict @ (PinVerdict::RefusedOlder { .. }
            | PinVerdict::Fork(_)
            | PinVerdict::Refused(_)
            | PinVerdict::Full
            // These three are about the files of a space.
            | PinVerdict::FilesAdvanced
            | PinVerdict::OlderFiles { .. }
            | PinVerdict::FilesFork(_)) => Err(NoProof::Head(verdict)),
        }
    }

    /// The head against the newest one that was taken, and against every place that was named.
    fn goes_on_to(&mut self, head: &Signed<TeamHead>) -> Result<(), NoProof> {
        let place = head.told().place;
        let two_histories = NoProof::TwoHistories { place: place.seq };
        if let Some(known) = &self.newest {
            let is_of_the_same_time = known.told().signed == head.told().signed;
            match place.beside(&known.told().place) {
                Beside::Same if is_of_the_same_time && known.told().state != head.told().state => {
                    return Err(NoProof::Lie(Box::new(SignedLie {
                        known: known.clone(),
                        came: head.clone(),
                    })))
                }
                // An order that waits can come to its end between two heads of one place.
                Beside::Same | Beside::After => {}
                Beside::OtherHash => return Err(two_histories),
                Beside::LaterRestore => self.forget(),
                Beside::Before | Beside::EarlierRestore => {
                    let newest = known.told().place.seq;
                    return Err(NoProof::Head(PinVerdict::RefusedOlder { newest }));
                }
            }
        }
        let Some(named) = self.least else {
            return Ok(());
        };
        match named.beside(&place) {
            Beside::Same | Beside::Before | Beside::EarlierRestore => Ok(()),
            Beside::After | Beside::LaterRestore => Err(NoProof::TooEarly {
                named,
                shown: place,
            }),
            Beside::OtherHash => Err(two_histories),
        }
    }

    fn take_entries(
        &mut self,
        head: &TeamHead,
        proof: &MemberProof,
        rows: &[Row],
        keys: &Keys<'_>,
    ) -> Result<Vec<Hand>, NoProof> {
        let sent = proof.entries.as_slice().iter().enumerate();
        let entries = sent.map(|(number, sent)| {
            read(sent).map_err(|_not_an_entry| NoProof::NotAnEntry { number })
        });
        let entries = entries.collect::<Result<Vec<_>, _>>()?;
        let members = rows.iter().filter_map(of_a_member).collect();
        let mut check = Check {
            signatures: keys.signatures,
            roles: RolesBy::Rows(Rows::new(members, &entries)),
            hands: Vec::new(),
        };
        let mut before: Option<ChainSeq> = None;
        for entry in &entries {
            let place = entry.seq;
            if entry.account != self.account {
                return Err(NoProof::AnotherAccount { came: entry.hash });
            }
            let goes_up = before.is_none_or(|before| before < place);
            if !goes_up || place > head.place.seq || entry.epoch > head.place.restores {
                return Err(NoProof::OutOfOrder { place });
            }
            // A place that was named before the newest restore may be lost, so it does not count here.
            let least = self
                .least
                .filter(|least| least.restores == head.place.restores);
            let mut named = [Some(head.place), least].into_iter().flatten();
            if named.any(|named| named.seq == place && named.hash != entry.hash) {
                return Err(NoProof::TwoHistories { place });
            }
            self.entry(entry, &mut check)?;
            before = Some(place);
        }
        Ok(check.hands)
    }

    fn take_row(&mut self, row: Row, head: &TeamHead) -> Result<(), NoProof> {
        // An order that waits can have come to its end after the newest entry, so it can count from the next
        // place on.
        let can_be_out = |out: Option<ChainSeq>| {
            out.is_none_or(|out| out <= head.place.seq || Some(out) == head.place.seq.next())
        };
        // The place and the time say the same thing, so they come together. And a head knows no later time than its own.
        let is_out = |out: Option<ChainSeq>, since: Option<Stamp>| match (out, since) {
            (Some(_), Some(since)) => since <= head.signed,
            (Some(_), None) | (None, Some(_) | None) => false,
        };
        let is_there = |out: Option<ChainSeq>, since: Option<Stamp>| (out, since) == (None, None);
        let place = head.place.seq;
        match row {
            Row::State(_) => {}
            Row::Member(row) => {
                let person = self.members.get_mut(&row.id);
                let person = person.ok_or(NoProof::NobodyBroughtInMember(row.id))?;
                let is_right = match row.state {
                    MemberState::Invited | MemberState::Pending => {
                        is_there(row.out_from, row.out_at) && row.away.is_empty()
                    }
                    MemberState::Active => {
                        if person.joined.is_none() {
                            return Err(NoProof::NobodyBroughtInMember(row.id));
                        }
                        is_there(row.out_from, row.out_at)
                    }
                    MemberState::Suspended | MemberState::Removed => {
                        is_out(row.out_from, row.out_at)
                    }
                };
                let is_over =
                    |over: &Away| can_be_out(Some(over.to.place)) && over.to.at <= head.signed;
                let is_right = is_right && row.away.iter().all(is_over) && in_order(&row);
                if !is_right || person.kind != row.kind || !can_be_out(row.out_from) {
                    return Err(NoProof::AnotherMember(row.id));
                }
                let other_key = NoProof::AnotherKey(row.id);
                if !person.can_have(row.key.as_ref(), place) {
                    return Err(other_key);
                }
                let came = seen(row, head);
                let known = person.row.take();
                if known
                    .as_ref()
                    .is_some_and(|known| !key_goes_on(known, &came))
                {
                    return Err(other_key);
                }
                person.row = Some(newer_of(known, came, absences)?);
            }
            Row::Device(row) => {
                let machine = self.devices.get_mut(&row.id);
                let machine = machine.ok_or(NoProof::NobodyBroughtInDevice(row.id))?;
                let is_right = match row.state {
                    DeviceState::Pending { .. } | DeviceState::Active => {
                        is_there(row.out_from, row.taken_out)
                    }
                    DeviceState::Revoked => is_out(row.out_from, row.taken_out),
                };
                let is_the_one = machine.member == row.member && machine.key.id() == row.key;
                if !is_right || !is_the_one || !can_be_out(row.out_from) {
                    return Err(NoProof::AnotherDevice(row.id));
                }
                let came = seen(row, head);
                let out = |row: &DeviceRow| {
                    let from = row.out_from.zip(row.taken_out);
                    let from = from.map(|(place, at)| LogMoment { place, at });
                    let end = End::Never;
                    from.map(|from| Absence { from, end }).into_iter().collect()
                };
                machine.row = Some(newer_of(machine.row.take(), came, out)?);
            }
            Row::Group(row) => {
                let held = GroupHeld {
                    parent: row.parent,
                    kind: row.kind,
                    ends: row.ends,
                };
                let line = self.groups.entry(row.id).or_default();
                line.row(place, held, Some(row.changed));
            }
            Row::InGroup(row) => {
                let held = Direct::In {
                    role: row.role,
                    ends: row.ends,
                };
                self.direct(row.member, row.group).row(place, held, None);
            }
        }
        Ok(())
    }

    /// Two rows that stand beside each other in the tree show that there is none between them.
    fn take_neighbours(
        &mut self,
        who: &WhoIs,
        head: &TeamHead,
        proof: &MemberProof,
    ) -> Result<(), NoProof> {
        let Setting::Is(Neighbours { before, after }) = &proof.neighbours else {
            return Ok(());
        };
        let (before, after) = (way_beside(before), way_beside(after));
        let is_none = |id: &RowId| {
            let size = proof.size.get();
            rows::is_none(id, before.as_ref(), after.as_ref(), size, &head.state)
        };
        let place = head.place.seq;
        match who {
            WhoIs::Device { device } => {
                let id = RowId::Device(*device);
                is_none(&id)?;
                if self.devices.contains_key(device) {
                    return Err(NoProof::RowIsGone);
                }
                self.nobody.insert(id, seen((), head));
            }
            WhoIs::Member { member } => {
                let id = RowId::Member(*member);
                is_none(&id)?;
                if self.members.contains_key(member) {
                    return Err(NoProof::RowIsGone);
                }
                self.nobody.insert(id, seen((), head));
            }
            WhoIs::InGroup { member, group } => {
                // Either he is not in the group itself, or not in one below it that he was in before.
                let of_member = self.in_groups.get(member).into_iter().flatten();
                let known = of_member.map(|(group, _)| *group);
                let is_out = |group: &GroupId| {
                    let id = RowId::InGroup {
                        group: *group,
                        member: *member,
                    };
                    is_none(&id).is_ok()
                };
                let out_of = known.chain([*group]).find(is_out);
                let out_of = out_of.ok_or(NoRow::NotBeside)?;
                self.direct(*member, out_of).row(place, Direct::Out, None);
            }
        }
        Ok(())
    }

    /// Whoever signed an entry was there when it came.
    ///
    /// An order that takes him out and had to wait counts before the entry whose place it names. The entry with
    /// which he goes himself has the same place and is not among these.
    fn was_there(&self, hand: &Hand, head: &TeamHead) -> Result<(), NoProof> {
        let place = hand.place;
        let not_shown = NoProof::SignerNotShown { place };
        let Some(device) = self.devices.get(&hand.device) else {
            return Err(not_shown);
        };
        let at = Moment {
            place,
            time: hand.at,
            now: head.signed,
        };
        match self.both_right_at(device, &at) {
            Was::There => Ok(()),
            Was::Out { .. } => Err(NoProof::SignerWasOut { place }),
            Was::Waits { .. } => Err(NoProof::NoRight { place }),
            Was::NotYet | Was::NotKnown => Err(not_shown),
        }
    }

    fn is_about(&self, who: &WhoIs, head: &TeamHead, proof: &MemberProof) -> Result<(), NoProof> {
        let place = head.place.seq;
        let is_nobody = |id: RowId| self.nobody.get(&id).is_some_and(|seen| seen.head == place);
        let member = |member| {
            let person = self.members.get(member);
            let row = person.and_then(|person| person.row.as_ref());
            row.is_some_and(|row| row.head == place)
        };
        let is_answered = match who {
            WhoIs::Device { device } => match self.devices.get(device) {
                Some(found) => {
                    found.row.is_some_and(|row| row.head == place) && member(&found.member)
                }
                None => is_nobody(RowId::Device(*device)),
            },
            WhoIs::Member { member: id } => member(id) || is_nobody(RowId::Member(*id)),
            WhoIs::InGroup { member: id, group } => {
                let now = Moment {
                    place,
                    time: head.signed,
                    now: head.signed,
                };
                let is_in = || self.in_group(id, group, &now) == Read::Known(InGroup::Yes);
                member(id) && (matches!(proof.neighbours, Setting::Is(_)) || is_in())
            }
        };
        if is_answered {
            Ok(())
        } else {
            Err(NoProof::NotAsked)
        }
    }
}

fn open_rows(head: &TeamHead, proof: &MemberProof) -> Result<Vec<Row>, NoRow> {
    let size = proof.size.get();
    let sent = proof.rows.as_slice().iter();
    sent.map(|row| rows::open(&way_of(row), size, &head.state))
        .collect()
}

fn of_a_member(row: &Row) -> Option<(MemberId, MemberRow)> {
    match row {
        Row::Member(row) => Some((row.id, row.clone())),
        Row::State(_) | Row::Device(_) | Row::Group(_) | Row::InGroup(_) => None,
    }
}

fn seen<T>(row: T, head: &TeamHead) -> Seen<T> {
    Seen {
        row,
        head: head.place.seq,
        signed: head.signed,
    }
}

/// How a time ends in which somebody is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// He was removed. For a device there is no other way.
    Never,
    /// He is suspended, and that can be taken back.
    Open,
    /// He came back.
    Over(LogMoment),
}

/// A time in which somebody was out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Absence {
    from: LogMoment,
    end: End,
}

/// Every time in which a member was out, the oldest first.
fn absences(row: &MemberRow) -> Vec<Absence> {
    let over = row.away.iter().map(|away| Absence {
        from: away.from,
        end: End::Over(away.to),
    });
    let now = row.out_from.zip(row.out_at).map(|(place, at)| Absence {
        from: LogMoment { place, at },
        end: match row.state {
            MemberState::Suspended => End::Open,
            MemberState::Invited
            | MemberState::Pending
            | MemberState::Active
            | MemberState::Removed => End::Never,
        },
    });
    over.chain(now).collect()
}

/// Whether he went after he had come back the last time. The order of the earlier times is checked when the row is read.
fn in_order(row: &MemberRow) -> bool {
    let (Some(last), Some(place), Some(at)) = (row.away.last(), row.out_from, row.out_at) else {
        return true;
    };
    last.to.place <= place && last.to.at <= at
}

/// Whether the newer one of two rows can say this about the same time. `head` is the newest place that the older one knew.
fn goes_on(old: &Absence, new: &Absence, head: ChainSeq) -> bool {
    old.from == new.from
        && match (old.end, new.end) {
            (End::Open, End::Open | End::Never) => true,
            // The older row says that he was still out then.
            (End::Open, End::Over(to)) => to.place > head,
            (End::Never | End::Over(_), _) => old.end == new.end,
        }
}

/// Whether the first one of two rows is of an earlier time than the second one.
fn is_older<T>(one: &Seen<T>, other: &Seen<T>) -> bool {
    (one.head, one.signed) < (other.head, other.signed)
}

/// Whether both rows of a member can be right about his key. The next key has a later entry, and a key that is due to be
/// replaced is never good again.
///
/// Example: Carol's phone is stolen, and her laptop takes it out with entry 40. Since then her key is due. A server that shows
/// the same key as good at entry 50 wants others to seal to the one that the thief has.
fn key_goes_on(known: &Seen<MemberRow>, came: &Seen<MemberRow>) -> bool {
    let (old, new) = if is_older(came, known) {
        (came, known)
    } else {
        (known, came)
    };
    match (&old.row.key, &new.row.key) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(old), Some(new)) if old.from == new.from => {
            old.id == new.id
                && match (old.state, new.state) {
                    (KeyIs::Good, KeyIs::Good | KeyIs::Due) | (KeyIs::Due, KeyIs::Due) => true,
                    (KeyIs::Due, KeyIs::Good) => false,
                }
        }
        (Some(old), Some(new)) => old.from < new.from,
    }
}

/// Of two rows of one person or device the one that says more, when both can be true.
///
/// Two answers can cross each other on their way, so the one that comes second can be the older one.
///
/// Example: Bob was suspended with entry 40 and came back with entry 45. A row of entry 42 says that he is out, and one of
/// entry 50 says that he is there and was out from 40 to 45. Both are right. A row of entry 50 without these two numbers
/// hides that he was out, and what somebody signed then with his laptop would count.
fn newer_of<T>(
    known: Option<Seen<T>>,
    came: Seen<T>,
    absences: impl Fn(&T) -> Vec<Absence>,
) -> Result<Seen<T>, NoProof> {
    let Some(known) = known else {
        return Ok(came);
    };
    let (old, new) = if is_older(&came, &known) {
        (came, known)
    } else {
        (known, came)
    };
    let (before, now) = (absences(&old.row), absences(&new.row));
    let Some((same, later)) = now.split_at_checked(before.len()) else {
        return Err(NoProof::CameBack);
    };
    let mut both = before.iter().zip(same);
    if both.all(|(before, now)| goes_on(before, now, old.head))
        && later.iter().all(|absence| absence.from.place > old.head)
    {
        Ok(new)
    } else {
        Err(NoProof::CameBack)
    }
}

fn way_of(row: &ProvenRow) -> RowWay {
    RowWay {
        row: row.row.as_bytes().to_vec(),
        place: row.place.get(),
        path: row.path.as_slice().to_vec(),
    }
}

fn way_beside(row: &Setting<ProvenRow>) -> Option<RowWay> {
    match row {
        Setting::Unset => None,
        Setting::Is(row) => Some(way_of(row)),
    }
}

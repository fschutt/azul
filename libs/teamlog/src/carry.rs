//! An order that several people sign while the log goes on (`order_carry`, planning/architecture.md section 5.9).
//!
//! Example: in a company that takes two people for it, Anna makes Carol an admin. She sends Bob the text at ten, and he signs
//! it at noon. At eleven somebody has invited a trainee. The text names the entry before it, and that is not the newest one any
//! more, so it cannot go in at the place that it names.
//!
//! It cannot go in at a later place either. Each entry names the hash of the one before it, and so each signature covers the
//! whole log up to there. An entry that names an older one leaves a hole: nobody after it has signed the trainee's entry, and
//! whoever has stolen the key of the servers could take it out later, or a removal.
//!
//! So the order stays byte for byte as both have signed it, and the device of one of them makes a normal entry behind the
//! newest one, with the order in it. Nobody is asked again. Beside that entry stand the signatures and the passkeys of all who
//! signed the order.
//!
//! When it counts, [`still_counts`] says, for the servers and for every device that reads the log. It needs to know what has
//! happened since the order was signed, and that is what [`LastDay`] is for: a row for each entry of the last day. The answer
//! depends on these rows, so the hash of the state covers them.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azlin_regbase::{CosignedBy, Place};
use azlin_seams::{ChainSeq, DeviceId, GroupId, Hash48, MemberId, Stamp};

use crate::admit::{check_signed_time, Refusal};
use crate::codec::{name_of_the_order, EntryCodec};
use crate::decode::{canonical_of, DecodedEntry, EntryDecoder, NotAnEntry};
use crate::hash::entry_hash;
use crate::ops::{AppName, NameOf, Op, OpName, PolicyScope, Which};
use crate::order::A_DAY;
use crate::proposal::{RawEntry, Signer};
use crate::state::TeamState;
use crate::waiting::Waiting;

/// The most rows that the state keeps of the last day.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `LastDay`.
pub(crate) const MOST_ROWS: usize = 1_000;

/// Whether an order may travel inside another entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MayBeCarried {
    Yes,
    /// It goes in by itself or not at all.
    No,
}

/// `genesis` opens the log, `member_join` is signed by a device that nobody knows yet, `entitlement` comes from the payments
/// service, and an order that carries another one is no order of a person. Every other one can be carried.
pub(crate) const fn may_be_carried(op: OpName) -> MayBeCarried {
    match op {
        OpName::Genesis | OpName::MemberJoin | OpName::Entitlement | OpName::OrderCarry => {
            MayBeCarried::No
        }
        OpName::DeviceAdd
        | OpName::DeviceRemove
        | OpName::DeviceRefuse
        | OpName::MemberInvite
        | OpName::MemberRole
        | OpName::MemberSuspend
        | OpName::MemberResume
        | OpName::MemberRemove
        | OpName::MemberManaged
        | OpName::MemberRekey
        | OpName::GroupCreate
        | OpName::GroupMember
        | OpName::GroupMove
        | OpName::GroupKind
        | OpName::GroupRename
        | OpName::Rename
        | OpName::GroupState
        | OpName::GroupRole
        | OpName::GroupRekey
        | OpName::PolicySet
        | OpName::EscrowSet
        | OpName::EscrowOpen
        | OpName::AuditKeySet
        | OpName::AdminQuorumSet
        | OpName::Delegate
        | OpName::App
        | OpName::PasskeysSet
        | OpName::RecoverySet
        | OpName::Stop
        | OpName::AccountDelete => MayBeCarried::Yes,
    }
}

/// An order inside the entry that carries it: the bytes that its signers have signed, and what these bytes say.
///
/// There is no other way to one than [`CarriedOrder::read`], so the two always belong together, and nobody has one with an order
/// in it that cannot be carried.
///
/// Implements planning/architecture.md section 5.9 (`order_carry`).
///
/// Caller: `Op::OrderCarry`; whoever checks the signatures of an entry by himself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarriedOrder {
    bytes: Vec<u8>,
    says: Box<DecodedEntry>,
}

impl CarriedOrder {
    /// Reads the signed bytes of an order, the name of the format in front, as they stand in an entry.
    ///
    /// # Errors
    ///
    /// [`NotAnEntry`]: they are no entry of a team log, or one that is never carried, for example the one with which somebody
    /// joins.
    ///
    /// Implements planning/architecture.md section 5.9 (`order_carry`).
    ///
    /// Caller: the reader of the signed bytes, the device that carries an order.
    pub fn read(bytes: &[u8]) -> Result<CarriedOrder, NotAnEntry> {
        // First only which order it is. Otherwise somebody could put an entry into an entry into an entry, a few hundred times,
        // and the reader would go down with them.
        let text = canonical_of(bytes).ok_or(NotAnEntry)?;
        match may_be_carried(name_of_the_order(text)?) {
            MayBeCarried::Yes => {}
            MayBeCarried::No => return Err(NotAnEntry),
        }
        Ok(CarriedOrder {
            says: Box::new(EntryCodec.decode(text)?),
            bytes: bytes.to_vec(),
        })
    }

    /// The bytes that everybody who signed the order has signed.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// What they say: the order, who signed it first, when, and behind which entry.
    #[must_use]
    pub fn says(&self) -> &DecodedEntry {
        &self.says
    }

    /// The first signer, as he stands beside the entry that carries the order. `None`: a key of a service signed it. No device
    /// belongs to that one, so nobody can carry its order.
    #[must_use]
    pub fn signed_first(&self) -> Option<CosignedBy> {
        first_signer(&self.says.signer)
    }

    /// The hash of the order. The passkeys of those who signed it have answered to this one.
    #[must_use]
    pub fn hash(&self) -> Hash48 {
        entry_hash(&self.bytes)
    }
}

/// What an entry orders, and who has signed that first. See [`RawEntry::order_in_it`].
///
/// Implements planning/architecture.md section 5.9 (`order_carry`).
///
/// Caller: whoever shows an entry or sends a notice about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderInIt<'a> {
    /// The order. It is never an `order_carry`.
    pub op: &'a Op,
    /// Who signed it first.
    pub signer: Signer,
    /// The time that he gave.
    pub at: Stamp,
    /// The hash of the order.
    pub hash: Hash48,
}

impl RawEntry {
    /// What this entry orders. As a rule that is the entry itself. When it carries an order that several people signed, it is the
    /// one inside, with its own first signer.
    ///
    /// Example: Bob's laptop carries the order of Anna and Bob that Carol becomes an admin. The history says "Anna made Carol
    /// an admin", and never "Bob carried an order".
    ///
    /// Implements planning/architecture.md section 5.9 (`order_carry`).
    ///
    /// Caller: whoever shows an entry, sends a notice about it, or asks what an entry does.
    #[must_use]
    pub fn order_in_it(&self) -> OrderInIt<'_> {
        match &self.op {
            Op::OrderCarry { order } => {
                let says = order.says();
                OrderInIt {
                    op: &says.op,
                    signer: says.signer,
                    at: says.at,
                    hash: order.hash(),
                }
            }
            op => OrderInIt {
                op,
                signer: self.signer,
                at: self.at,
                hash: self.hash,
            },
        }
    }
}

/// What an entry can be about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Whom {
    Member(MemberId),
    Device(DeviceId),
    Group(GroupId),
    /// The rules of the account: who may do what, how many sign, and what holds in which group.
    Rules,
    /// The key to which the log of events is sealed.
    AuditKey,
    App(AppName),
    /// The end of the account.
    Account,
    /// The order of the entry at this place, while it waits.
    Order(ChainSeq),
    /// What somebody or something is called. That is another thing than the person. Example: Anna and Bob make Carol an admin,
    /// and between the two signatures somebody corrects her name. The order goes on. Two orders that both give her a name do
    /// not: the one that was signed first does not take the place of the newer name.
    Name(NameOf),
}

/// Whom an order is about. It is asked for the order that somebody carries and for every entry that came in between, and this is
/// the only place that says it.
///
/// `state` is the one in which the order has not counted yet.
///
/// The id of the key of the names stands in the first entry and never changes, so no order is about it. An order that changes it
/// one day belongs to the rules here: an order with sealed names ends with it.
pub(crate) fn about(state: &TeamState, op: &Op) -> BTreeSet<Whom> {
    let member = |id: &MemberId| Whom::Member(*id);
    let device = |id: &DeviceId| Whom::Device(*id);
    let group = |id: &GroupId| Whom::Group(*id);
    match op {
        Op::Genesis {
            owner, device: new, ..
        } => about_the_first(owner, new),
        Op::DeviceAdd {
            member: whose,
            device: new,
            ..
        }
        | Op::MemberJoin {
            member: whose,
            device: new,
            ..
        } => BTreeSet::from([member(whose), device(new)]),
        Op::DeviceRemove { which, .. } => match which {
            Which::One { device: gone } => {
                let whose = state.device(gone).map(|found| member(&found.member));
                whose.into_iter().chain([device(gone)]).collect()
            }
            Which::AllBut { member: whose, .. } | Which::All { member: whose } => {
                BTreeSet::from([member(whose)])
            }
        },
        Op::DeviceRefuse { device: new, .. } => BTreeSet::from([device(new)]),
        Op::MemberInvite {
            member: new,
            groups,
            ..
        } => groups.iter().map(group).chain([member(new)]).collect(),
        Op::MemberRole {
            member: whose,
            admin_scope,
            ..
        } => {
            let scope = admin_scope.as_ref().map(group);
            scope.into_iter().chain([member(whose)]).collect()
        }
        Op::MemberSuspend { member: whose }
        | Op::MemberResume { member: whose }
        | Op::MemberRemove { member: whose }
        | Op::MemberManaged { member: whose, .. }
        | Op::MemberRekey { member: whose, .. }
        | Op::EscrowOpen { member: whose, .. }
        | Op::PasskeysSet { member: whose, .. }
        | Op::RecoverySet { member: whose, .. } => BTreeSet::from([member(whose)]),
        Op::GroupCreate { group: new, parent } => {
            parent.iter().map(group).chain([group(new)]).collect()
        }
        Op::GroupMember {
            group: of,
            member: whose,
            ..
        }
        | Op::GroupRole {
            group: of,
            member: whose,
            ..
        } => BTreeSet::from([group(of), member(whose)]),
        // Other rules hold below it from then on.
        Op::GroupMove {
            group: moved,
            new_parent,
        } => BTreeSet::from([Whom::Rules, group(moved), group(new_parent)]),
        Op::GroupKind { group: of, .. }
        | Op::GroupRename { group: of }
        | Op::GroupState { group: of, .. }
        | Op::GroupRekey { group: of, .. } => BTreeSet::from([group(of)]),
        Op::PolicySet { scope, .. } => match scope {
            PolicyScope::Account => BTreeSet::from([Whom::Rules]),
            PolicyScope::Group(of) => BTreeSet::from([Whom::Rules, group(of)]),
        },
        Op::EscrowSet { holders, .. } => holders.iter().map(member).chain([Whom::Rules]).collect(),
        Op::AdminQuorumSet { .. } | Op::Delegate { .. } => BTreeSet::from([Whom::Rules]),
        Op::AuditKeySet { .. } => BTreeSet::from([Whom::AuditKey]),
        // What the account has paid for. No right of anybody depends on it.
        Op::Entitlement { .. } => BTreeSet::new(),
        Op::App { name, .. } => BTreeSet::from([Whom::App(name.clone())]),
        // Whoever stops an order speaks about whom that one is about.
        Op::Stop { entry } => match state.waiting.get(&entry.seq) {
            Some(waiting) if waiting.place == *entry => about_waiting(state, waiting),
            Some(_) | None => BTreeSet::from([Whom::Order(entry.seq)]),
        },
        Op::AccountDelete => BTreeSet::from([Whom::Account]),
        Op::OrderCarry { order } => about(state, &order.says().op),
        Op::Rename { who } => BTreeSet::from([Whom::Name(*who)]),
    }
}

/// Whom the first entry of a log is about.
pub(crate) fn about_the_first(owner: &MemberId, device: &DeviceId) -> BTreeSet<Whom> {
    BTreeSet::from([Whom::Member(*owner), Whom::Device(*device), Whom::Rules])
}

/// Whom an order that waits is about, and the order itself.
pub(crate) fn about_waiting(state: &TeamState, waiting: &Waiting) -> BTreeSet<Whom> {
    let mut whom = about(state, &waiting.order);
    whom.insert(Whom::Order(waiting.place.seq));
    whom
}

/// Whom the orders were about that waited in `before` and do not wait in `state` any more.
pub(crate) fn about_the_ended(
    state: &TeamState,
    before: &BTreeMap<ChainSeq, Waiting>,
) -> BTreeSet<Whom> {
    let ended = before
        .values()
        .filter(|waiting| !state.waiting.contains_key(&waiting.place.seq));
    ended
        .flat_map(|waiting| about_waiting(state, waiting))
        .collect()
}

/// What a row of the last day stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// An entry. `order` is the hash of the order in it: its own one, or the one of the order that it carries.
    Entry { order: Hash48 },
    /// The wait of an order was over, and no entry says so. `Row::place` is the entry with that order.
    WaitOver,
}

/// Something that happened in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) place: Place,
    /// The leader's time of the entry, or the end of the wait.
    pub(crate) at: Stamp,
    pub(crate) what: What,
    pub(crate) about: BTreeSet<Whom>,
}

impl Row {
    fn is_entry(&self) -> bool {
        match self.what {
            What::Entry { .. } => true,
            What::WaitOver => false,
        }
    }

    fn is_older_than_a_day(&self, now: Stamp) -> bool {
        self.at.checked_add(A_DAY).is_some_and(|end| end < now)
    }
}

/// What happened in the log on its last day, in this order: the newest entry that is older than a day, and everything after it.
/// There are at most [`MOST_ROWS`] rows, and the oldest ones go first.
///
/// The one older entry is there because an order can name it. Example: the log was quiet since Friday, and Anna signs something
/// on Monday behind the entry of Friday.
///
/// It says no more than the entries say, and it depends on them alone: a row comes with an entry, or with the end of a wait, and
/// both have a time of their own. So a state that is settled every hour has the same rows as one that is settled once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LastDay(VecDeque<Row>);

impl LastDay {
    /// Notes the entry at `place`, and the hash of the order in it.
    pub(crate) fn note_entry(
        &mut self,
        place: Place,
        at: Stamp,
        order: Hash48,
        about: BTreeSet<Whom>,
    ) {
        self.note(Row {
            place,
            at,
            what: What::Entry { order },
            about,
        });
    }

    /// Notes that the order of the entry at `place` does not wait any more, since `at`.
    pub(crate) fn note_wait_over(&mut self, place: Place, at: Stamp, about: BTreeSet<Whom>) {
        self.note(Row {
            place,
            at,
            what: What::WaitOver,
            about,
        });
    }

    fn note(&mut self, row: Row) {
        let now = row.at;
        self.0.push_back(row);
        // The times never fall, so all older ones stand in front.
        let older = self.0.partition_point(|row| row.is_older_than_a_day(now));
        let newest = self.0.range(..older).rposition(Row::is_entry);
        self.0.drain(..newest.unwrap_or(0));
        let too_many = self.0.len().saturating_sub(MOST_ROWS);
        self.0.drain(..too_many);
    }

    pub(crate) fn rows(&self) -> impl ExactSizeIterator<Item = &Row> {
        self.0.iter()
    }

    #[cfg(test)]
    pub(crate) fn newest(&mut self) -> Option<&mut Row> {
        self.0.back_mut()
    }

    /// The entry in which this order stands.
    fn entry_with(&self, hash: &Hash48) -> Option<Place> {
        let found = self.0.iter().find(|row| match &row.what {
            What::Entry { order } => order == hash,
            What::WaitOver => false,
        });
        found.map(|row| row.place)
    }

    /// Whether an entry stands at this place here, and which one.
    fn at(&self, seq: ChainSeq) -> Known {
        let numbered = self.0.iter().enumerate();
        let mut entries = numbered.filter(|(_, row)| row.is_entry()).peekable();
        let oldest = entries.peek().map(|(_, row)| row.place.seq);
        if oldest.is_some_and(|oldest| seq < oldest) {
            return Known::NotAnyMore;
        }
        let found = entries.find(|(_, row)| row.place.seq == seq);
        found.map_or(Known::NotYet, |(at, row)| Known::Here {
            entry: row.place,
            behind: at.saturating_add(1),
        })
    }
}

/// What the last day knows about a place of the log.
enum Known {
    /// This entry stands there, and what happened after it begins with the row `behind`.
    Here { entry: Place, behind: usize },
    /// It is older than everything that is kept.
    NotAnyMore,
    /// The log has not come so far.
    NotYet,
}

/// Whether an order that is not the next entry itself may still count, at the leader's time `now`. `signers` are all whose
/// signatures it has, the first one too:
///
/// 1. It is an order of this log. The entry that it names stands there with this hash, and the storage was not restored since.
///    After a restore everybody signs again, because an entry that was lost with it may have counted already.
/// 2. It was signed at most a day ago, and not more than ten minutes from now ([`crate::MAX_AHEAD`]).
/// 3. Since then no entry, and no end of a wait, was about one of those who signed, about whom the order is about, or about the
///    rules. Example: Bob was suspended at 11:20. Whoever signed at eleven that Bob gets a new laptop did not know that.
/// 4. It has not counted yet.
/// 5. Everything else is asked by [`crate::admit`], as if it were signed at this moment: the rights, how many people, the ends
///    of the rules. Its wait begins now.
///
/// `state` is settled to `now`.
///
/// Whether it has counted is asked first, because the entry with which it did is about the same people.
pub(crate) fn still_counts<'a>(
    state: &TeamState,
    order: &CarriedOrder,
    signers: impl IntoIterator<Item = &'a CosignedBy>,
    now: Stamp,
) -> Result<(), Refusal> {
    let DecodedEntry {
        account,
        seq,
        prev,
        at,
        epoch,
        op,
        ..
    } = order.says();
    if *account != state.account() {
        return Err(Refusal::NotOfThisLog);
    }
    if let Some(entry) = state.last_day.entry_with(&order.hash()) {
        return Err(Refusal::CountedAlready { entry });
    }
    if *epoch != state.tip().epoch() {
        return Err(Refusal::NotOfThisLog);
    }
    let before = seq.get().checked_sub(1).ok_or(Refusal::NotOfThisLog)?;
    let behind = match state.last_day.at(ChainSeq::new(before)) {
        Known::Here { entry, behind } if entry.hash == *prev => behind,
        Known::Here { .. } | Known::NotYet => return Err(Refusal::NotOfThisLog),
        Known::NotAnyMore => return Err(Refusal::OrderTooOld),
    };
    match at.checked_add(A_DAY) {
        Some(end) if end < now => return Err(Refusal::OrderTooOld),
        Some(_) | None => check_signed_time(*at, now)?,
    }
    let mut whom = about(state, op);
    whom.insert(Whom::Rules);
    whom.extend(signers.into_iter().flat_map(|by| signs(state, by)));
    let changed = state.last_day.rows().skip(behind).find(|row| {
        let is_later = match row.what {
            What::Entry { .. } => true,
            What::WaitOver => row.at > *at,
        };
        is_later && !row.about.is_disjoint(&whom)
    });
    match changed {
        Some(row) => Err(Refusal::ChangedSince { entry: row.place }),
        None => Ok(()),
    }
}

/// The person who signed, and the device.
fn signs(state: &TeamState, by: &CosignedBy) -> Vec<Whom> {
    match by {
        CosignedBy::Device { device } => {
            let whose = state.device(device).map(|found| Whom::Member(found.member));
            whose.into_iter().chain([Whom::Device(*device)]).collect()
        }
        CosignedBy::Recovery { member, .. } => vec![Whom::Member(*member)],
    }
}

/// See [`CarriedOrder::signed_first`].
pub(crate) const fn first_signer(signer: &Signer) -> Option<CosignedBy> {
    match signer {
        Signer::Device(device) => Some(CosignedBy::Device { device: *device }),
        Signer::Recovery { member, way } => Some(CosignedBy::Recovery {
            member: *member,
            way: *way,
        }),
        Signer::DelegateKey(_) | Signer::PaymentsKey => None,
    }
}

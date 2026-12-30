//! The next key of a person, and a new set of ways back.

use std::collections::BTreeSet;

use azlin_keys::strong::{
    person::{Older, WrapName},
    recovery::{SetNumber, WayPublic, WaySet},
    KeyBundle,
};
use azlin_seams::{Entropy, Epoch, MemberId};
use azlin_teamlog::{NextMemberKeys, Op, PublicKeys, TeamState, TooLong};
use azlin_wire::{
    values::{List, Setting},
    verbs::{MissingWrap, NewWraps, TeamChange},
};

use super::{
    entry::{Inside, NoEntry, Signed, WithKey},
    own_keys::{public_of, NoKeys},
    person::{all_wrapped, change_of, key_in, older_of, person_in, seal, way_for_log},
};

/// The next key of a person, drawn and not named by the log yet.
pub(super) struct NextKey {
    member: MemberId,
    key: KeyBundle,
    keys: PublicKeys,
    epoch: Epoch,
}

impl NextKey {
    pub(super) fn draw(
        inside: &Inside<'_>,
        member: &MemberId,
        ent: &mut dyn Entropy,
    ) -> Result<NextKey, NoEntry> {
        let key = KeyBundle::generate(ent).map_err(NoKeys::from)?;
        let epoch = inside.log.next_member_key_number(member);
        Ok(NextKey {
            member: *member,
            keys: public_of(&key)?,
            key,
            epoch: epoch.ok_or(NoEntry::Full)?,
        })
    }

    /// The order that names it.
    pub(super) fn order(&self) -> Op {
        Op::MemberRekey {
            member: self.member,
            keys: NextMemberKeys {
                epoch: self.epoch,
                keys: self.keys.clone(),
            },
        }
    }

    /// Signs the orders, one of which is [`NextKey::order`], and seals the key to every device and every way back that the
    /// person has after them. The key before it is sealed to it: what was written until today still opens.
    pub(super) fn change(
        self,
        inside: &WithKey<'_>,
        orders: Vec<Op>,
        ent: &mut dyn Entropy,
    ) -> Result<(TeamChange, KeyBundle), NoEntry> {
        let before = key_in(&inside.log, &self.member)?;
        let older = Older::Held {
            key: inside.person,
            named: &before,
        };
        self.change_behind(older, inside, inside.stored, orders, ent)
    }

    /// The same for a device that says itself whether it has the key before.
    pub(super) fn change_behind(
        self,
        older: Older<'_>,
        inside: &Inside<'_>,
        stored: &BTreeSet<WrapName>,
        orders: Vec<Op>,
        ent: &mut dyn Entropy,
    ) -> Result<(TeamChange, KeyBundle), NoEntry> {
        let signed = inside.sign(orders, ent)?;
        let person = person_in(&signed.after, &self.member, inside.now)?;
        let envelopes = seal(inside, stored, &person, &self.key, older, ent)?;
        let change = change_of(signed.entries, envelopes, &person, Setting::Unset)?;
        Ok((change, self.key))
    }
}

/// Which ways back the person has afterwards.
#[derive(Clone, Copy, Debug)]
pub enum NewWays<'a> {
    /// The ones that she has.
    AsBefore,
    /// These, all of them: a way that is not named here ends. Each has a secret of its own that nobody had before.
    These(&'a [WayPublic]),
}

/// The next key of the person, and new ways back with it if she wants them.
///
/// It is made
/// - when one of her devices signed itself out: that device would have known the next key, so it made none;
/// - when she came back with her paper ([`WayBack`](super::WayBack)) and threw the other devices out;
/// - when somebody else can have the old paper;
/// - when she has lost the key together with all her devices and her paper ([`Renewed::anew`]).
#[derive(Debug)]
pub struct Renewed {
    pub(super) change: TeamChange,
    pub(super) person: KeyBundle,
}

impl Renewed {
    /// # Errors
    ///
    /// This device is not in the account, or the rules of the log do not take the change.
    pub fn make(
        inside: &WithKey<'_>,
        ways: NewWays<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<Renewed, NoEntry> {
        let member = inside.own()?.member;
        let next = NextKey::draw(inside, &member, ent)?;
        let mut orders = Vec::with_capacity(2);
        // The ways come first. Whoever has the old paper has the key of today, so the key that follows the new ways is the
        // one that he does not have.
        if let NewWays::These(ways) = ways {
            orders.push(set_of(&inside.log, &member, ways)?);
        }
        orders.push(next.order());
        let (change, person) = next.change(inside, orders, ent)?;
        Ok(Renewed { change, person })
    }

    #[must_use]
    pub const fn change(&self) -> &TeamChange {
        &self.change
    }

    /// The next key of the person. This device keeps it, beside the one before, until it has read its entries in the log.
    #[must_use]
    pub const fn person(&self) -> &KeyBundle {
        &self.person
    }
}

/// The ways of the person that count, with these in the place of those of their kind.
///
/// Example: Anna makes a new paper. The cards that her brother and her friends have stay good, so the new set names them again: a way that a
/// new set leaves out ends.
///
/// # Errors
///
/// This device is not in the account.
pub fn ways_with(inside: &Inside<'_>, new: &[WayPublic]) -> Result<Vec<WayPublic>, NoEntry> {
    let person = person_in(&inside.log, &inside.own()?.member, inside.now)?;
    let has = person.ways.counts().ways().iter();
    let stays = |way: &&WayPublic| new.iter().all(|new| new.way != way.way);
    Ok(has.filter(stays).chain(new).cloned().collect())
}

/// A new set of ways back, with the key of the person as it is. For somebody who has lost the paper and knows that nobody
/// else found it. How long the set waits before it counts says the log: a device alone can be a stolen one. When it
/// counts, the next key of the person is due ([`Renewed`] with [`NewWays::AsBefore`]).
///
/// # Errors
///
/// This device is not in the account, or the rules of the log do not take the set.
pub fn new_ways(
    inside: &WithKey<'_>,
    ways: &[WayPublic],
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let member = inside.own()?.member;
    let signed = inside.sign(vec![set_of(&inside.log, &member, ways)?], ent)?;
    with_her_key(inside, signed, ent)
}

/// These entries, and beside them the key of the person as it is, for every device and every way that she has after them.
pub(super) fn with_her_key(
    inside: &WithKey<'_>,
    signed: Signed,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let person = person_in(&signed.after, &inside.own()?.member, inside.now)?;
    let older = older_of(&person);
    let envelopes = seal(inside, inside.stored, &person, inside.person, older, ent)?;
    change_of(signed.entries, envelopes, &person, Setting::Unset)
}

/// The envelopes that the servers miss (`Client::missing_keys` for the key of the person that counts now). Every device
/// asks for them after it has read the log. `None`: nobody whom the log names is without one.
///
/// Example: a second owner lets Anna's new laptop in, and the laptop has to wait for a day. The next morning Anna opens
/// her phone, and the phone gives the laptop her key.
///
/// The list is the word of the servers, and the log decides: the key goes to no device that does not count.
///
/// # Errors
///
/// This device is not in the account.
pub fn missing_wraps(
    inside: &WithKey<'_>,
    missing: &[MissingWrap],
    ent: &mut dyn Entropy,
) -> Result<Option<NewWraps>, NoEntry> {
    let member = inside.own()?.member;
    let person = person_in(&inside.log, &member, inside.now)?;
    let older = older_of(&person);
    let envelopes = seal(inside, inside.stored, &person, inside.person, older, ent)?;
    let mut keys = all_wrapped(envelopes, &person)?;
    keys.retain(|key| {
        missing.contains(&MissingWrap {
            kind: key.kind,
            recipient: key.recipient,
        })
    });
    if keys.is_empty() {
        return Ok(None);
    }
    let keys = List::new(keys).ok_or(TooLong)?;
    let damaged = List::new(Vec::new()).ok_or(TooLong)?;
    Ok(Some(NewWraps { keys, damaged }))
}

/// The order with these ways. Its number follows the one of the set that counts. One that waits does not matter: this set
/// takes its place, or the rules of the log refuse this one.
pub(super) fn set_of(
    log: &TeamState,
    member: &MemberId,
    ways: &[WayPublic],
) -> Result<Op, NoEntry> {
    let counts = log.member(member).ok_or(NoEntry::NotIn)?.recovery.as_ref();
    let number = match counts {
        Some(set) => set.number.next().ok_or(NoEntry::Full)?,
        None => Epoch::FIRST,
    };
    // Two papers in one set, or one key for two ways, would leave the person with a way that opens nothing.
    let ways = WaySet::new(SetNumber(number.get()), ways.to_vec()).map_err(NoKeys::from)?;
    let ways = ways.ways().iter().map(way_for_log);
    Ok(Op::RecoverySet {
        member: *member,
        number,
        ways: ways.collect::<Result<_, NoKeys>>()?,
    })
}

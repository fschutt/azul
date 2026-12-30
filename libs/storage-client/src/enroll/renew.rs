//! The next key of a person, and a new set of ways back.

use azlin_keys::{
    member::KeyBundle,
    strong::{
        person::Older,
        recovery::{SetNumber, WayPublic, WaySet},
    },
};
use azlin_seams::{Entropy, Epoch, MemberId};
use azlin_teamlog::{NextMemberKeys, Op, PublicKeys, TeamState};
use azlin_wire::{values::Setting, verbs::TeamChange};

use super::{
    entry::{Inside, NoEntry},
    own_keys::{public_of, NoKeys},
    person::{change_of, key_in, person_in, seal, way_for_log},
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
        inside: &Inside<'_>,
        orders: Vec<Op>,
        ent: &mut dyn Entropy,
    ) -> Result<(TeamChange, KeyBundle), NoEntry> {
        let before = key_in(inside.log, &self.member)?;
        let signed = inside.sign(orders, ent)?;
        let person = person_in(&signed.after, &self.member, inside.now)?;
        let older = Older::Held {
            key: inside.person,
            named: &before,
        };
        let envelopes = seal(inside, &person, &self.key, older, ent)?;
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
/// - when somebody else can have the old paper.
#[derive(Debug)]
pub struct Renewed {
    change: TeamChange,
    person: KeyBundle,
}

impl Renewed {
    /// # Errors
    ///
    /// This device is not in the account, or the rules of the log do not take the change.
    pub fn make(
        inside: &Inside<'_>,
        ways: NewWays<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<Renewed, NoEntry> {
        let member = inside.own()?.member;
        let next = NextKey::draw(inside, &member, ent)?;
        let mut orders = Vec::with_capacity(2);
        // The ways come first. Whoever has the old paper has the key of today, so the key that follows the new ways is the
        // one that he does not have.
        if let NewWays::These(ways) = ways {
            orders.push(set_of(inside.log, &member, ways)?);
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

/// A new set of ways back, with the key of the person as it is. For somebody who has lost the paper and knows that nobody
/// else found it. How long the set waits before it counts says the log: a device alone can be a stolen one. When it
/// counts, the next key of the person is due ([`Renewed`] with [`NewWays::AsBefore`]).
///
/// # Errors
///
/// This device is not in the account, or the rules of the log do not take the set.
pub fn new_ways(
    inside: &Inside<'_>,
    ways: &[WayPublic],
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let member = inside.own()?.member;
    let signed = inside.sign(vec![set_of(inside.log, &member, ways)?], ent)?;
    let person = person_in(&signed.after, &member, inside.now)?;
    let older = if person.key.epoch == Epoch::FIRST {
        Older::First
    } else {
        // The link to the key before it exists already.
        Older::NotHeld
    };
    let envelopes = seal(inside, &person, inside.person, older, ent)?;
    change_of(signed.entries, envelopes, &person, Setting::Unset)
}

/// The order with these ways. Its number follows the one of the set that counts. One that waits does not matter: this set
/// takes its place, or the rules of the log refuse this one.
fn set_of(log: &TeamState, member: &MemberId, ways: &[WayPublic]) -> Result<Op, NoEntry> {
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

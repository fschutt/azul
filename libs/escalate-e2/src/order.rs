//! The rule of the ways back, as the plan says it: one order, and the higher one wins, always.
//!
//! | | who | brings a new device in |
//! |---|---|---|
//! | 1 | a second owner; for somebody who is no owner also an admin | at once with a passkey, else after 24 hours |
//! | 2 | the code on the paper | after 48 hours |
//! | 3 | two contacts together | after 14 days |
//! | 4 | a device of the person | at once |
//!
//! This file knows the plan and no code of the team log. The tests compare the two: when somebody changes a
//! wait or the order in one of them, the tests are red until he has changed the other one as well, and says why.

use azlin_seams::Span;

/// Who acts for the person, the highest first. A smaller value stands higher.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Row {
    /// A second owner, or an admin for somebody who is no owner.
    Above,
    /// The code on the paper.
    Paper,
    /// Two of the contacts.
    Contacts,
    /// A device of the person.
    OwnDevice,
}

impl Row {
    /// All of them, the highest first.
    pub const ALL: [Row; 4] = [Row::Above, Row::Paper, Row::Contacts, Row::OwnDevice];
}

/// Whether a person stood behind the signature of row 1. A program on an admin's computer signs too, but it
/// has no finger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Passkey {
    /// A passkey of the signed list said yes.
    With,
    /// None did.
    Without,
}

/// When an order counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Counts {
    /// With its entry.
    AtOnce,
    /// This long after its entry, if nobody who may stops it.
    After(Span),
    /// Never: the entry is refused.
    Never,
}

/// Row 1 without a passkey.
pub const WITHOUT_PASSKEY: Span = Span::hours(24);
/// The code on the paper.
pub const PAPER: Span = Span::hours(48);
/// Two contacts.
pub const CONTACTS: Span = Span::days(14);
/// A new set of ways that one device makes alone.
pub const DEVICE_ALONE: Span = Span::days(30);
/// The time in the role after which an owner or an admin counts for row 1.
pub const IN_THE_ROLE: Span = Span::days(7);
/// How long somebody has to say no before he is an owner no more.
pub const OWNER_SAYS_NO: Span = Span::hours(48);
/// How long the paper or the contacts sign nothing but a stop, after somebody who stands higher has stopped what they
/// had begun.
pub const BARRED: Span = Span::days(30);

/// When a new device counts that this row brings in.
#[must_use]
pub const fn new_device(by: Row, passkey: Passkey) -> Counts {
    match (by, passkey) {
        (Row::Above, Passkey::With) | (Row::OwnDevice, _) => Counts::AtOnce,
        (Row::Above, Passkey::Without) => Counts::After(WITHOUT_PASSKEY),
        (Row::Paper, _) => Counts::After(PAPER),
        (Row::Contacts, _) => Counts::After(CONTACTS),
    }
}

/// Who signs a new set of ways beside the device of the person. The device always signs: only it has the key
/// of the person, and a set without that key opens an empty room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Beside {
    /// Nobody.
    Nobody,
    /// This row.
    Helper(Row, Passkey),
}

/// When a new set of ways counts. This is for a set that takes the place of another one. The first set of a
/// person counts at once.
#[must_use]
pub const fn new_set(beside: Beside) -> Counts {
    match beside {
        Beside::Nobody | Beside::Helper(Row::OwnDevice, _) => Counts::After(DEVICE_ALONE),
        Beside::Helper(row, passkey) => new_device(row, passkey),
    }
}

/// What a second yes does to a device that waits already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondYes {
    /// The device is in.
    AtOnce,
    /// The device waits less than before, this long from the second yes on.
    Sooner(Span),
    /// The second yes is refused, and the first one goes on.
    Refused,
}

/// What happens when `begun` has brought in a device that waits, and `by` says yes to the same device.
///
/// The second yes has to come from somebody who stands higher, and the device has to be in sooner with it. Row 1
/// without a passkey stands below everybody here, as it does for a `stop`. *Examples:*
///
/// - Anna's paper brings in her laptop, in 48 hours. Two admins without a passkey say yes too, and that would be 24
///   hours. But what nobody was seen behind, each device of hers can stop, also the phone that the thief has.
/// - The thief says yes himself, with the phone and its PIN, and the laptop would be in at once. Then it would be a
///   laptop that the phone let in, and a second later the phone would throw it out.
#[must_use]
pub const fn second_yes(begun: Row, by: Row, passkey: Passkey) -> SecondYes {
    match (begun, by, passkey) {
        (_, Row::Above, Passkey::With) | (Row::Above | Row::OwnDevice, Row::OwnDevice, _) => {
            SecondYes::AtOnce
        }
        (Row::Contacts, Row::Paper, _) => SecondYes::Sooner(PAPER),
        (_, Row::Above, Passkey::Without)
        | (Row::Above | Row::Paper | Row::OwnDevice, Row::Paper, _)
        | (_, Row::Contacts, _)
        | (Row::Paper | Row::Contacts, Row::OwnDevice, _) => SecondYes::Refused,
    }
}

/// Whether `stopper` ends what `begun` has begun, while it waits.
///
/// Whoever stands higher does, and nobody else. Row 1 has nobody above it. It waits only when no person was
/// behind the signature, and the notice of that goes to every device of the person and to all admins, so that
/// one of them can say no: there every row ends it.
#[must_use]
pub const fn stops(stopper: Row, begun: Row) -> bool {
    match begun {
        Row::Above => true,
        Row::Paper => matches!(stopper, Row::Above),
        Row::Contacts => matches!(stopper, Row::Above | Row::Paper),
        Row::OwnDevice => matches!(stopper, Row::Above | Row::Paper | Row::Contacts),
    }
}

/// How many people of row 1 it takes to stop what `begun` has begun. What waits because no person was behind the
/// signature, one of them ends. Everything else takes as many as letting somebody in does. *Example:* the rule
/// says 2. If Dora alone could stop Anna's paper, she could keep her out for ever.
#[must_use]
pub const fn needed_to_stop(begun: Row, rule: u8, standing_above: u8) -> u8 {
    match begun {
        Row::Above => 1,
        Row::Paper | Row::Contacts | Row::OwnDevice => needed(rule, standing_above),
    }
}

/// How many people of row 1 have to sign: what the rule of the account asks for, but never more than there are.
/// *Example:* the rule says 2, and the only other admin than the one it is about is Emil. Then Emil is enough, or
/// nobody could ever help.
#[must_use]
pub const fn needed(rule: u8, standing_above: u8) -> u8 {
    if rule < standing_above {
        rule
    } else {
        standing_above
    }
}

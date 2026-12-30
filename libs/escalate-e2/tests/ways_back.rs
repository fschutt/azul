//! What is lost, and what is left: one test for each pair.
//!
//! Every test plays the whole story. The lost laptop is thrown out. Somebody asks for the new one, and all who
//! have to hear of it do. One second before the time is over it does not count, and at the time it does. Then
//! Anna goes on: she makes a new key and a new paper, and what the old paper signs counts no more.
//!
//! The times stand here as numbers. `order.rs` has them too, and the last tests hold the two against each
//! other and look for a pair that somebody forgot.

use std::collections::BTreeSet;

use azlin_escalate_e2::account::{add, is_told, remove_one, waits_until, Account, Draft};
use azlin_escalate_e2::order::{self, Beside, Counts, Passkey, Row};
use azlin_escalate_e2::people::{read_cards, Device, OpenWay, Signs};
use azlin_escalate_e2::world::{new_set, next_key, team, AnnaIs, Has, NewSet, People};
use azlin_escalate_e2::Fault;
use azlin_seams::Span;
use azlin_teamlog::{Op, OpName, Refusal, Subject};

/// What Anna has lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Lost {
    /// The one laptop that she had.
    OnlyLaptop,
    /// The laptop. The phone is still there.
    OneOfTwoDevices,
    /// The paper, and no device.
    Paper,
    /// The cards: her contacts have moved away, or she does not trust them any more.
    Cards,
    /// The laptop, with the paper in the same bag.
    LaptopAndPaper,
    /// Laptop, phone and paper, and everything that is not named as left.
    Everything,
}

impl Lost {
    const ALL: [Lost; 6] = [
        Lost::OnlyLaptop,
        Lost::OneOfTwoDevices,
        Lost::Paper,
        Lost::Cards,
        Lost::LaptopAndPaper,
        Lost::Everything,
    ];

    /// What Anna wants to have.
    fn wants(self) -> Wants {
        match self {
            Lost::Paper | Lost::Cards => Wants::ASet,
            Lost::OnlyLaptop | Lost::OneOfTwoDevices | Lost::LaptopAndPaper | Lost::Everything => {
                Wants::ALaptop
            }
        }
    }

    fn had(self) -> Has {
        match self {
            Lost::OneOfTwoDevices | Lost::Everything => Has::LaptopAndPhone,
            Lost::OnlyLaptop | Lost::Paper | Lost::Cards | Lost::LaptopAndPaper => Has::OnlyALaptop,
        }
    }
}

/// What Anna asks for in a story.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wants {
    /// A new laptop in the account.
    ALaptop,
    /// A new paper and new cards. The laptop that she has signs them.
    ASet,
}

/// What is left to her.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Left {
    /// A device: the phone, or for a lost paper the laptop.
    OwnDevice,
    /// The paper.
    Paper,
    /// Two of the three cards.
    TwoContacts,
    /// One card.
    OneContact,
    /// Bob, the other owner, with his finger on the passkey.
    SecondOwner,
    /// Bob, or a program on his computer: no finger.
    SecondOwnerWithoutPasskey,
    /// Dora and Emil, the two admins that the rule asks for, each with a finger. Anna works there.
    TwoAdmins,
    /// Dora and Emil, and Emil without a finger.
    TwoAdminsOneWithoutPasskey,
    /// Dora alone. The rule asks for two, and three could help.
    OneAdminOfTwo,
    /// Dora and Emil, and Anna is the only owner.
    AdminsOfAnOwner,
    /// Nobody, and no paper.
    Nobody,
}

impl Left {
    const ALL: [Left; 11] = [
        Left::OwnDevice,
        Left::Paper,
        Left::TwoContacts,
        Left::OneContact,
        Left::SecondOwner,
        Left::SecondOwnerWithoutPasskey,
        Left::TwoAdmins,
        Left::TwoAdminsOneWithoutPasskey,
        Left::OneAdminOfTwo,
        Left::AdminsOfAnOwner,
        Left::Nobody,
    ];

    fn anna_is(self) -> AnnaIs {
        match self {
            Left::OwnDevice | Left::Paper | Left::TwoContacts | Left::OneContact | Left::Nobody => {
                AnnaIs::Alone
            }
            Left::SecondOwner | Left::SecondOwnerWithoutPasskey => AnnaIs::OneOfTwoOwners,
            Left::TwoAdmins | Left::TwoAdminsOneWithoutPasskey | Left::OneAdminOfTwo => {
                AnnaIs::Colleague
            }
            Left::AdminsOfAnOwner => AnnaIs::OwnerWithAdmins,
        }
    }

    /// The row of the order, or `None` when what is left stands nowhere in it.
    fn row(self) -> Option<(Row, Passkey)> {
        match self {
            Left::OwnDevice => Some((Row::OwnDevice, Passkey::With)),
            Left::Paper => Some((Row::Paper, Passkey::Without)),
            Left::TwoContacts => Some((Row::Contacts, Passkey::Without)),
            Left::SecondOwner | Left::TwoAdmins => Some((Row::Above, Passkey::With)),
            Left::SecondOwnerWithoutPasskey | Left::TwoAdminsOneWithoutPasskey => {
                Some((Row::Above, Passkey::Without))
            }
            Left::OneContact | Left::OneAdminOfTwo | Left::AdminsOfAnOwner | Left::Nobody => None,
        }
    }

    /// The refusal that the log has to give, for those who are not enough. Any other one would say that the
    /// test asked something wrong.
    fn is_the_reason(self, why: &Refusal) -> bool {
        match self {
            // The new laptop signs for itself, and the log knows no such device.
            Left::OneContact | Left::Nobody => matches!(why, Refusal::SignerUnknown),
            Left::OneAdminOfTwo => matches!(why, Refusal::QuorumShort { have: 1, need: 2 }),
            Left::AdminsOfAnOwner => matches!(
                why,
                Refusal::RoleMaySignNo {
                    op: OpName::DeviceAdd,
                    ..
                }
            ),
            Left::OwnDevice
            | Left::Paper
            | Left::TwoContacts
            | Left::SecondOwner
            | Left::SecondOwnerWithoutPasskey
            | Left::TwoAdmins
            | Left::TwoAdminsOneWithoutPasskey => false,
        }
    }
}

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;

const NOW: Counts = Counts::AtOnce;
const NEVER: Counts = Counts::Never;

const fn after(seconds: u64) -> Counts {
    Counts::After(Span::secs(seconds))
}

macro_rules! pairs {
    ($($(#[$doc:meta])* $name:ident: $lost:ident, $left:ident => $when:expr;)+) => {
        /// Every pair that has a test, and when the new laptop or the new paper counts.
        const PAIRS: &[(Lost, Left, Counts)] = &[$((Lost::$lost, Left::$left, $when),)+];

        $(
            $(#[$doc])*
            #[test]
            fn $name() -> Result<(), Fault> {
                play(Lost::$lost, Left::$left, $when)
            }
        )+
    };
}

pairs! {
    the_only_laptop_burns_and_the_paper_is_left: OnlyLaptop, Paper => after(48 * HOUR);
    the_only_laptop_burns_and_two_contacts_are_left: OnlyLaptop, TwoContacts => after(14 * DAY);
    the_only_laptop_burns_and_one_contact_is_left: OnlyLaptop, OneContact => NEVER;
    the_only_laptop_burns_and_a_second_owner_helps: OnlyLaptop, SecondOwner => NOW;
    the_only_laptop_burns_and_the_second_owner_has_no_passkey:
        OnlyLaptop, SecondOwnerWithoutPasskey => after(24 * HOUR);
    the_only_laptop_burns_and_two_admins_help: OnlyLaptop, TwoAdmins => NOW;
    the_only_laptop_burns_and_one_of_the_two_admins_has_no_passkey:
        OnlyLaptop, TwoAdminsOneWithoutPasskey => after(24 * HOUR);
    the_only_laptop_burns_and_one_admin_of_two_is_not_enough: OnlyLaptop, OneAdminOfTwo => NEVER;
    /// An admin does not stand above an owner. Else the first admin takes the company with him.
    the_laptop_of_the_only_owner_burns_and_admins_cannot_help: OnlyLaptop, AdminsOfAnOwner => NEVER;
    the_only_laptop_burns_and_nobody_is_left: OnlyLaptop, Nobody => NEVER;

    the_laptop_is_stolen_and_the_phone_is_left: OneOfTwoDevices, OwnDevice => NOW;

    the_paper_is_lost_and_the_laptop_is_left: Paper, OwnDevice => after(30 * DAY);
    the_paper_is_lost_and_two_contacts_sign_along: Paper, TwoContacts => after(14 * DAY);
    /// One card is no way. The laptop makes the new set alone, and that takes its time.
    the_paper_is_lost_and_one_contact_is_left: Paper, OneContact => after(30 * DAY);
    the_paper_is_lost_and_a_second_owner_signs_along: Paper, SecondOwner => NOW;
    the_paper_is_lost_and_the_second_owner_has_no_passkey:
        Paper, SecondOwnerWithoutPasskey => after(24 * HOUR);
    the_paper_is_lost_and_two_admins_sign_along: Paper, TwoAdmins => NOW;
    the_paper_is_lost_and_one_of_the_two_admins_has_no_passkey:
        Paper, TwoAdminsOneWithoutPasskey => after(24 * HOUR);
    the_paper_is_lost_and_nobody_is_left: Paper, Nobody => after(30 * DAY);

    the_contacts_are_gone_and_the_paper_signs_along: Cards, Paper => after(48 * HOUR);
    the_contacts_are_gone_and_the_laptop_is_left: Cards, OwnDevice => after(30 * DAY);
    the_contacts_are_gone_and_a_second_owner_signs_along: Cards, SecondOwner => NOW;

    laptop_and_paper_are_lost_and_two_contacts_are_left: LaptopAndPaper, TwoContacts => after(14 * DAY);
    laptop_and_paper_are_lost_and_one_contact_is_left: LaptopAndPaper, OneContact => NEVER;
    laptop_and_paper_are_lost_and_a_second_owner_helps: LaptopAndPaper, SecondOwner => NOW;
    laptop_and_paper_are_lost_and_two_admins_help: LaptopAndPaper, TwoAdmins => NOW;
    laptop_and_paper_are_lost_and_one_admin_of_two_is_not_enough:
        LaptopAndPaper, OneAdminOfTwo => NEVER;
    laptop_and_paper_are_lost_and_nobody_is_left: LaptopAndPaper, Nobody => NEVER;

    everything_is_lost_but_two_friends: Everything, TwoContacts => after(14 * DAY);
    everything_is_lost_but_one_friend: Everything, OneContact => NEVER;
    everything_is_lost_and_a_second_owner_helps: Everything, SecondOwner => NOW;
    everything_is_lost_and_the_second_owner_has_no_passkey:
        Everything, SecondOwnerWithoutPasskey => after(24 * HOUR);
    everything_is_lost_and_two_admins_help: Everything, TwoAdmins => NOW;
    everything_is_lost_and_admins_cannot_help_an_owner: Everything, AdminsOfAnOwner => NEVER;
    everything_is_lost_and_nobody_is_left: Everything, Nobody => NEVER;
}

/// Why a pair has no test. `None`: it has to have one.
fn is_no_case(lost: Lost, left: Left) -> Option<&'static str> {
    let same = "it is lost and left at the same time";
    let as_before = "the same signatures as without the other loss";
    match (lost, left) {
        (Lost::OnlyLaptop | Lost::LaptopAndPaper | Lost::Everything, Left::OwnDevice)
        | (Lost::Paper | Lost::LaptopAndPaper | Lost::Everything, Left::Paper)
        | (Lost::Cards, Left::TwoContacts) => Some(same),
        // The phone does it alone, so nobody else is asked. Without the phone it is `OnlyLaptop`.
        (
            Lost::OneOfTwoDevices,
            Left::Paper
            | Left::TwoContacts
            | Left::OneContact
            | Left::SecondOwner
            | Left::SecondOwnerWithoutPasskey
            | Left::TwoAdmins
            | Left::TwoAdminsOneWithoutPasskey
            | Left::OneAdminOfTwo
            | Left::AdminsOfAnOwner
            | Left::Nobody,
        ) => Some("the phone is left, and it needs nobody"),
        (
            Lost::Cards,
            Left::OneContact
            | Left::SecondOwnerWithoutPasskey
            | Left::TwoAdmins
            | Left::TwoAdminsOneWithoutPasskey
            | Left::Nobody,
        )
        | (
            Lost::LaptopAndPaper,
            Left::SecondOwnerWithoutPasskey
            | Left::TwoAdminsOneWithoutPasskey
            | Left::AdminsOfAnOwner,
        )
        | (Lost::Everything, Left::TwoAdminsOneWithoutPasskey | Left::OneAdminOfTwo) => {
            Some(as_before)
        }
        // A set that somebody signs along who is not enough: `not_a_way_in.rs` has these.
        (Lost::Paper | Lost::Cards, Left::OneAdminOfTwo | Left::AdminsOfAnOwner) => {
            Some("not_a_way_in.rs has it")
        }
        (Lost::OnlyLaptop, _)
        | (Lost::OneOfTwoDevices, Left::OwnDevice)
        | (Lost::Paper, _)
        | (Lost::Cards, Left::OwnDevice | Left::Paper | Left::SecondOwner)
        | (
            Lost::LaptopAndPaper,
            Left::TwoContacts
            | Left::OneContact
            | Left::SecondOwner
            | Left::TwoAdmins
            | Left::OneAdminOfTwo
            | Left::Nobody,
        )
        | (
            Lost::Everything,
            Left::TwoContacts
            | Left::OneContact
            | Left::SecondOwner
            | Left::SecondOwnerWithoutPasskey
            | Left::TwoAdmins
            | Left::AdminsOfAnOwner
            | Left::Nobody,
        ) => None,
    }
}

#[test]
fn no_pair_is_forgotten_and_none_has_two_tests() {
    let mut seen = BTreeSet::new();
    for (lost, left, _) in PAIRS {
        assert!(seen.insert((*lost, *left)), "{lost:?} and {left:?} twice");
        assert_eq!(is_no_case(*lost, *left), None, "{lost:?} and {left:?}");
    }
    for lost in Lost::ALL {
        for left in Left::ALL {
            let has_a_test = seen.contains(&(lost, left));
            let has_a_reason = is_no_case(lost, left).is_some();
            assert!(
                has_a_test || has_a_reason,
                "nobody tests {lost:?} and {left:?}"
            );
        }
    }
}

#[test]
fn the_times_of_the_pairs_are_the_times_of_the_order() {
    for (lost, left, when) in PAIRS {
        let says = match (lost.wants(), left.row()) {
            (Wants::ALaptop, Some((row, passkey))) => order::new_device(row, passkey),
            (Wants::ALaptop, None) => Counts::Never,
            (Wants::ASet, Some((row, passkey))) => order::new_set(Beside::Helper(row, passkey)),
            (Wants::ASet, None) => order::new_set(Beside::Nobody),
        };
        assert_eq!(*when, says, "{lost:?} and {left:?}");
    }
}

/// Plays the story of a pair to its end.
fn play(lost: Lost, left: Left, when: Counts) -> Result<(), Fault> {
    let number = 100 * (lost as u64) + left as u64;
    let (mut account, people) = team(left.anna_is(), lost.had(), number)?;
    let way = way_of(&people, left)?;
    match lost.wants() {
        Wants::ALaptop => a_new_laptop(&mut account, &people, left, way.as_ref(), when)?,
        Wants::ASet => a_new_paper(&mut account, &people, left, way.as_ref(), when)?,
    }
    account.a_sleeper_reads_the_same()
}

/// Opens the way that is left. One card opens none, and the same card twice is one card.
fn way_of(people: &People, left: Left) -> Result<Option<OpenWay>, Fault> {
    match left {
        Left::Paper => Ok(Some(people.anna.paper.typed()?)),
        Left::TwoContacts => Ok(Some(people.anna.two_cards()?)),
        Left::OneContact => {
            for card in &people.anna.cards {
                if read_cards(&[card]).is_ok() || read_cards(&[card, card]).is_ok() {
                    return Err(Fault::new("one card opens the way of two contacts"));
                }
            }
            Ok(None)
        }
        Left::OwnDevice
        | Left::SecondOwner
        | Left::SecondOwnerWithoutPasskey
        | Left::TwoAdmins
        | Left::TwoAdminsOneWithoutPasskey
        | Left::OneAdminOfTwo
        | Left::AdminsOfAnOwner
        | Left::Nobody => Ok(None),
    }
}

/// An order with the signatures of those who are left. `first` signs it, or else the first of them does.
/// `None`: nobody is there who signs.
fn helped<'a>(
    people: &'a People,
    left: Left,
    way: Option<&'a OpenWay>,
    order: Op,
    first: Option<&'a Device>,
) -> Result<Option<Draft<'a>>, Fault> {
    let mut hands: Vec<&'a dyn Signs> = Vec::new();
    let mut fingers = Vec::new();
    if let Some(device) = first {
        hands.push(device);
        fingers.push(&people.anna.passkey);
    }
    match left {
        Left::OwnDevice => {
            if first.is_none() {
                hands.push(people.phone()?);
                fingers.push(&people.anna.passkey);
            }
        }
        Left::Paper | Left::TwoContacts => {
            hands.push(way.ok_or_else(|| Fault::new("the way was not opened"))?);
        }
        Left::OneContact | Left::Nobody => {}
        Left::SecondOwner => {
            hands.push(&people.other(0)?.device);
            fingers.push(&people.other(0)?.passkey);
        }
        Left::SecondOwnerWithoutPasskey => hands.push(&people.other(0)?.device),
        Left::OneAdminOfTwo => {
            hands.push(&people.other(1)?.device);
            fingers.push(&people.other(1)?.passkey);
        }
        Left::TwoAdmins => {
            for admin in [people.other(1)?, people.other(2)?] {
                hands.push(&admin.device);
                fingers.push(&admin.passkey);
            }
        }
        Left::TwoAdminsOneWithoutPasskey => {
            hands.push(&people.other(1)?.device);
            hands.push(&people.other(2)?.device);
            fingers.push(&people.other(1)?.passkey);
        }
        Left::AdminsOfAnOwner => {
            for admin in [people.other(0)?, people.other(1)?] {
                hands.push(&admin.device);
                fingers.push(&admin.passkey);
            }
        }
    }
    let mut hands = hands.into_iter();
    let Some(signer) = hands.next() else {
        return Ok(None);
    };
    let draft = hands.fold(Draft::new(signer, order), Draft::with);
    Ok(Some(fingers.into_iter().fold(draft, Draft::seen_by)))
}

/// The story of a lost laptop.
fn a_new_laptop(
    account: &mut Account,
    people: &People,
    left: Left,
    way: Option<&OpenWay>,
    when: Counts,
) -> Result<(), Fault> {
    let anna = people.anna.id;
    let new = Device::draw(anna, account.dice())?;
    if when == Counts::Never {
        let draft = helped(people, left, way, add(&new), None)?
            .unwrap_or_else(|| Draft::new(&new, add(&new)));
        let why = account.refuses("a new laptop, and nobody could let it in", draft)?;
        if !left.is_the_reason(&why) {
            return Err(Fault(format!("refused for another reason: {why:?}")));
        }
        account.passes(Span::days(60))?;
        return if account.works(&new)? {
            Err(Fault::new("a laptop that was refused is in after 60 days"))
        } else {
            Ok(())
        };
    }

    // The lost devices first. That counts at once for everybody who stands in the order.
    let lost: Vec<&Device> = match left {
        Left::OwnDevice => vec![&people.anna.device],
        Left::Paper
        | Left::TwoContacts
        | Left::OneContact
        | Left::SecondOwner
        | Left::SecondOwnerWithoutPasskey
        | Left::TwoAdmins
        | Left::TwoAdminsOneWithoutPasskey
        | Left::OneAdminOfTwo
        | Left::AdminsOfAnOwner
        | Left::Nobody => people.devices_of_anna(),
    };
    for device in &lost {
        if !account.works(device)? {
            return Err(Fault::new("the lost laptop was out before the story began"));
        }
        let draft = helped(people, left, way, remove_one(device.id), None)?
            .ok_or_else(|| Fault::new("nobody signs"))?;
        let sent = account.takes("the lost laptop goes", draft)?;
        is_told(&sent, OpName::DeviceRemove, &Subject::Device(device.id))?;
        if account.works(device)? {
            return Err(Fault::new(
                "the lost laptop is out, and what it signs still counts",
            ));
        }
    }

    let draft =
        helped(people, left, way, add(&new), None)?.ok_or_else(|| Fault::new("nobody signs"))?;
    let sent = account.takes("the new laptop", draft)?;
    is_told(&sent, OpName::DeviceAdd, &Subject::Device(new.id))?;
    if let Counts::After(wait) = when {
        waits_until(account, &sent, OpName::DeviceAdd, wait)?;
        account.passes(a_second_less(wait)?)?;
        if account.works(&new)? {
            return Err(Fault::new(
                "the new laptop signs one second before its time",
            ));
        }
        account.passes(Span::secs(1))?;
    }
    if !account.works(&new)? {
        return Err(Fault::new(
            "the time is over, and what the new laptop signs does not count",
        ));
    }
    if account.state().waiting().next().is_some() {
        return Err(Fault::new(
            "something still waits after the new laptop is in",
        ));
    }
    match left {
        // Her phone let it in, and a phone can be a thief's. So a new paper takes the time that it takes for
        // every device that is alone.
        Left::OwnDevice => {
            let set = new_set(account, anna)?;
            let sent = account.takes("a new paper", Draft::new(&new, set.order))?;
            waits_until(account, &sent, OpName::RecoverySet, Span::days(30))
        }
        Left::Paper
        | Left::TwoContacts
        | Left::OneContact
        | Left::SecondOwner
        | Left::SecondOwnerWithoutPasskey
        | Left::TwoAdmins
        | Left::TwoAdminsOneWithoutPasskey
        | Left::OneAdminOfTwo
        | Left::AdminsOfAnOwner
        | Left::Nobody => goes_on(account, people, &new),
    }
}

/// The new laptop makes a new key and a new paper. It has had its wait, so both count at once.
fn goes_on(account: &mut Account, people: &People, new: &Device) -> Result<(), Fault> {
    let key = next_key(account, people.anna.id)?;
    account.takes("a new key for Anna", Draft::new(new, key))?;
    let set = new_set(account, people.anna.id)?;
    let order = set.order.clone();
    let sent = account.takes("the new paper", Draft::new(new, order))?;
    is_told(&sent, OpName::RecoverySet, &Subject::Member(people.anna.id))?;
    only_the_new_one_counts(account, people, &set, new)?;

    // That was the one that is free. The next one of this laptop is like every other one.
    let another = new_set(account, people.anna.id)?;
    let sent = account.takes("another paper", Draft::new(new, another.order))?;
    waits_until(account, &sent, OpName::RecoverySet, Span::days(30))?;
    only_the_new_one_counts(account, people, &set, new)
}

/// The story of a lost paper, or of contacts who are gone.
fn a_new_paper(
    account: &mut Account,
    people: &People,
    left: Left,
    way: Option<&OpenWay>,
    when: Counts,
) -> Result<(), Fault> {
    let laptop = &people.anna.device;
    let set = new_set(account, people.anna.id)?;
    let draft = helped(people, left, way, set.order.clone(), Some(laptop))?
        .ok_or_else(|| Fault::new("nobody signs"))?;
    let sent = account.takes("a new paper", draft)?;
    is_told(&sent, OpName::RecoverySet, &Subject::Member(people.anna.id))?;
    match when {
        Counts::AtOnce => {}
        Counts::After(wait) => {
            waits_until(account, &sent, OpName::RecoverySet, wait)?;
            account.passes(a_second_less(wait)?)?;
            // Until then the old ones go on. So whoever lost only the paper loses little by the long wait:
            // the contacts still open the account.
            if !account.way_counts(&people.anna.paper.typed()?, laptop)?
                || !account.way_counts(&people.anna.two_cards()?, laptop)?
            {
                return Err(Fault::new("the old paper ended before the new one began"));
            }
            if account.way_counts(&set.paper.typed()?, laptop)? {
                return Err(Fault::new(
                    "the new paper counts one second before its time",
                ));
            }
            account.passes(Span::secs(1))?;
        }
        Counts::Never => {
            return Err(Fault::new(
                "a set of ways is never refused in these stories",
            ))
        }
    }
    only_the_new_one_counts(account, people, &set, laptop)
}

/// The new paper and the new cards sign what counts. The old ones do not, and neither do an old and a new card
/// together.
fn only_the_new_one_counts(
    account: &mut Account,
    people: &People,
    set: &NewSet,
    device: &Device,
) -> Result<(), Fault> {
    let [first, second, _] = &set.cards;
    let new = [set.paper.typed()?, read_cards(&[first, second])?];
    for way in &new {
        if !account.way_counts(way, device)? {
            return Err(Fault(format!(
                "{:?} of the new set signs, and it does not count",
                way.by()
            )));
        }
    }
    for way in [people.anna.paper.typed()?, people.anna.two_cards()?] {
        if account.way_counts(&way, device)? {
            return Err(Fault(format!("{:?} of the old set still counts", way.by())));
        }
    }
    let [old, _, _] = &people.anna.cards;
    match read_cards(&[old, first]) {
        // The cards do not fit together at all.
        Err(_) => Ok(()),
        Ok(mixed) if account.way_counts(&mixed, device)? => Err(Fault::new(
            "an old card and a new one open the account together",
        )),
        Ok(_) => Ok(()),
    }
}

fn a_second_less(wait: Span) -> Result<Span, Fault> {
    wait.as_secs()
        .checked_sub(1)
        .map(Span::secs)
        .ok_or_else(|| Fault::new("a wait of no time"))
}

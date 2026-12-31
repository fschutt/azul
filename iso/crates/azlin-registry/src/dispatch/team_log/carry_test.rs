//! An order that was signed at an earlier place of the log and comes in inside another entry. Example: Alice orders something on her laptop, the train
//! goes into a tunnel, and somebody else is faster. Her phone brings the order in, and she signs nothing again.

use azlin_policy::PolicyPatch;
use azlin_regbase::ClientVersion;
use azlin_seams::Hash48;
use azlin_teamlog::{Op, PolicyScope, Role};
use azlin_wire::values::List;
use azlin_wire::verbs::{TeamChange, WhyUnsound, WrapKind};

use super::bed::*;
use super::door::Stays;
use super::refused::RuleSays;
use super::{AddsAs, NotAdded};
use crate::digest::registry_digest;
use crate::dispatch::Command;
use crate::rows::{DeviceState, LogAction, LogActor, MemberState};
use crate::store::{Change, RegistryRead};

/// Alice has a laptop and a phone, and Bob is a member.
fn a_team() -> Bed {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    bed
}

/// Alice signs an order on her laptop at 30, and her phone makes a new group before it arrives.
fn signs_too_early(bed: &mut Bed, says_what: &Says) -> TeamChange {
    let order = bed.change(vec![says_what.clone()], Vec::new(), 30);
    let faster = bed.change(vec![says(ALICES_PHONE, new_group(1))], Vec::new(), 31);
    bed.must(AddsAs::Member, faster, 31);
    order
}

fn bob_goes() -> Says {
    let bob = member(BOB);
    says(ALICES_LAPTOP, Op::MemberRemove { member: bob })
}

fn bob(bed: &Bed) -> Option<(Role, MemberState)> {
    let row = bed.fx.reg.member(&bed.account, &member(BOB));
    row.expect("the store answers")
        .map(|row| (row.role, row.state))
}

fn digest(bed: &Bed) -> Hash48 {
    registry_digest(&bed.fx.reg).expect("the store answers")
}

/// Bob is out as if the order had come by itself. The server knows before it answers that somebody goes, so it also writes the line that keeps him out
/// when the storage comes back from a copy.
#[test]
fn a_removal_that_another_device_brings_in_takes_somebody_out() {
    let mut bed = a_team();
    let goes = bob_goes();
    let order = signs_too_early(&mut bed, &goes);
    let late = bed.refused(AddsAs::Member, order.clone(), 32);
    assert!(matches!(late, NotAdded::NotNewest { .. }), "{late:?}");

    let takes_out = |change| match bed.order(AddsAs::Member, change) {
        Command::TeamLog(sent) => sent.takes_somebody_out(),
        other => panic!("a change of the team log: {other:?}"),
    };
    let carried = bed.carries(ALICES_PHONE, &goes, &order, 32);
    assert!(takes_out(carried.clone()));
    let group = says(ALICES_LAPTOP, new_group(2));
    let of_a_group = bed.change(vec![group.clone()], Vec::new(), 32);
    assert!(!takes_out(bed.carries(
        ALICES_PHONE,
        &group,
        &of_a_group,
        32
    )));

    bed.must(AddsAs::Member, carried, 32);
    assert_eq!(bob(&bed), Some((Role::Member, MemberState::Removed)));
    let laptop = bed.fx.reg.device(&device(BOBS_LAPTOP));
    let laptop = laptop.expect("the store answers").map(|row| row.state);
    assert_eq!(laptop, Some(DeviceState::Revoked));
}

/// Alice lets her tablet in from her laptop, and her phone brings the order. The history names the laptop, because she gave the order there. The key for
/// the tablet was sealed on the laptop too. One that the phone has sealed is refused, so a device cannot put its own key into the order of another one.
#[test]
fn the_tables_name_the_device_that_gave_the_order() {
    let mut bed = a_team();
    let tablet = Op::DeviceAdd {
        member: member(ALICE),
        device: device(ALICES_TABLET),
        keys: bed.public(ALICES_TABLET),
        note: None,
    };
    let comes = says(ALICES_LAPTOP, tablet);
    let mut order = signs_too_early(&mut bed, &comes);
    let sealed_by = |bed: &Bed, by| {
        let wrap = bed.wrap(by, ALICE, WrapKind::MemberKey, 1, ALICES_TABLET);
        List::new(vec![wrap]).expect("one wrap")
    };
    order.keys = sealed_by(&bed, ALICES_LAPTOP);
    let carried = bed.carries(ALICES_PHONE, &comes, &order, 32);

    let by_the_phone = TeamChange {
        keys: sealed_by(&bed, ALICES_PHONE),
        ..carried.clone()
    };
    match bed.at_the_door(AddsAs::Member, by_the_phone, 32) {
        Err(Stays::Unsound(unsound)) => assert_eq!(unsound.why, WhyUnsound::Signer),
        other => panic!("a wrap of another device: {other:?}"),
    }

    assert_eq!(bed.at_the_door(AddsAs::Member, carried.clone(), 32), Ok(()));
    let sent = bed.order(AddsAs::Member, carried);
    let applied = bed.applied(&bed.fx.reg, &sent, 32);
    let applied = applied.expect("the store answers");
    let lines: Vec<(LogAction, Option<LogActor>)> = applied
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::AppendLog(line) => Some((line.action, line.by)),
            _ => None,
        })
        .collect();
    let laptop = LogActor::Device(device(ALICES_LAPTOP));
    assert_eq!(lines, [(LogAction::DeviceAdd, Some(laptop))]);
}

/// Mallory has seen the order on its way and has a device in no account. And Bob, whom the order is about, has not signed it. Neither of them can
/// bring it in, and the tables stay as they are.
#[test]
fn only_somebody_who_signed_an_order_brings_it_in() {
    let mut bed = a_team();
    let goes = bob_goes();
    let order = signs_too_early(&mut bed, &goes);
    let before = digest(&bed);
    for (who, why) in [
        (MALLORY, RuleSays::SignerUnknown),
        (BOBS_LAPTOP, RuleSays::Role),
    ] {
        let carried = bed.carries(who, &goes, &order, 32);
        let refused = bed.refused(AddsAs::Member, carried, 32);
        assert_eq!(refused, NotAdded::Rules(why), "{who}");
        assert_eq!(digest(&bed), before);
    }
}

/// Alice's phone has brought the order in, and the laptop is on the network again and brings it once more. There is one group.
#[test]
fn an_order_counts_once() {
    let mut bed = a_team();
    let group = says(ALICES_LAPTOP, new_group(2));
    let order = signs_too_early(&mut bed, &group);
    let first = bed.carries(ALICES_PHONE, &group, &order, 32);
    bed.must(AddsAs::Member, first, 32);
    let before = digest(&bed);
    let again = bed.carries(ALICES_LAPTOP, &group, &order, 33);
    let refused = bed.refused(AddsAs::Member, again, 33);
    assert_eq!(refused, NotAdded::Rules(RuleSays::CountedAlready));
    assert_eq!(digest(&bed), before);
}

/// Alice's laptop was in a drawer for two days. Nobody knows any more whether she still wants what she signed on it.
#[test]
fn an_order_of_the_day_before_yesterday_is_refused() {
    let mut bed = a_team();
    let goes = bob_goes();
    let order = signs_too_early(&mut bed, &goes);
    let now = 30 + 2 * A_DAY;
    let old = bed.carries(ALICES_PHONE, &goes, &order, now);
    let refused = bed.refused(AddsAs::Member, old, now);
    assert_eq!(refused, NotAdded::Rules(RuleSays::OrderTooOld));
    assert_eq!(bob(&bed), Some((Role::Member, MemberState::Active)));
}

/// Alice signs that Bob goes. Then somebody gives him another role, and she did not know that when she signed. So she is asked again.
#[test]
fn an_order_about_somebody_who_was_changed_since_is_refused() {
    let mut bed = a_team();
    let goes = bob_goes();
    let order = signs_too_early(&mut bed, &goes);
    let guest = Op::MemberRole {
        member: member(BOB),
        role: Role::Guest,
        admin_scope: None,
    };
    let guest = bed.change(vec![says(ALICES_PHONE, guest)], Vec::new(), 40);
    bed.must(AddsAs::Member, guest, 40);
    let carried = bed.carries(ALICES_PHONE, &goes, &order, 41);
    let refused = bed.refused(AddsAs::Member, carried, 41);
    assert_eq!(refused, NotAdded::Rules(RuleSays::ChangedSince));
    assert_eq!(bob(&bed).map(|(_, state)| state), Some(MemberState::Active));
}

/// "At least version 999" would shut everybody out for good, and an order inside another one is no way around the door.
#[test]
fn an_order_inside_another_entry_is_looked_at_by_the_door() {
    let mut bed = a_team();
    let patch = PolicyPatch {
        min_client: Some(ClientVersion::new(999, 0, 0)),
        ..PolicyPatch::default()
    };
    let scope = PolicyScope::Account;
    let newest = says(ALICES_LAPTOP, Op::PolicySet { scope, patch });
    let order = signs_too_early(&mut bed, &newest);
    let carried = bed.carries(ALICES_PHONE, &newest, &order, 32);
    let says = bed.at_the_door(AddsAs::Member, carried, 32);
    assert_eq!(says, Err(Stays::OlderThanItsRule { most: PROGRAM }));
}

use azlin_erasure::{Journal, Out, Who};
use azlin_regbase::DayStart;
use azlin_teamlog::Op;

use super::{keep_out, list, needs_somebody_out, of_account};
use crate::dispatch::team_log::bed::{
    at, bob_is_admin, device, invitation, member, new_group, says, Bed, End, Forgets, Says,
    ALICES_LAPTOP, ALICES_PHONE, A_DAY, BOB, BOBS_LAPTOP, BOBS_PAPER, MALLORY,
};
use crate::dispatch::team_log::door::Stays;
use crate::dispatch::team_log::refused::RuleSays;
use crate::dispatch::team_log::{AddsAs, NotAdded};
use crate::rows::{DeviceState, MemberState};
use crate::store::{MemRegistry, RegistryRead};

/// When the copy came back, in seconds after the account was opened.
const BACK: u64 = 5 * A_DAY;

const IS_OUT: NotAdded = NotAdded::Rules(RuleSays::SignerRevoked);

struct Copy {
    rows: MemRegistry,
    end: End,
}

fn copy(bed: &Bed) -> Copy {
    Copy {
        rows: bed.fx.reg.clone(),
        end: bed.end,
    }
}

fn journal(bed: &Bed) -> Journal {
    list(&bed.fx.reg).expect("rows that can be read")
}

/// All servers burnt. New ones begin with `copy` and with the list that lay beside it.
fn burns(bed: &mut Bed, copy: Copy, beside: &Journal) {
    let (mut store, restore) = crate::restore::bed::comes_back(&copy.rows, at(BACK).as_secs());
    keep_out(&mut store, beside).expect("a list that fits to the copy");
    bed.fx.reg = store;
    bed.end = copy.end;
    bed.restores = restore;
}

fn state(bed: &Bed, number: u8) -> Option<DeviceState> {
    let row = bed.fx.reg.device(&device(number));
    row.expect("rows that can be read").map(|row| row.state)
}

fn sends(bed: &mut Bed, says: Vec<Says>, now: u64) {
    let change = bed.change(says, Vec::new(), now);
    bed.must(AddsAs::Member, change, now);
}

/// The regular work finds no account whose rows contradict its log.
fn regular_work(bed: &mut Bed, now: u64) {
    let done = bed.due(now);
    bed.fx.commit(&done).expect("rows that fit");
    assert_eq!(done.reply.contradictions, Vec::new());
}

/// Alice opened the account with her laptop, and her phone came one minute later.
fn with_a_phone() -> Bed {
    let mut bed = Bed::with(Box::new(Forgets)).opened();
    let comes = bed.phone_comes(60);
    bed.must(AddsAs::Member, comes, 60);
    bed
}

#[test]
fn the_list_has_everybody_who_is_out() {
    let mut bed = with_a_phone();
    bed.joins(70);
    assert_eq!(journal(&bed), Journal::default());
    let goes = bed.phone_goes(100);
    bed.must(AddsAs::Member, goes, 100);
    let phone = Out {
        account: bed.account,
        who: Who::Device(device(ALICES_PHONE)),
        entry: Some(7),
        day: DayStart::of(at(100)),
    };
    let outs = |list: &Journal| list.outs().copied().collect::<Vec<Out>>();
    assert_eq!(outs(&journal(&bed)), [phone]);

    let bob = Op::MemberRemove {
        member: member(BOB),
    };
    sends(&mut bed, vec![says(ALICES_LAPTOP, bob)], 200);
    let all = journal(&bed);
    let who: Vec<Who> = all.outs().map(|out| out.who).collect();
    let expected = [
        Who::Device(device(ALICES_PHONE)),
        Who::Device(device(BOBS_LAPTOP)),
        Who::Member(member(BOB)),
    ];
    assert_eq!(who, expected);
    // The part of one account says the same as the whole.
    let mut of_one = Journal::default();
    for line in of_account(&bed.fx.reg, &bed.account).expect("rows that can be read") {
        of_one.add_out(line);
    }
    assert_eq!(of_one, all);
}

/// The copy says that the phone is one of Alice's devices. Neither the phone nor a friend who brings its entries gets anything in, and the
/// regular work does not stop at this account.
#[test]
fn a_phone_that_was_thrown_out_stays_out() {
    let mut bed = with_a_phone();
    let noon = copy(&bed);
    let goes = bed.phone_goes(100);
    bed.must(AddsAs::Member, goes, 100);
    let beside = journal(&bed);
    burns(&mut bed, noon, &beside);

    assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Revoked));
    assert_eq!(state(&bed, ALICES_LAPTOP), Some(DeviceState::Active));
    regular_work(&mut bed, BACK + 10);
    let phone_says = || vec![says(ALICES_PHONE, new_group(1))];
    let change = bed.change(phone_says(), Vec::new(), BACK + 20);
    let door = bed.at_the_door(AddsAs::Member, change.clone(), BACK + 20);
    assert_eq!(door, Err(Stays::Refused(IS_OUT)));
    assert_eq!(bed.refused(AddsAs::Member, change, BACK + 20), IS_OUT);
    // The laptop works, and what it does to the person brings no device back.
    sends(&mut bed, vec![says(ALICES_LAPTOP, new_group(1))], BACK + 30);
    assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Revoked));
    // The next copy has the row, and so has the next list.
    assert_eq!(journal(&bed).outs().count(), 1);
}

/// Without the list the phone would be in again. So the test above is not green for another reason.
#[test]
fn without_the_list_the_phone_is_in_again() {
    let mut bed = with_a_phone();
    let noon = copy(&bed);
    let goes = bed.phone_goes(100);
    bed.must(AddsAs::Member, goes, 100);
    burns(&mut bed, noon, &Journal::default());
    assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Active));
    sends(&mut bed, vec![says(ALICES_PHONE, new_group(1))], BACK + 20);
}

/// The laptop wakes up and sends its order again. The log takes it, although the row of the phone says "out" already.
#[test]
fn the_same_order_counts_again() {
    let mut bed = with_a_phone();
    let noon = copy(&bed);
    let goes = bed.phone_goes(100);
    bed.must(AddsAs::Member, goes, 100);
    let beside = journal(&bed);
    burns(&mut bed, noon, &beside);
    let again = bed.phone_goes(BACK + 100);
    assert_eq!(
        bed.at_the_door(AddsAs::Member, again.clone(), BACK + 100),
        Ok(())
    );
    bed.must(AddsAs::Member, again, BACK + 100);
    assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Revoked));
    let team = bed.team(BACK + 100);
    let phone = team.device(&device(ALICES_PHONE)).expect("it was in");
    assert_eq!(phone.state, azlin_teamlog::DeviceState::Revoked);
}

/// The phone came after the copy and went before the fire. The laptop sends both entries again, one after the other. There is no moment in
/// between in which the phone gets in.
#[test]
fn a_device_that_the_copy_does_not_know_stays_out_too() {
    let mut bed = Bed::with(Box::new(Forgets)).opened();
    let morning = copy(&bed);
    let comes = bed.phone_comes(60);
    bed.must(AddsAs::Member, comes, 60);
    let goes = bed.phone_goes(100);
    bed.must(AddsAs::Member, goes, 100);
    let beside = journal(&bed);
    burns(&mut bed, morning, &beside);

    assert_eq!(state(&bed, ALICES_PHONE), None);
    let comes = bed.phone_comes(BACK + 60);
    bed.must(AddsAs::Member, comes, BACK + 60);
    assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Revoked));
    let change = bed.change(
        vec![says(ALICES_PHONE, new_group(1))],
        Vec::new(),
        BACK + 70,
    );
    assert_eq!(bed.refused(AddsAs::Member, change, BACK + 70), IS_OUT);
    let goes = bed.phone_goes(BACK + 100);
    bed.must(AddsAs::Member, goes, BACK + 100);
    regular_work(&mut bed, BACK + 200);
}

/// A thief has the paper with Alice's code. His device waits for two days, and somebody stops it. After the fire the wait goes on in the log,
/// and at its end the device is as much out as before.
#[test]
fn the_end_of_a_wait_brings_nobody_in_who_was_stopped() {
    let mut bed = Bed::with(Box::new(Forgets)).opened();
    let begins = 4 * A_DAY;
    let comes = bed.phone_comes_with_the_paper(begins);
    bed.must(AddsAs::Recovering, comes, begins);
    assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Pending));
    let noon = copy(&bed);
    let mut beside = Journal::default();
    beside.add_out(Out {
        account: bed.account,
        who: Who::Device(device(ALICES_PHONE)),
        entry: None,
        day: DayStart::of(at(begins + 60)),
    });
    burns(&mut bed, noon, &beside);
    for now in [BACK + 10, BACK + 3 * A_DAY, BACK + 9 * A_DAY] {
        regular_work(&mut bed, now);
        assert_eq!(state(&bed, ALICES_PHONE), Some(DeviceState::Revoked));
    }
}

/// Bob was taken out of the account after the copy. His laptop is out, his paper opens nothing, and he does not come in with a new device.
#[test]
fn a_person_stays_out_with_every_way_back() {
    let mut bed = Bed::with(Box::new(Forgets)).opened();
    bed.joins(10);
    let noon = copy(&bed);
    let bob = || Op::MemberRemove {
        member: member(BOB),
    };
    sends(&mut bed, vec![says(ALICES_LAPTOP, bob())], 100);
    let beside = journal(&bed);
    burns(&mut bed, noon, &beside);

    let row = |bed: &Bed| {
        let row = bed.fx.reg.member(&bed.account, &member(BOB));
        row.expect("rows that can be read")
            .expect("he was in")
            .state
    };
    assert_eq!(row(&bed), MemberState::Removed);
    assert_eq!(state(&bed, BOBS_LAPTOP), Some(DeviceState::Revoked));
    let new_device = Op::DeviceAdd {
        member: member(BOB),
        device: device(MALLORY),
        keys: bed.public(MALLORY),
        note: None,
    };
    let with_his_paper = bed.change(
        vec![says(BOBS_PAPER, new_device.clone())],
        Vec::new(),
        BACK + 20,
    );
    let refused = bed.refused(AddsAs::Recovering, with_his_paper, BACK + 20);
    assert_eq!(refused, IS_OUT);
    sends(&mut bed, vec![says(ALICES_LAPTOP, bob())], BACK + 40);
    assert_eq!(row(&bed), MemberState::Removed);
    regular_work(&mut bed, BACK + 50);
}

/// Bob gets another role in the log of the copy, a day later. The log still calls him active then, and his row says that he is out.
#[test]
fn another_change_about_a_person_does_not_bring_him_back() {
    let mut bed = Bed::with(Box::new(Forgets)).opened();
    bed.joins(10);
    let becomes = vec![says(ALICES_LAPTOP, bob_is_admin())];
    let noon = copy(&bed);
    let bob = Op::MemberRemove {
        member: member(BOB),
    };
    sends(&mut bed, vec![says(ALICES_LAPTOP, bob)], 100);
    let beside = journal(&bed);
    burns(&mut bed, noon, &beside);
    sends(&mut bed, becomes, BACK + 20);
    regular_work(&mut bed, BACK + 20 + A_DAY);
    let row = bed.fx.reg.member(&bed.account, &member(BOB));
    let row = row.expect("rows that can be read").expect("he was in");
    assert_eq!(row.state, MemberState::Removed);
    assert_eq!(row.role, azlin_regbase::AccountRole::Admin);
    assert_eq!(state(&bed, BOBS_LAPTOP), Some(DeviceState::Revoked));
}

/// Bob was invited, and the invitation was taken back after the copy. His link opens nothing.
#[test]
fn an_invitation_that_was_taken_back_stays_so() {
    let mut bed = Bed::with(Box::new(Forgets)).opened();
    let invites = invitation();
    sends(&mut bed, vec![says(ALICES_LAPTOP, invites)], 10);
    let noon = copy(&bed);
    let bob = Op::MemberRemove {
        member: member(BOB),
    };
    sends(&mut bed, vec![says(ALICES_LAPTOP, bob)], 100);
    let beside = journal(&bed);
    burns(&mut bed, noon, &beside);
    let join = bed.join(BACK + 20);
    assert_eq!(bed.refused(bed.invited(), join, BACK + 20), IS_OUT);
}

/// A server that stopped in the middle of the restore does it again. An empty list is a list.
#[test]
fn a_second_time_changes_nothing() {
    let mut bed = with_a_phone();
    let goes = bed.phone_goes(100);
    bed.must(AddsAs::Member, goes, 100);
    let beside = journal(&bed);
    let before = crate::registry_digest(&bed.fx.reg).expect("rows that can be read");
    for beside in [&beside, &Journal::default(), &beside] {
        keep_out(&mut bed.fx.reg, beside).expect("a list that fits");
    }
    let after = crate::registry_digest(&bed.fx.reg).expect("rows that can be read");
    assert_eq!(before, after);
    assert_eq!(
        needs_somebody_out(&bed.fx.reg, &bed.account, &[]),
        Ok(false)
    );
}

/// The list is damaged or of another storage. Then no storage opens with it.
#[test]
fn a_line_about_a_device_of_somebody_else_stops_the_restore() {
    let mut bed = with_a_phone();
    let mut beside = Journal::default();
    beside.add_out(Out {
        account: azlin_regbase::AccountId::from_bytes([0xee; 16]),
        who: Who::Device(device(ALICES_PHONE)),
        entry: None,
        day: DayStart::of(at(0)),
    });
    assert!(keep_out(&mut bed.fx.reg, &beside).is_err());
}

//! Tests of the bar of a way back in: when somebody who stands higher stops what a paper, a card or two contacts had begun,
//! everything else that this way has waiting ends too, and for 30 days it signs no order but a stop.
//!
//! The cast is the one of `waits_tests`: Anna is member 5 with the phone 5, the laptop 55, a paper and the cards of two
//! contacts. The owners are 1 and 2, the admins 3 and 4. New devices have the numbers from 90 on.
//!
//! Implements planning/architecture.md section 7.5.

use azlin_policy::AdminQuorum;
use azlin_regbase::Way;
use azlin_seams::{Span, Stamp};

use super::kit::{device, device_add_op, device_remove_op, member, way_keys, ways_op};
use super::signed::{sign_as, unseen, SignedKit};
use super::waits_tests::{asked, ends, everybody_reads_the_same, is_in, team, waits};
use crate::admit::Refusal;
use crate::effects::RegistryDelta;
use crate::members::MemberState;
use crate::ops::{Op, Which, Wipe};
use crate::order::BARRED_AFTER_A_STOP;
use crate::settle::{next_end, settle_and_hold};
use crate::waiting::WaitEnd;

const ANNA: u8 = 5;
const PHONE: u8 = 5;
const LAPTOP: u8 = 55;
const ADMIN: u8 = 4;

fn after(time: Stamp, span: Span) -> Stamp {
    time.checked_add(span).expect("a time")
}

/// A way back in of Anna orders that this new device comes in.
fn brings_in(kit: &mut SignedKit, way: Way, n: u8) -> Op {
    let entry = kit.entry_by_way(ANNA, way, device_add_op(ANNA, n));
    let entry = asked(&kit.must_push(entry));
    Op::Stop { entry }
}

/// What the servers say when this way signs that one more device comes in.
fn one_more(kit: &SignedKit, way: Way) -> Result<(), Refusal> {
    kit.verdict(&kit.entry_by_way(ANNA, way, device_add_op(ANNA, 99)))
}

/// A thief with a copy of Anna's paper has a laptop waiting, and the admin has stopped it. `until`: the end of the bar.
fn the_admin_has_stopped_the_paper() -> (SignedKit, Stamp) {
    let mut kit = team();
    let stop = brings_in(&mut kit, Way::Code, 90);
    let until = after(kit.stamp(), BARRED_AFTER_A_STOP);
    let effects = kit.send(ADMIN, stop).expect("admitted");
    assert_eq!(ends(&effects), [WaitEnd::Stopped]);
    (kit, until)
}

/// Every device of Anna goes, and it deletes its files.
fn erase_everything() -> Op {
    Op::DeviceRemove {
        which: Which::All {
            member: member(ANNA),
        },
        wipe: Wipe::Erase,
    }
}

/// A new set with a new paper and the cards that the two contacts have.
fn new_paper() -> Op {
    ways_op(ANNA, 2, &[(Way::Code, 62), (Way::Contacts, 61)])
}

fn number_of_the_set(kit: &SignedKit) -> Option<u32> {
    let anna = kit.state.member(&member(ANNA)).expect("Anna");
    anna.recovery.as_ref().map(|set| set.number.get())
}

#[test]
fn one_stop_from_above_bars_the_paper_for_thirty_days() {
    let mut kit = team();
    let stop = brings_in(&mut kit, Way::Code, 90);
    brings_in(&mut kit, Way::Code, 91);
    // What the contacts and an admin without a passkey have begun is not his business.
    brings_in(&mut kit, Way::Contacts, 92);
    kit.send_unseen(3, device_add_op(ANNA, 93))
        .expect("admitted");
    let until = after(kit.stamp(), BARRED_AFTER_A_STOP);
    let effects = kit.send(ADMIN, stop).expect("admitted");
    // One stop ends both laptops of the thief.
    assert_eq!(ends(&effects), [WaitEnd::Stopped, WaitEnd::Stopped]);
    assert_eq!(kit.state.waiting().count(), 2);
    let barred = Err(Refusal::WayIsBarred { until });
    assert_eq!(one_more(&kit, Way::Code), barred);
    let locks = kit.entry_by_way(ANNA, Way::Code, device_remove_op(LAPTOP));
    assert_eq!(kit.verdict(&locks), barred);
    assert_eq!(one_more(&kit, Way::Contacts), Ok(()));
    everybody_reads_the_same(&kit);
    // Beside a device it counts for as much as no signature: the set waits as if the phone had signed it alone.
    let mut with_the_phone = kit.clone();
    let set = with_the_phone.entry_by(PHONE, &[], new_paper());
    let set = with_the_phone.with_way(set, ANNA, Way::Code);
    let effects = with_the_phone.must_push(set);
    assert_eq!(waits(&effects), Some(Span::days(30)));
    // One second before the end, and the end.
    let left = until.as_secs() - kit.stamp().as_secs();
    kit.wait(Span::secs(left - 1));
    assert_eq!(one_more(&kit, Way::Code), barred);
    kit.wait(Span::secs(1));
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    assert!(!is_in(&kit, 90) && !is_in(&kit, 91));
    assert!(is_in(&kit, 92) && is_in(&kit, 93));
    everybody_reads_the_same(&kit);
}

/// Owner 1 stops a laptop that owner 2 brought in with his own paper, and then he orders his removal. The paper is the only
/// thing that owner 2 has with him.
#[test]
fn a_barred_paper_still_says_no_to_the_removal_of_its_owner() {
    let mut kit = team();
    kit.must_with(2, &[1], ways_op(2, 1, &[(Way::Code, 80)]));
    let laptop = kit.entry_by_way(2, Way::Code, device_add_op(2, 90));
    let entry = asked(&kit.must_push(laptop));
    kit.must(1, Op::Stop { entry });
    let again = kit.entry_by_way(2, Way::Code, device_add_op(2, 91));
    assert!(matches!(
        kit.verdict(&again),
        Err(Refusal::WayIsBarred { .. })
    ));
    let removal = kit.send(1, Op::MemberRemove { member: member(2) });
    let entry = asked(&removal.expect("admitted"));
    let no = kit.entry_by_way(2, Way::Code, Op::Stop { entry });
    assert_eq!(ends(&kit.must_push(no)), [WaitEnd::Stopped]);
    kit.wait(Span::days(5));
    let two = kit.state.member(&member(2)).expect("a row");
    assert_eq!(two.state, MemberState::Active);
    everybody_reads_the_same(&kit);
}

/// The admin signs a new set of ways along. It counts at once, the old paper is worth no more, and the new one is good.
#[test]
fn a_new_paper_is_not_barred() {
    let (mut kit, _) = the_admin_has_stopped_the_paper();
    let effects = kit.send_with(PHONE, &[ADMIN], new_paper());
    assert_eq!(waits(&effects.expect("admitted")), None);
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    // The thief signs the same order with the key of the old paper.
    let mut old = kit.entry_by_way(ANNA, Way::Code, device_add_op(ANNA, 99));
    old.sig = sign_as(&way_keys(60).sign, &old.preimage);
    assert_eq!(kit.verdict(&old), Err(Refusal::BadSignature));
    everybody_reads_the_same(&kit);
}

#[test]
fn a_card_that_stays_in_the_next_set_stays_barred() {
    let mut kit = team();
    let stop = brings_in(&mut kit, Way::Contacts, 95);
    let until = after(kit.stamp(), BARRED_AFTER_A_STOP);
    kit.must(ADMIN, stop);
    kit.must_with(PHONE, &[ADMIN], new_paper());
    assert_eq!(number_of_the_set(&kit), Some(2));
    assert_eq!(
        one_more(&kit, Way::Contacts),
        Err(Refusal::WayIsBarred { until })
    );
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    everybody_reads_the_same(&kit);
}

/// Two friends work together against Anna. Her paper stands above them, and nobody else is there.
#[test]
fn two_contacts_whom_the_paper_stopped_are_barred_too() {
    let mut kit = team();
    let stop = brings_in(&mut kit, Way::Contacts, 95);
    brings_in(&mut kit, Way::Contacts, 96);
    let until = after(kit.stamp(), BARRED_AFTER_A_STOP);
    let no = kit.entry_by_way(ANNA, Way::Code, stop);
    assert_eq!(
        ends(&kit.must_push(no)),
        [WaitEnd::Stopped, WaitEnd::Stopped]
    );
    assert_eq!(
        one_more(&kit, Way::Contacts),
        Err(Refusal::WayIsBarred { until })
    );
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    everybody_reads_the_same(&kit);
}

/// The admin was wrong: the paper is Anna's, and the thief has her phone. Without its stop her good paper would be worth no more
/// after 30 days.
#[test]
fn a_barred_paper_still_ends_a_new_set_of_one_device() {
    let (mut kit, _) = the_admin_has_stopped_the_paper();
    let his_set = kit.send(PHONE, new_paper()).expect("admitted");
    assert_eq!(waits(&his_set), Some(Span::days(30)));
    let entry = asked(&his_set);
    let no = kit.entry_by_way(ANNA, Way::Code, Op::Stop { entry });
    assert_eq!(ends(&kit.must_push(no)), [WaitEnd::Stopped]);
    kit.wait(Span::days(40));
    assert_eq!(number_of_the_set(&kit), Some(1));
}

#[test]
fn a_set_with_a_second_owner_beside_counts_at_once_while_the_paper_is_barred() {
    let (mut kit, _) = the_admin_has_stopped_the_paper();
    let nobody_at_the_keyboard = kit.clone();
    let effects = kit.send_with(PHONE, &[2], new_paper()).expect("admitted");
    assert_eq!(waits(&effects), None);
    assert_eq!(number_of_the_set(&kit), Some(2));
    // Without the passkey of the owner it waits for a day, and in that day the barred paper can say no.
    let mut kit = nobody_at_the_keyboard;
    let set = unseen(kit.entry_by(PHONE, &[2], new_paper()));
    let effects = kit.must_push(set);
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    let entry = asked(&effects);
    let no = kit.entry_by_way(ANNA, Way::Code, Op::Stop { entry });
    assert_eq!(ends(&kit.must_push(no)), [WaitEnd::Stopped]);
    kit.wait(Span::days(3));
    assert_eq!(number_of_the_set(&kit), Some(1));
}

/// Anna made a new set with her phone and her paper, and a thief has a copy of the paper. Nobody can tell her order from one of
/// his, because he may have the phone too.
#[test]
fn a_stop_ends_annas_own_set_that_the_same_paper_signed_along() {
    let mut kit = team();
    let set = kit.entry_by(PHONE, &[], new_paper());
    let set = kit.with_way(set, ANNA, Way::Code);
    assert_eq!(waits(&kit.must_push(set)), Some(Span::hours(48)));
    let stop = brings_in(&mut kit, Way::Code, 90);
    let effects = kit.send(ADMIN, stop).expect("admitted");
    assert_eq!(ends(&effects), [WaitEnd::Stopped, WaitEnd::Stopped]);
    kit.wait(Span::days(3));
    assert_eq!(number_of_the_set(&kit), Some(1));
}

// ---- files that are to be erased -----------------------------------------------------------------------------

/// This way orders that all of Anna's devices go and erase their files. They are out at once, and the erasing waits.
fn erases(kit: &mut SignedKit, way: Way) -> Op {
    let entry = kit.entry_by_way(ANNA, way, erase_everything());
    let effects = kit.must_push(entry);
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    assert!(!is_in(kit, PHONE) && !is_in(kit, LAPTOP));
    Op::Stop {
        entry: asked(&effects),
    }
}

/// Lets five days pass. Whether a device was told to erase its files.
fn erased(kit: &mut SignedKit) -> bool {
    let effects = kit.wait(Span::days(5));
    effects.registry.iter().any(|row| {
        matches!(
            row,
            RegistryDelta::Revocation {
                wipe: Wipe::Erase,
                ..
            }
        )
    })
}

#[test]
fn the_paper_ends_the_erasing_that_two_contacts_ordered() {
    let mut kit = team();
    let stop = erases(&mut kit, Way::Contacts);
    let mut nobody_said_no = kit.clone();
    let until = after(kit.stamp(), BARRED_AFTER_A_STOP);
    let no = kit.entry_by_way(ANNA, Way::Code, stop);
    assert_eq!(ends(&kit.must_push(no)), [WaitEnd::Stopped]);
    // The paper stands above them, so they are barred as well.
    assert_eq!(
        one_more(&kit, Way::Contacts),
        Err(Refusal::WayIsBarred { until })
    );
    assert!(!erased(&mut kit));
    assert!(erased(&mut nobody_said_no));
    everybody_reads_the_same(&kit);
}

/// Whoever has a copy of the paper stands as high as she does. Her stop keeps the files, and that is all it does.
#[test]
fn the_paper_ends_an_erasing_that_a_copy_of_it_ordered_and_bars_nobody() {
    let mut kit = team();
    let stop = erases(&mut kit, Way::Code);
    // The contacts stand below the paper.
    let theirs = kit.entry_by_way(ANNA, Way::Contacts, stop.clone());
    assert!(matches!(
        kit.verdict(&theirs),
        Err(Refusal::RoleMaySignNo { .. })
    ));
    // The paper of somebody else says nothing about her files.
    let mut with_another = kit.clone();
    with_another.must_with(2, &[1], ways_op(2, 1, &[(Way::Code, 80)]));
    let his = with_another.entry_by_way(2, Way::Code, stop.clone());
    assert!(matches!(
        with_another.verdict(&his),
        Err(Refusal::RoleMaySignNo { .. })
    ));
    let no = kit.entry_by_way(ANNA, Way::Code, stop);
    assert_eq!(ends(&kit.must_push(no)), [WaitEnd::Stopped]);
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    assert!(!is_in(&kit, PHONE), "a device that is out stays out");
    assert!(!erased(&mut kit));
}

/// One admin alone ends an erasing. To bar the paper it takes as many people as to let a device in.
#[test]
fn a_thief_who_only_erases_is_barred_by_as_many_as_let_a_device_in() {
    let mut kit = team();
    kit.must(
        1,
        Op::AdminQuorumSet {
            quorum: AdminQuorum::TWO,
        },
    );
    let stop = erases(&mut kit, Way::Code);
    let mut both = kit.clone();
    kit.must(ADMIN, stop.clone());
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    assert!(!erased(&mut kit));
    let until = after(both.stamp(), BARRED_AFTER_A_STOP);
    both.must_with(ADMIN, &[3], stop);
    assert_eq!(
        one_more(&both, Way::Code),
        Err(Refusal::WayIsBarred { until })
    );
    assert!(!erased(&mut both));
    everybody_reads_the_same(&both);
}

/// Anna sees the notice on her laptop, which the thief did not name. Her own device keeps the files and bars nobody.
#[test]
fn a_device_of_the_person_ends_an_erasing_and_bars_nobody() {
    let mut kit = team();
    let only_the_phone = Op::DeviceRemove {
        which: Which::One {
            device: device(PHONE),
        },
        wipe: Wipe::Erase,
    };
    let entry = kit.entry_by_way(ANNA, Way::Code, only_the_phone);
    let entry = asked(&kit.must_push(entry));
    kit.must(LAPTOP, Op::Stop { entry });
    assert_eq!(one_more(&kit, Way::Code), Ok(()));
    assert!(!erased(&mut kit));
}

// ---- the time ------------------------------------------------------------------------------------------------

/// The servers have lost the time. A bar does not end by a time that nobody has agreed on.
#[test]
fn a_bar_does_not_end_while_the_time_stands_still() {
    let (kit, until) = the_admin_has_stopped_the_paper();
    let bar = |kit: &SignedKit, now: Stamp| {
        let anna = kit.state.member(&member(ANNA)).expect("Anna");
        let set = anna.recovery.as_ref().expect("a paper");
        set.barred_until(Way::Code, now)
    };
    assert_eq!(bar(&kit, kit.stamp()), Some(until));
    assert_eq!(bar(&kit, until), None);
    // Its end is one of those that somebody can ask for.
    let first = Stamp::from_secs(until.as_secs() - 1);
    assert_eq!(next_end(&kit.state, first), Some(until));
    let much_later = after(until, Span::days(30));
    let mut held = kit.clone();
    settle_and_hold(&mut held.state, kit.stamp());
    assert!(bar(&held, much_later).is_some());
    // They agree on a time after its end: it is over.
    let mut over = kit.clone();
    settle_and_hold(&mut over.state, until);
    assert_eq!(bar(&over, much_later), None);
}

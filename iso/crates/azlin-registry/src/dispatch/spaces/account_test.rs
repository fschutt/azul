//! What the log of a team says to the rules of a space.

use azlin_regbase::AccountKind;
use azlin_spaces::Grantee;
use azlin_teamlog::{Op, Which, Wipe};

use super::super::bed::{account as bed_account, *};
use super::super::lists::NoMemory;
use super::*;
use crate::dispatch::team_log::RecentTeams;
use crate::restore::bed::after_a_restore;
use crate::testkit::FaultyRead;

/// Asks one thing of the account of Alice, as it is at this time.
fn asks<T>(bed: &Bed, now: u64, ask: impl Fn(&Account<'_, crate::store::MemRegistry>) -> T) -> T {
    let team = bed.team();
    let checks = checks(bed.teams, &NoMemory);
    let policy = Policy::defaults(AccountKind::Team);
    let account = Account::new(&bed.reg, &checks, &team, policy, RootSpace::NotYet, at(now));
    ask(&account.expect("the log has entries"))
}

#[test]
fn whoever_left_the_team_is_no_member_and_the_loss_is_named() {
    let mut bed = Bed::before();
    let there = |bed: &Bed| {
        asks(bed, bed.now, |account| {
            (
                account.is_member(member(BOB)),
                account.groups_of(member(BOB)),
            )
        })
    };
    assert_eq!(there(&bed), (true, vec![group(SALES)]));
    let before = bed.team_place().seq;
    bed.leaves(BOB);
    assert_eq!(there(&bed), (false, Vec::new()));
    let left = bed.team_place().seq;
    let out = |after| asks(&bed, bed.now, |a| a.taken_out_after(bed_account(), after));
    let Read::Known(losses) = out(before) else {
        panic!("the whole log is there");
    };
    let had: BTreeSet<Grantee> = losses.iter().flat_map(|loss| loss.had.clone()).collect();
    assert_eq!(had, [person(BOB), team_of(SALES)].into());
    assert!(losses.iter().all(|loss| loss.at == left), "{losses:?}");
    assert_eq!(out(left), Read::Known(Vec::new()));
    let another = AccountId::from_bytes([0xbb; 16]);
    let of_another = asks(&bed, bed.now, |a| a.taken_out_after(another, before));
    assert!(matches!(of_another, Read::NotKnown(_)));
}

/// Bob was in the group, left it and came back. Only the time since he came back counts.
#[test]
fn the_time_in_a_group_begins_again_after_a_break() {
    let mut bed = Bed::before();
    let since = |bed: &Bed, n| asks(bed, bed.now, |a| a.in_group_since(member(n), group(SALES)));
    bed.now += 1_000;
    bed.puts(BOB, SALES, false);
    assert_eq!(since(&bed, BOB), Read::NotThere);
    bed.now += 1_000;
    let back = bed.now;
    bed.puts(BOB, SALES, true);
    // Other things happen to the group and to him, and he stays in it.
    bed.gives_a_group_its_key(SALES, 2);
    bed.puts(DAVE, SALES, true);
    assert_eq!(since(&bed, BOB), Read::Known(at(back)));
    let Read::Known(carols) = since(&bed, CAROL) else {
        panic!("she is in it");
    };
    assert!(carols < at(back - 2_000), "she never left it: {carols:?}");
}

/// Carol is in the group since the first day, and a month has gone by. No rule asks which day that was, so only the last days of the log are looked
/// at.
#[test]
fn a_month_in_a_group_is_long_enough() {
    let mut bed = Bed::before();
    bed.now += 31 * A_DAY;
    let month_later = bed.now;
    bed.puts(DAVE, SALES, true);
    let Read::Known(since) = asks(&bed, bed.now, |a| {
        a.in_group_since(member(CAROL), group(SALES))
    }) else {
        panic!("she is in it");
    };
    let managed = at(bed.now).elapsed_since(since).expect("a time before now");
    assert!(managed >= LONG_AGO, "{since:?}");
    let new = asks(&bed, bed.now, |a| {
        a.in_group_since(member(DAVE), group(SALES))
    });
    assert_eq!(new, Read::Known(at(month_later)));
}

/// An administrator lets in a second laptop for Bob, so it has to wait. Until then it signs nothing.
#[test]
fn a_device_signs_only_while_it_counts() {
    let mut bed = Bed::before();
    let second = device(0x99);
    let add = Op::DeviceAdd {
        member: member(BOB),
        device: second,
        keys: keys(0x99),
        note: None,
    };
    bed.team_adds(ALICE, &[], add);
    let state = bed.team().device(&second).expect("the device").state;
    let DeviceState::Pending { hold_until } = state else {
        panic!("it does not wait: {state:?}");
    };
    let hold = hold_until.as_secs();
    let key = |bed: &Bed, now| asks(bed, now, |a| a.strong_key(&second, VerifyAt::Time(at(now))));
    let bundle = StrongKey::Bundle(keys(0x99).signer().keys().to_vec());
    assert_eq!(key(&bed, hold - 1), Err(DirectoryError::NotYetActive));
    assert_eq!(key(&bed, hold), Ok(bundle));
    bed.now = hold + 10;
    let out = Op::DeviceRemove {
        which: Which::One { device: second },
        wipe: Wipe::Keep,
    };
    bed.team_adds(BOB, &[], out);
    assert_eq!(key(&bed, bed.now), Err(DirectoryError::Revoked));
    let unknown = asks(&bed, bed.now, |a| a.strong_key(&device(77), VerifyAt::Now));
    assert_eq!(unknown, Err(DirectoryError::Unknown));
}

/// The keys are those of now. An older time or a place gets no answer, because the answer could be wrong.
#[test]
fn a_key_of_an_earlier_time_is_not_answered() {
    let bed = Bed::before();
    for when in [
        VerifyAt::Time(at(bed.now - 1)),
        VerifyAt::Time(at(bed.now + 1)),
        VerifyAt::ChainSeq(ChainSeq::MIN),
    ] {
        let said = asks(&bed, bed.now, |a| a.strong_key(&device(ALICE), when));
        assert_eq!(said, Err(DirectoryError::Unavailable), "{when:?}");
    }
}

/// An order of Carol waits a day, and Carol leaves meanwhile. The rules ask who she was when the day was over.
#[test]
fn whoever_signed_is_looked_up_at_the_time_that_counts() {
    let mut bed = Bed::before();
    let while_there = bed.now;
    bed.now += 1_000;
    bed.leaves(CAROL);
    let then = |time| asks(&bed, bed.now, |a| a.signer_at(device(CAROL), at(time)));
    let Read::Known(before) = then(while_there) else {
        panic!("she was there");
    };
    assert!(before.facts.member_active && before.facts.device_active);
    assert_eq!(before.groups, [group(SALES)]);
    match then(bed.now) {
        Read::Known(after) => {
            assert!(!after.facts.member_active, "she is gone");
            assert_eq!(after.groups, []);
        }
        Read::NotThere => {}
        Read::NotKnown(why) => panic!("the whole log is there: {why:?}"),
    }
    assert_eq!(then(0), Read::NotThere, "before the first entry");
}

/// Anna's order waits, and it names entry 75 of the team log. The storage burns down and comes back from a copy that ends with entry 45. RED when
/// nobody can say how far she had read: then the wait never ends, and no further entry of this list is taken.
#[test]
fn a_place_that_a_restore_took_away_says_how_far_its_author_had_read() {
    static TEAMS: RecentTeams = RecentTeams::new(100);
    let copy = Bed::before();
    let newest = copy.team_place();
    let (bed, _) = after_a_restore(&copy, 1_900_000_000, &TEAMS);
    let common = |of, place| asks(&bed, bed.now, |account| account.last_common(of, &place));
    let lost = Place {
        seq: ChainSeq::new(newest.seq.get() + 30),
        hash: Hash48::from_bytes([1; 48]),
        ..newest
    };
    assert_eq!(common(bed_account(), lost), Read::Known(newest.seq));
    let earlier = Place {
        seq: ChainSeq::new(newest.seq.get() - 1),
        ..lost
    };
    assert_eq!(common(bed_account(), earlier), Read::Known(earlier.seq));
    let invented = Place {
        restores: RestoreEpoch::new(5),
        ..lost
    };
    assert!(matches!(common(bed_account(), invented), Read::NotKnown(_)));
    let another = AccountId::from_bytes([0xbb; 16]);
    assert!(matches!(common(another, lost), Read::NotKnown(_)));
}

/// The disk fails while a rule looks for an old entry. The rule hears "not known", and whoever called it sees that it was the disk.
#[test]
fn a_failed_read_is_kept_beside_the_answer() {
    let bed = Bed::before();
    let team = bed.team();
    let checks = checks(bed.teams, &NoMemory);
    let rows = FaultyRead::new(&bed.reg, 1);
    let policy = Policy::defaults(AccountKind::Team);
    let account = Account::new(
        &rows,
        &checks,
        &team,
        policy,
        RootSpace::NotYet,
        at(bed.now),
    );
    let account = account.expect("the log has entries");
    let newest = bed.team_place();
    assert_eq!(account.fits(bed_account(), &newest), Fits::NotKnown);
    assert_eq!(account.failure(), Some(StoreError::Unavailable));
    assert_eq!(account.fits(bed_account(), &newest), Fits::Same);
    let invented = Place {
        hash: Hash48::from_bytes([1; 48]),
        ..newest
    };
    assert_eq!(account.fits(bed_account(), &invented), Fits::OtherHash);
    let another = AccountId::from_bytes([0xbb; 16]);
    assert_eq!(account.fits(another, &newest), Fits::NotReadYet);
}

//! Which changes of a member list are taken, and what each one writes.

use azlin_contract::native::Verb;
use azlin_seams::{AccountId, ChainSeq, MemberId};
use azlin_space_log::{EntryNumber, NameAnother, UpTo};
use azlin_spaces::{Grantee, HistoryMode, SpaceOpName, SpaceRefusal, SpaceRole};

use super::account::RootSpace;
use super::bed::*;
use super::keys::{may_fetch, KeyFor, KeyRefused, NoRight};
use super::*;
use crate::apply::refusal_defects;

/// Every change that a list knows, in an order in which each one is allowed.
fn one_of_each(bed: &Bed) -> [SpaceOp; 5] {
    [
        create(HistoryMode::Full),
        grant(person(BOB), SpaceRole::Editor),
        SpaceOp::History {
            mode: HistoryMode::Forward,
        },
        rekey(2, UpTo::Nothing, bed.team.place()),
        revoke(person(BOB)),
    ]
}

fn right_keys(bed: &Bed, op: &SpaceOp) -> Vec<WrappedKey> {
    match op {
        SpaceOp::Create { .. } => vec![key_for(ALICE, &person(ALICE), 1)],
        SpaceOp::Grant { grantee, .. } => vec![key_for(ALICE, grantee, 1)],
        SpaceOp::Rekey { .. } => bed.keys_of(ALICE, 2),
        SpaceOp::Revoke { .. } | SpaceOp::History { .. } => Vec::new(),
    }
}

/// Bob and Carol are taken out while nothing else about the keys is as it should be: the space has had several keys or
/// one, nobody can make a new one now, and no public key can be read. Each removal counts at once.
#[test]
fn a_removal_works_whatever_the_key_epoch() {
    for newest in 1..=4 {
        let mut bed = Bed::new(HistoryMode::Full);
        bed.lets_in(person(BOB), SpaceRole::Editor);
        bed.lets_in(person(CAROL), SpaceRole::Editor);
        for _ in 1..newest {
            bed.gets_a_key(UpTo::Nothing);
        }
        // Carol wrote entry 7 and left the team. The key that Alice's laptop has just made names an older entry.
        bed.moves_the_head(CAROL, 7);
        bed.team.leaves(CAROL, bed.now);
        let key = rekey(newest + 1, UpTo::Nothing, bed.team.place());
        let refused = bed.is_refused(ALICE, key, &bed.keys_of(ALICE, newest + 1));
        assert_eq!(refused, Refused::Names(NameAnother::AtLeast(point(7))));
        bed.book.unreadable = [ALICE, BOB, CAROL].map(person).into();

        for gone in [BOB, CAROL] {
            let writes = bed.does(ALICE, revoke(person(gone)), &[]);
            let drops = Write::DropKeys {
                to: person(gone),
                through: epoch(newest),
            };
            assert!(writes.contains(&drops), "{writes:?}");
            let now = at(bed.now);
            let fetches = may_fetch(&asks(gone), &bed.list, &bed.team.state, now);
            assert!(matches!(fetches, Err(NoRight)), "{gone} after key {newest}");
            let his = |to: &KeyFor| *to == KeyFor::Somebody(person(gone));
            assert!(!bed.rows.keys().any(|(_, to)| his(to)));
        }
        // The key is still the old one, so whoever stays goes on with it until the new one is there.
        assert_eq!(key_of_head(&bed.list, epoch(newest)), KeyOfHead::Newest);
    }
}

/// The answer to a change gets lost, and the laptop sends it again a day later, after others have changed the list too.
#[test]
fn a_change_that_is_sent_again_is_there_once() {
    let mut bed = Bed::before();
    let mut sent = Vec::new();
    for op in one_of_each(&bed) {
        let keys = right_keys(&bed, &op);
        let entry = bed.entry(ALICE, op);
        let added = Added {
            seq: entry.seq,
            hash: entry.hash,
            time: at(bed.now),
        };
        bed.stores(ALICE, &entry, &keys);
        sent.push((entry, keys, added));
        for (entry, keys, added) in &sent {
            bed.now += 1;
            match bed.sends(ALICE, entry, keys) {
                Ok(Outcome::Already(there)) => assert_eq!(there, *added),
                other => panic!("{entry:?}: {other:?}"),
            }
        }
    }
}

/// An answer that says "it is there" must not go to somebody who only knows the entry.
#[test]
fn only_the_signer_hears_that_his_entry_is_there() {
    let mut bed = Bed::new(HistoryMode::Full);
    let entry = bed.entry(ALICE, grant(person(BOB), SpaceRole::Viewer));
    bed.stores(ALICE, &entry, &[key_for(ALICE, &person(BOB), 1)]);
    let again = bed.sends(DAVE, &entry, &[]);
    assert!(matches!(again, Err(Refused::OtherSigner)), "{again:?}");
}

/// Two managers change the list at the same time. The second one hears what the newest entry is.
#[test]
fn a_change_after_an_older_entry_hears_of_the_newest() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Manager);
    let late = bed.entry(BOB, revoke(person(ALICE)));
    bed.lets_in(person(CAROL), SpaceRole::Viewer);
    let head = bed.list.chain_head().expect("a space");
    let refused = bed
        .sends(BOB, &late, &[])
        .expect_err("the list has gone on");
    assert_eq!(
        refused,
        Refused::OtherEntry {
            seq: head.seq,
            hash: head.hash,
        }
    );
    assert_eq!(refused.code(), Code::Conflict);
}

/// The hash beside the bytes of an entry is a claim. Whoever writes the hash of an old entry there does not hear that
/// his change was taken.
#[test]
fn a_borrowed_hash_is_no_repeat() {
    let mut bed = Bed::new(HistoryMode::Full);
    let old = bed.entry(ALICE, grant(person(BOB), SpaceRole::Viewer));
    let mut forged = bed.entry(ALICE, grant(person(BOB), SpaceRole::Manager));
    bed.stores(ALICE, &old, &[key_for(ALICE, &person(BOB), 1)]);
    forged.hash = old.hash;
    let refused = bed.sends(ALICE, &forged, &[]);
    assert!(
        matches!(refused, Err(Refused::OtherEntry { .. })),
        "{refused:?}"
    );
}

/// The credential of an app may be good for a new key and nothing else. That is asked by the name of the message.
#[test]
fn an_entry_comes_only_with_its_own_message() {
    let messages = [
        Verb::SpaceCreate,
        Verb::GrantSet,
        Verb::GrantRevoke,
        Verb::SpaceKeyRotate,
        Verb::SpaceHistorySet,
        Verb::SpaceChainGet,
    ];
    let mut bed = Bed::before();
    for op in one_of_each(&bed) {
        let keys = right_keys(&bed, &op);
        let name = op.name();
        let entry = bed.entry(ALICE, op);
        for verb in messages {
            let said = bed.sends_as(asks(ALICE), verb, &entry, &keys);
            if verb == message_of(name) {
                assert!(matches!(said, Ok(Outcome::Taken(_))), "{name}: {said:?}");
            } else {
                let refused = Refused::OtherMessage(name);
                assert_eq!(said.expect_err("another message"), refused);
            }
        }
        bed.stores(ALICE, &entry, &keys);
    }
}

/// Alice manages two spaces. Her entry for the one is not taken for the other.
#[test]
fn an_entry_does_not_count_for_another_space() {
    let bed = Bed::new(HistoryMode::Full);
    let entry = bed.entry_in(OTHER_SPACE, ALICE, grant(person(BOB), SpaceRole::Manager));
    let said = bed.sends(ALICE, &entry, &[key_for(ALICE, &person(BOB), 1)]);
    assert_eq!(said.expect_err("another space"), Refused::OtherSpace);
}

/// Bob found an entry that Alice signed and never sent.
#[test]
fn an_entry_is_sent_by_its_signer() {
    let bed = Bed::new(HistoryMode::Full);
    let entry = bed.entry(ALICE, grant(person(BOB), SpaceRole::Manager));
    let keys = [key_for(ALICE, &person(BOB), 1)];
    let her_other_device = Asker {
        with: With::Device(device(77)),
        ..asks(ALICE)
    };
    let of_another_account = Asker {
        account: AccountId::from_bytes([0xbb; 16]),
        ..asks(ALICE)
    };
    let verb = Verb::GrantSet;
    for (by, refused) in [
        (asks(BOB), Refused::OtherSigner),
        (her_other_device, Refused::OtherSigner),
        // He does not even hear that the space is there.
        (of_another_account, Refused::NoSpace),
    ] {
        let said = bed.sends_as(by, verb, &entry, &keys);
        assert_eq!(said.expect_err("not his"), refused, "{by:?}");
    }
    let said = bed.sends_as(asks(ALICE), verb, &entry, &keys);
    assert!(matches!(said, Ok(Outcome::Taken(_))), "{said:?}");
}

/// Everything but the first entry needs a space.
#[test]
fn a_change_of_no_space_is_refused() {
    let bed = Bed::before();
    for op in one_of_each(&bed).into_iter().skip(1) {
        let refused = bed.is_refused(ALICE, op, &[]);
        assert_eq!(refused, Refused::NoSpace);
        assert_eq!(refused.code(), Code::NotFound);
    }
}

/// Nobody can see here when he leaves his own company, so he is not let in. The rules of the list would allow it.
#[test]
fn nobody_of_another_account_is_let_in() {
    let bed = Bed::new(HistoryMode::Full);
    let guest = Grantee::External {
        account: AccountId::from_bytes([0xbb; 16]),
        member: MemberId::from_bytes([7; 16]),
    };
    for role in [SpaceRole::Viewer, SpaceRole::Editor, SpaceRole::Manager] {
        let refused = bed.is_refused(ALICE, grant(guest, role), &[key_for(ALICE, &guest, 1)]);
        assert_eq!(refused, Refused::OtherAccount);
    }
}

/// The rules of `azlin_spaces` are asked, with the team as it is now.
#[test]
fn a_member_without_the_right_changes_nothing() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    let bobs = grant(person(DAVE), SpaceRole::Viewer);
    let refused = bed.is_refused(BOB, bobs, &[key_for(BOB, &person(DAVE), 1)]);
    let not_a_manager = SpaceRefusal::NotAManager {
        op: SpaceOpName::Grant,
    };
    assert_eq!(refused, Refused::List(not_a_manager));
    // Carol manages the space and is taken out of the team. Her laptop still has a credential for some hours.
    bed.lets_in(person(CAROL), SpaceRole::Manager);
    let hers = bed.entry(CAROL, revoke(person(BOB)));
    assert!(bed.sends(CAROL, &hers, &[]).is_ok());
    bed.team.leaves(CAROL, bed.now);
    let refused = bed.sends(CAROL, &hers, &[]).expect_err("she is out");
    assert_eq!(refused, Refused::List(SpaceRefusal::SignerNotActive));
}

/// The rows of a change: nothing of it is missing, and the row of the space comes with each.
#[test]
fn a_change_writes_all_its_rows() {
    let mut bed = Bed::before();
    for op in one_of_each(&bed) {
        let (keys, name) = (right_keys(&bed, &op), op.name());
        let team = bed.team.place();
        let writes = bed.does(ALICE, op, &keys);
        let head = bed.list.chain_head().expect("a space");
        let Some(Write::Entry {
            added,
            actor,
            team: place,
            ..
        }) = writes.first()
        else {
            panic!("{name}: no entry in {writes:?}");
        };
        assert_eq!((added.seq, added.hash, *place), (head.seq, head.hash, team));
        assert_eq!((actor.account, actor.member), (ACCOUNT, member(ALICE)));
        let row = bed.list.row().expect("a space");
        assert!(writes.contains(&Write::Space(row)), "{name}: {writes:?}");
        let written = writes.iter().filter(|write| matches!(write, Write::Key(_)));
        assert_eq!(written.count(), keys.len(), "{name}");
        let grants = writes
            .iter()
            .filter(|write| matches!(write, Write::Grant(_)));
        let changes_a_right = match name {
            SpaceOpName::Create | SpaceOpName::Grant | SpaceOpName::Revoke => 1,
            SpaceOpName::Rekey | SpaceOpName::History => 0,
        };
        assert_eq!(grants.count(), changes_a_right, "{name}");
    }
}

/// A refused change leaves the list as it was, because the changed list is a new one.
#[test]
fn a_change_without_its_key_changes_nothing() {
    let bed = Bed::new(HistoryMode::Full);
    let before = bed.list.state_hash();
    let refused = bed.is_refused(ALICE, grant(person(BOB), SpaceRole::Viewer), &[]);
    let missing = KeyRefused::NoneFor {
        to: person(BOB),
        epoch: epoch(1),
    };
    assert_eq!(refused, Refused::Key(missing));
    assert_eq!(bed.list.state_hash(), before);
}

/// Carol wrote entries 3 and 5, Bob entry 6, and Carol leaves. A new key that names an entry before 5 would throw away
/// what she wrote honestly, and everything after it with it.
#[test]
fn a_new_key_names_the_last_work_of_whoever_left() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    bed.lets_in(person(CAROL), SpaceRole::Editor);
    for (by, number) in [(ALICE, 1), (CAROL, 3), (CAROL, 5), (BOB, 6)] {
        bed.moves_the_head(by, number);
    }
    let key = |bed: &Bed, after| rekey(2, after, bed.team.place());
    // While she is there, the key may name an older entry: what comes after it still counts.
    let early = bed.tries(
        ALICE,
        key(&bed, UpTo::Entry(point(1))),
        &bed.keys_of(ALICE, 2),
    );
    assert!(matches!(early, Ok(Outcome::Taken(_))), "{early:?}");
    bed.team.leaves(CAROL, bed.now);
    for before in [UpTo::Nothing, UpTo::Entry(point(1)), UpTo::Entry(point(3))] {
        let refused = bed.is_refused(ALICE, key(&bed, before), &bed.keys_of(ALICE, 2));
        assert_eq!(refused, Refused::Names(NameAnother::AtLeast(point(5))));
        assert_eq!(refused.code(), Code::Conflict);
    }
    for enough in [5, 6] {
        let after = UpTo::Entry(point(enough));
        let said = bed.tries(ALICE, key(&bed, after), &bed.keys_of(ALICE, 2));
        assert!(matches!(said, Ok(Outcome::Taken(_))), "{enough}: {said:?}");
    }
}

/// The laptop had not read that Carol left when it made the key. With the place that it names her later entries would
/// count for ever.
#[test]
fn a_new_key_does_not_name_a_place_before_a_removal() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), SpaceRole::Editor);
    let before = bed.team.place();
    bed.team.leaves(CAROL, bed.now);
    let keys = bed.keys_of(ALICE, 2);
    let refused = bed.is_refused(ALICE, rekey(2, UpTo::Nothing, before), &keys);
    let taken_out = SpaceRefusal::TakenOutAfterThePlace {
        named: before,
        taken_out: bed.team.place(),
    };
    assert_eq!(refused, Refused::List(taken_out));
    assert_eq!(refused.code(), Code::Conflict);
}

/// The group forgets old moves. It then says so, and does not guess that nobody lost anything.
#[test]
fn a_new_key_names_no_entry_from_before_the_memory() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.all_from = EntryNumber::new(50).expect("a number from 1 on");
    bed.moves_the_head(ALICE, 50);
    let place = bed.team.place();
    let old = rekey(2, UpTo::Entry(point(7)), place);
    let refused = bed.is_refused(ALICE, old, &bed.keys_of(ALICE, 2));
    assert!(
        matches!(refused, Refused::Names(NameAnother::Forgotten { .. })),
        "{refused:?}"
    );
    // An entry that nobody ever wrote is not taken either.
    let unknown = rekey(2, UpTo::Entry(point(60)), place);
    let refused = bed.is_refused(ALICE, unknown, &bed.keys_of(ALICE, 2));
    assert_eq!(refused, Refused::Names(NameAnother::NotInTheLog(point(60))));
}

/// An account has one root space.
#[test]
fn a_second_root_space_is_refused() {
    let mut bed = Bed::before();
    let root = SpaceOp::Create {
        kind: azlin_spaces::SpaceKind::Root,
        history: HistoryMode::Full,
        first_manager: member(ALICE),
        key_id: azlin_seams::KeyId::from_bytes([1; 32]),
    };
    let keys = [key_for(ALICE, &person(ALICE), 1)];
    let first = bed.tries(ALICE, root.clone(), &keys);
    assert!(matches!(first, Ok(Outcome::Taken(_))), "{first:?}");
    bed.root = RootSpace::There;
    let second = bed.is_refused(ALICE, root, &keys);
    assert_eq!(second, Refused::List(SpaceRefusal::RootExists));
}

/// A log of the team that has no entry here was not read. It does not mean that nobody is in the team.
#[test]
fn a_team_that_was_not_read_is_no_refusal_for_good() {
    let empty = TeamState::empty(ACCOUNT, azlin_seams::AccountKind::Team);
    let account = Account::new(&empty, &device(ALICE), RootSpace::There, at(3_000));
    let refused = Refused::from(account.err().expect("no entry"));
    assert_eq!(refused, Refused::NotKnown(Missing::Team));
    assert_eq!(refused.code(), Code::RetryAfter);
}

/// A head that was sealed with an old key hears which one counts.
#[test]
fn a_head_with_an_old_key_hears_of_the_new_one() {
    let mut bed = Bed::before();
    assert_eq!(key_of_head(&bed.list, epoch(1)), KeyOfHead::NoSpace);
    bed.does(
        ALICE,
        create(HistoryMode::Full),
        &[key_for(ALICE, &person(ALICE), 1)],
    );
    bed.gets_a_key(UpTo::Nothing);
    let newest = epoch(2);
    assert_eq!(key_of_head(&bed.list, newest), KeyOfHead::Newest);
    for other in [1, 3] {
        let answer = key_of_head(&bed.list, epoch(other));
        assert_eq!(answer, KeyOfHead::Other { newest });
    }
}

/// Every refusal has a status and a name that a program can read.
#[test]
fn every_refusal_can_be_told() {
    let all = [
        Refused::OtherSpace,
        Refused::OtherMessage(SpaceOpName::Create),
        Refused::OtherSigner,
        Refused::NoSpace,
        Refused::OtherEntry {
            seq: ChainSeq::MIN,
            hash: Hash48::ZERO,
        },
        Refused::OtherAccount,
        Refused::List(SpaceRefusal::LastManager),
        Refused::Names(NameAnother::AtLeast(point(1))),
        Refused::Key(KeyRefused::NotNeeded { epoch: epoch(1) }),
        Refused::NotKnown(Missing::Writer),
    ];
    for refused in &all {
        assert_eq!(refusal_defects(refused), Vec::<&str>::new(), "{refused}");
    }
}

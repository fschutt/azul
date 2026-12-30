//! Which changes of a member list are taken, and what each one writes.

use azlin_contract::ReadOnlyWhy;
use azlin_regbase::AccountKind;
use azlin_seams::KeyId;
use azlin_space_log::{EntryNumber, UpTo};
use azlin_spaces::{GrantRole, Grantee, HistoryDays, HistoryMode, Keep, SpaceKind, SpaceOp};
use azlin_wire::refuse::{Conflict, Lost};
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use super::bed::*;
use super::fetch::NoRight;
use super::heads::{key_of_head, KeyOfHead};
use super::keys::KeyRefused;
use super::*;
use crate::apply::{refusal_defects, Code};
use crate::check::{AccountSays, Places};
use crate::digest::registry_digest;
use crate::dispatch::sync::shares::{SpacesFull, SPACES_OF_ALL, SPACES_OF_ONE};
use crate::dispatch::Answer;
use crate::entries::{EntryKey, LogOf};
use crate::error::StoreError;
use crate::events::from_changes::from_changes;
use crate::events::{Audience, EventKind, EventSubject};
use crate::rows::{AccountState, Holds};
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf};
use crate::store::{Change, RegistryRead as _};
use crate::sync_rows::{AccountUses, Person, PersonRow, SyncFact, SyncRow, SyncRowKey};
use crate::testkit::{FaultyRead, Fixture};

/// Changes that Alice makes one after the other, each with the keys that it needs.
fn one_of_each(bed: &Bed) -> Vec<(SpaceOp, Vec<WrappedKey>)> {
    let to_all = [ALICE, BOB].map(|n| bed.key_for(&person(n), 2));
    vec![
        (
            create(HistoryMode::Full),
            vec![bed.key_for(&person(ALICE), 1)],
        ),
        (
            grant(person(BOB), GrantRole::Editor),
            vec![bed.key_for(&person(BOB), 1)],
        ),
        (
            rekey(2, UpTo::Nothing),
            to_all.into_iter().chain([link(1)]).collect(),
        ),
        (
            SpaceOp::History {
                mode: HistoryMode::Forward,
            },
            Vec::new(),
        ),
        (revoke(person(BOB)), Vec::new()),
    ]
}

/// Bob and Carol are taken out while nothing else about the keys is as it should be: the space has had one key or several, and nobody can make a
/// new one now. Each removal counts at once.
#[test]
fn a_removal_works_whatever_the_key_epoch() {
    for newest in 1..=4 {
        let mut bed = Bed::new(HistoryMode::Full);
        for n in [BOB, CAROL] {
            bed.lets_in(person(n), GrantRole::Editor);
        }
        for _ in 1..newest {
            bed.gets_a_key(UpTo::Nothing);
        }
        // Carol wrote entry 7 and left the team. The key that Alice's laptop has just made names an older entry.
        bed.moves_the_head(CAROL, 7);
        bed.leaves(CAROL);
        let keys = bed.keys_of(newest + 1);
        let refused = bed.is_refused(ALICE, rekey(newest + 1, UpTo::Nothing), keys);
        assert_eq!(refused, Refused::NamesOldFiles(no_head()));

        for gone in [BOB, CAROL] {
            let whose = person(gone);
            assert!(bed.numbers_for(&whose).contains(&newest));
            bed.does(ALICE, revoke(whose), Vec::new());
            assert_eq!(
                bed.numbers_for(&whose),
                Vec::<u32>::new(),
                "{gone}, {newest}"
            );
            assert!(matches!(bed.may_fetch(gone), Err(NoRight)));
        }
        // The key is still the old one, so whoever stays goes on with it until the new one is there.
        let counts = key_of_head(&bed.reg, &account(), &SPACE, epoch(newest));
        assert_eq!(counts, Ok(KeyOfHead::Newest));
    }
}

/// The rows of a change say all that the list says, after each kind of change.
#[test]
fn a_change_writes_everything_that_follows_from_it() {
    let mut bed = Bed::before();
    for (op, keys) in one_of_each(&bed) {
        let what = format!("{op:?}");
        bed.does(ALICE, op, keys);
        let list = bed.list();
        let head = list.chain_head().expect("a first entry");
        let entry = EntryKey {
            log: LogOf::Space(SPACE),
            seq: head.seq,
        };
        let entry = bed.reg.log_entry(&account(), &entry);
        assert_eq!(
            entry.map(|row| row.map(|row| row.hash)),
            Ok(Some(head.hash))
        );

        let now = bed.row(SpaceRowKey::Of(SPACE, SpacePart::Now));
        let row = list.row().expect("a space");
        assert_eq!(now, Some(SpaceFact::Now(row)), "{what}");
        for right in list.grants() {
            let key = SpaceRowKey::Of(SPACE, SpacePart::Grant(right.grantee));
            let row = Some(SpaceFact::Grant(SPACE, right.clone()));
            assert_eq!(bed.row(key), row, "{what}");
        }
    }
    assert_eq!(bed.numbers_for(&person(ALICE)), [1, 2]);
    assert_eq!(bed.numbers_for(&person(BOB)), Vec::<u32>::new());
}

/// The answer to a change gets lost, and the laptop sends it again later, after others have changed the list too.
#[test]
fn a_change_that_is_sent_again_is_there_once() {
    let mut bed = Bed::before();
    let mut orders = Vec::new();
    for (op, keys) in one_of_each(&bed) {
        let cmd = sent(&op, bed.entry(ALICE, op.clone()), keys);
        let added = bed.gives(&cmd).expect("the change is right");
        assert_eq!(added.again, Again::Now);
        orders.push((cmd, added));
        let rows = registry_digest(&bed.reg).expect("a registry that answers");
        for (cmd, added) in &orders {
            let again = Added {
                again: Again::Already,
                ..*added
            };
            assert_eq!(bed.gives(cmd), Ok(again));
        }
        assert_eq!(registry_digest(&bed.reg), Ok(rows));
    }
}

/// Two managers change the list at the same time. The second one hears what the newest entry is.
#[test]
fn a_change_after_an_older_entry_hears_of_the_newest() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.makes_a_manager(BOB);
    let op = revoke(person(DAVE));
    let late = bed.entry(BOB, op.clone());
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    let head = bed.list().chain_head().expect("a space");
    let newest = Refused::NotNewest {
        seq: head.seq,
        hash: head.hash,
    };
    assert_eq!(newest.code(), Code::Conflict);
    assert_eq!(bed.sends(&op, late, Vec::new()), Err(newest));
}

/// An app may be allowed to give a space a new key and nothing else. That is asked by the name of the message.
#[test]
fn an_entry_comes_only_with_its_own_message() {
    let mut bed = Bed::before();
    for (op, keys) in one_of_each(&bed) {
        let own = sent(&op, bed.entry(ALICE, op.clone()), keys.clone());
        for message in MESSAGES {
            if message != own.message {
                let other = Sent {
                    message,
                    ..own.clone()
                };
                assert_eq!(bed.gives(&other), Err(Refused::OtherMessage), "{other:?}");
            }
        }
        bed.does(ALICE, op, keys);
    }
}

/// Alice manages two spaces. Her entry for the one is not taken for the other.
#[test]
fn an_entry_does_not_count_for_another_space() {
    let mut bed = Bed::new(HistoryMode::Full);
    let op = grant(person(BOB), GrantRole::Manager);
    let entry = bed.entry_in(OTHER_SPACE, ALICE, op.clone(), bed.team_place());
    let keys = vec![bed.key_for(&person(BOB), 1)];
    assert_eq!(bed.sends(&op, entry, keys), Err(Refused::OtherSpace));
}

/// Somebody has the number of a space from a link, and makes a space with the same number in his own account.
#[test]
fn the_number_of_a_space_belongs_to_one_account() {
    let there = Bed::new(HistoryMode::Full);
    let Some(SpaceFact::Now(mut row)) = there.row(SpaceRowKey::Of(SPACE, SpacePart::Now)) else {
        panic!("a space without its row");
    };
    let mut bed = Bed::before();
    row.account = AccountId::from_bytes([0xbb; 16]);
    bed.commits(&[Change::PutSpaceRow(SpaceRowOf {
        account: row.account,
        fact: SpaceFact::Now(row),
    })]);
    let keys = vec![bed.key_for(&person(ALICE), 1)];
    let refused = bed.is_refused(ALICE, create(HistoryMode::Full), keys);
    assert_eq!(refused, Refused::NumberTaken);
}

/// Everything but the first entry needs a space.
#[test]
fn a_change_of_no_space_is_refused() {
    let mut bed = Bed::before();
    for (op, keys) in one_of_each(&bed).into_iter().skip(1) {
        assert_eq!(bed.is_refused(ALICE, op, keys), Refused::NoSpace);
    }
}

/// Nobody can see here when he leaves his own company, so he is not let in. The rules of the list would allow it.
#[test]
fn nobody_of_another_account_is_let_in() {
    let mut bed = Bed::new(HistoryMode::Full);
    let guest = Grantee::External {
        account: AccountId::from_bytes([0xbb; 16]),
        member: member(7),
    };
    for role in [GrantRole::Viewer, GrantRole::Editor, GrantRole::Manager] {
        let key = wrapped(WrapKind::SpaceKey, KeyId::from_bytes([7; 32]), 1);
        let refused = bed.is_refused(ALICE, grant(guest, role), vec![key]);
        assert_eq!(refused, Refused::OtherAccount);
    }
}

/// In a private space of a family the owner of the account sees that it is there and no more. A company has nothing like it.
#[test]
fn a_private_space_needs_a_family() {
    for kind in [
        AccountKind::Personal,
        AccountKind::Family,
        AccountKind::Team,
        AccountKind::Business,
    ] {
        let mut bed = Bed::alone(kind);
        let op = create_a(SpaceKind::PrivateMember, HistoryMode::Full);
        let keys = vec![bed.key_for(&person(ALICE), 1)];
        let said = bed.tries(ALICE, op, keys);
        match kind {
            AccountKind::Family => assert!(said.is_ok(), "{said:?}"),
            AccountKind::Personal | AccountKind::Team | AccountKind::Business => {
                assert_eq!(said, Err(Refused::NotAFamily), "{kind:?}");
            }
        }
    }
}

/// A program on Bob's laptop makes one space after the other, and each one leaves its rows for good. After 10,000 the servers take no more from him, and
/// Alice still makes hers. When the people of the account have made 100,000 together, nobody makes one more.
#[test]
fn nobody_makes_spaces_without_end() {
    let mut bed = Bed::before();
    let number = |n: u8| SpaceId::from_bytes([n; 16]);
    let first = bed.begins_a_space(BOB, number(0xb1));
    assert!(first.is_ok(), "{first:?}");
    let bob = Person::Member {
        account: account(),
        member: member(BOB),
    };
    let made = |bed: &Bed, key| match bed.reg.sync_row(&account(), &key) {
        Ok(Some(row)) => row.fact,
        other => panic!("no such row: {other:?}"),
    };
    let one = PersonRow {
        spaces: 1,
        ..PersonRow::new(bob)
    };
    assert_eq!(made(&bed, SyncRowKey::Person(bob)), SyncFact::Person(one));
    let all = AccountUses {
        spaces: 1,
        ..AccountUses::NOTHING
    };
    assert_eq!(made(&bed, SyncRowKey::Account), SyncFact::Account(all));

    let has_made = |bed: &mut Bed, fact| {
        let account = account();
        bed.commits(&[Change::PutSyncRow(SyncRow { account, fact })]);
    };
    let spaces = SPACES_OF_ONE - 1;
    has_made(&mut bed, SyncFact::Person(PersonRow { spaces, ..one }));
    let last = bed.begins_a_space(BOB, number(0xb2));
    assert!(last.is_ok(), "{last:?}");
    let before = registry_digest(&bed.reg);
    let one_more = bed.begins_a_space(BOB, number(0xb3));
    assert_eq!(one_more, Err(Refused::SpacesFull(SpacesFull::OfOne)));
    assert_eq!(registry_digest(&bed.reg), before);
    let hers = bed.begins_a_space(ALICE, number(0xa1));
    assert!(hers.is_ok(), "{hers:?}");

    let spaces = SPACES_OF_ALL;
    has_made(&mut bed, SyncFact::Account(AccountUses { spaces, ..all }));
    let no_more = bed.begins_a_space(ALICE, number(0xa2));
    assert_eq!(no_more, Err(Refused::SpacesFull(SpacesFull::OfAll)));
}

/// An account has one root space, and the row that says which one it is comes with it.
#[test]
fn a_second_root_space_is_refused() {
    let mut bed = Bed::before();
    let op = create_a(SpaceKind::Root, HistoryMode::Full);
    let key = bed.key_for(&person(ALICE), 1);
    bed.does(ALICE, op.clone(), vec![key.clone()]);
    let root = bed.row(SpaceRowKey::Root);
    assert_eq!(root, Some(SpaceFact::Root(SPACE)));

    let entry = bed.entry_in(OTHER_SPACE, ALICE, op.clone(), bed.team_place());
    let second = Sent {
        space: OTHER_SPACE,
        ..sent(&op, entry, vec![key])
    };
    let said = bed.gives(&second);
    let none = Places {
        space: None,
        ..bed.places()
    };
    assert_eq!(said, Err(Refused::ReadOn(none)));
}

/// The rules of `azlin_spaces` are asked, with the team as it is now.
#[test]
fn a_member_without_the_right_changes_nothing() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let no_right = Refused::List(ListSays::Role);
    for n in [BOB, DAVE] {
        let keys = vec![bed.key_for(&person(CAROL), 1)];
        let op = grant(person(CAROL), GrantRole::Viewer);
        assert_eq!(bed.is_refused(n, op, keys), no_right);
        assert_eq!(
            bed.is_refused(n, revoke(person(ALICE)), Vec::new()),
            no_right
        );
        let keys = bed.keys_of(2);
        assert_eq!(bed.is_refused(n, rekey(2, UpTo::Nothing), keys), no_right);
    }
    // Whoever wants to go can.
    bed.does(BOB, revoke(person(BOB)), Vec::new());
}

/// Carol manages the space and leaves the team. Her laptop still has a credential for some hours.
#[test]
fn whoever_left_the_team_changes_nothing() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.makes_a_manager(CAROL);
    bed.leaves(CAROL);
    let refused = bed.is_refused(CAROL, revoke(person(ALICE)), Vec::new());
    assert_eq!(refused, Refused::List(ListSays::Signature));
}

/// Bob writes an entry in Alice's name and signs it himself.
#[test]
fn nobody_signs_for_somebody_else() {
    let mut bed = Bed::new(HistoryMode::Full);
    let op = grant(person(BOB), GrantRole::Manager);
    let mut entry = bed.entry(ALICE, op.clone());
    entry.signatures = bed.entry(BOB, op.clone()).signatures;
    let keys = vec![bed.key_for(&person(BOB), 1)];
    let said = bed.sends(&op, entry, keys);
    assert_eq!(said, Err(Refused::List(ListSays::Signature)));
}

/// Bob is let in without the key. He would see a space in which he can open nothing.
#[test]
fn a_change_without_its_key_changes_nothing() {
    let mut bed = Bed::new(HistoryMode::Full);
    let before = registry_digest(&bed.reg);
    let refused = bed.is_refused(ALICE, grant(person(BOB), GrantRole::Viewer), Vec::new());
    let his = bed.key_of(&person(BOB)).expect("a key of his own");
    let missing = no_key_for(&person(BOB), his, 1);
    assert_eq!(refused, Refused::Key(missing));
    assert_eq!(registry_digest(&bed.reg), before);
}

/// Alice's laptop makes a new key and has not heard that the group has got one meanwhile. It is told to read on, and not that its message is
/// wrong.
#[test]
fn a_change_that_was_made_before_somebody_got_a_new_key_is_made_again() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Editor);
    let (old_keys, read) = (bed.keys_of(2), bed.team_place());
    bed.gives_a_group_its_key(SALES, 2);
    let op = rekey(2, UpTo::Nothing);
    let entry = bed.entry_in(SPACE, ALICE, op.clone(), read);
    let said = bed.sends(&op, entry, old_keys.clone());
    assert_eq!(said, Err(Refused::ReadOn(bed.places())));
    // Whoever has read everything and brings the old key all the same made a mistake.
    let refused = bed.is_refused(ALICE, op.clone(), old_keys);
    let old = KeyRefused::NotNeeded { epoch: epoch(2) };
    assert_eq!(refused, Refused::Key(old));
    let keys = bed.keys_of(2);
    bed.does(ALICE, op, keys);
}

/// Carol left the group and nobody has made its new key yet. The space gets a new one all the same, and none is sealed to the old key of the
/// group, which Carol still has.
#[test]
fn a_group_whose_key_is_due_does_not_stop_a_new_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Editor);
    let old = bed.key_for(&team_of(SALES), 2);
    bed.puts(CAROL, SALES, false);
    let mut keys = bed.keys_of(2);
    let right = keys.clone();
    keys.push(old);
    let refused = bed.is_refused(ALICE, rekey(2, UpTo::Nothing), keys);
    assert_eq!(refused, Refused::ReadOn(bed.places()));
    bed.does(ALICE, rekey(2, UpTo::Nothing), right);
    assert_eq!(bed.numbers_for(&team_of(SALES)), [1]);
}

/// Carol wrote entries 3 and 5, Bob entry 6, and Carol leaves. A new key that names an entry before 5 would throw away what she wrote honestly,
/// and everything after it with it.
#[test]
fn a_new_key_names_the_last_work_of_whoever_left() {
    let mut bed = Bed::new(HistoryMode::Full);
    for n in [BOB, CAROL] {
        bed.lets_in(person(n), GrantRole::Editor);
    }
    for (by, number) in [(ALICE, 1), (CAROL, 3), (CAROL, 5), (BOB, 6)] {
        bed.moves_the_head(by, number);
    }
    // While she is there, the key may name an older entry: what comes after it still counts.
    bed.gets_a_key(UpTo::Entry(point(1)));
    bed.leaves(CAROL);
    let keys = bed.keys_of(3);
    for before in [1, 3] {
        let op = rekey(3, UpTo::Entry(point(before)));
        let refused = bed.is_refused(ALICE, op, keys.clone());
        assert_eq!(refused, Refused::NamesOldFiles(no_head()), "{before}");
    }
    bed.does(ALICE, rekey(3, UpTo::Entry(point(5))), keys);
}

/// The laptop had not read that Carol left when it made the key. With the place that it names her later entries would count for ever.
#[test]
fn a_new_key_does_not_name_a_place_before_a_removal() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), GrantRole::Editor);
    let before = bed.team_place();
    bed.leaves(CAROL);
    let op = rekey(2, UpTo::Nothing);
    let entry = bed.entry_in(SPACE, ALICE, op.clone(), before);
    let keys = bed.keys_of(2);
    let said = bed.sends(&op, entry, keys);
    assert_eq!(said, Err(Refused::ReadOn(bed.places())));
}

/// Bob let Dave in and is gone since. Whoever reads the list again does not ask today's team about Bob's entry.
#[test]
fn an_entry_counts_when_its_signer_is_gone() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.makes_a_manager(BOB);
    let key = sealed_by(BOB, bed.key_for(&person(DAVE), 1));
    bed.does(BOB, grant(person(DAVE), GrantRole::Viewer), vec![key]);
    let before = bed.list().state_hash();
    bed.leaves(BOB);
    assert_eq!(bed.list().state_hash(), before);
    assert!(bed.may_fetch(DAVE).is_ok());
}

/// Whoever may not read the space any more is not among its readers. So his own devices are told.
#[test]
fn whoever_is_taken_out_hears_it() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let op = revoke(person(BOB));
    let cmd = SpacesCmd::Change(sent(&op, bed.entry(ALICE, op.clone()), Vec::new()));
    let applied = bed.applies(&bed.reg, &NoMemory, &cmd);
    let changes = applied.expect("a registry that answers").changes;
    let events = from_changes(&bed.reg, &changes, Fixture::new().ctx(9, bed.now).index);
    let events = events.expect("a registry that answers");
    let hears = events.iter().any(|event| {
        event.kind == EventKind::Revoked
            && event.subject == EventSubject::Space(SPACE)
            && event.audience == Audience::MemberDevices(member(BOB))
    });
    assert!(hears, "{events:?}");
}

/// A company that has not paid can still take somebody out and close the door behind him. It lets nobody in.
#[test]
fn an_unpaid_account_takes_somebody_out() {
    let mut bed = Bed::new(HistoryMode::Full);
    let op = grant(person(BOB), GrantRole::Editor);
    let keys = vec![bed.key_for(&person(BOB), 1)];
    let bobs = sent(&op, bed.entry(ALICE, op.clone()), keys);
    let added = bed.gives(&bobs).expect("a right for Bob");
    let mut row = Fixture::new().account_row(account(), AccountKind::Team);
    row.state = AccountState::ReadOnly;
    let unpaid = Holds::empty().with(ReadOnlyWhy::Unpaid);
    row.holds = unpaid.expect("a reason that can be held");
    bed.commits(&[Change::PutAccount(row)]);

    // The answer to Bob's entry got lost, and Alice's laptop sends it once more. It stands there, whoever pays.
    let again = Again::Already;
    assert_eq!(bed.gives(&bobs), Ok(Added { again, ..added }));

    let op = grant(person(CAROL), GrantRole::Viewer);
    let keys = vec![bed.key_for(&person(CAROL), 1)];
    let cmd = sent(&op, bed.entry(ALICE, op.clone()), keys);
    let applied = bed.applies(&bed.reg, &NoMemory, &SpacesCmd::Change(cmd));
    let says = Refused::Account(AccountSays::ReadOnly(ReadOnlyWhy::Unpaid));
    let reply = applied.map(|applied| applied.reply);
    assert_eq!(reply, Ok(Answer::Spaces(SpacesReply::Refused(says))));

    bed.does(ALICE, revoke(person(BOB)), Vec::new());
    bed.gets_a_key(UpTo::Nothing);
}

/// The account says nothing about how long old versions stay. So the first number in a space is asked for a passkey, and not refused as "not known at
/// the moment", which would be true tomorrow as well.
#[test]
fn the_first_rule_about_old_versions_needs_a_passkey() {
    let mut bed = Bed::new(HistoryMode::Full);
    let days = HistoryDays::new(30).expect("a number of days");
    let op = SpaceOp::Keep(Keep::History { days });
    let refused = bed.is_refused(ALICE, op, Vec::new());
    assert_eq!(refused, Refused::List(ListSays::NoPasskey));
}

/// One server's disk fails for a moment, at whichever row. It gives the entry up and applies it again. A refusal would be an answer that the other
/// servers do not give, and from then on its member lists would be others than theirs.
#[test]
fn a_read_that_fails_is_no_refusal() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Editor);
    bed.moves_the_head(BOB, 2);
    let op = rekey(2, UpTo::Entry(point(2)));
    let entry = bed.entry(ALICE, op.clone());
    let cmd = SpacesCmd::Change(sent(&op, entry, bed.keys_of(2)));
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = bed.applies(&rows, &NoMemory, &cmd);
        if rows.calls() < nth {
            assert!(matches!(
                said.map(|applied| applied.reply),
                Ok(Answer::Spaces(SpacesReply::Added(_)))
            ));
            break;
        }
        let failed = ApplyError::Store(StoreError::Unavailable);
        assert_eq!(said.err(), Some(failed), "read {nth}");
        nth += 1;
    }
    assert!(nth > 5, "an entry is taken after {nth} reads");
}

/// The files of a space end with entry 5 again after a restore. Whoever wrote entry 9 and is gone since stops nobody.
#[test]
fn a_restore_forgets_who_wrote_the_entries_that_are_gone() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), GrantRole::Editor);
    for (by, number) in [(ALICE, 5), (CAROL, 9)] {
        bed.moves_the_head(by, number);
    }
    bed.leaves(CAROL);
    let end = UpTo::Entry(point(5));
    let keys = bed.keys_of(2);
    let refused = bed.is_refused(ALICE, rekey(2, end), keys.clone());
    assert_eq!(refused, Refused::NamesOldFiles(no_head()));
    let undone = heads::set_back(&bed.reg, account(), SPACE, &end);
    bed.commits(&undone.expect("a registry that answers"));
    bed.does(ALICE, rekey(2, end), keys);
}

/// Every refusal has a status and a name that a program can read.
#[test]
fn every_refusal_can_be_told() {
    for refused in every_refusal() {
        assert_eq!(refusal_defects(&refused), Vec::<&str>::new(), "{refused}");
        assert!(refused.spent_nothing(), "{refused}");
    }
}

/// A refusal says in its header how long the body behind it is, and a client takes an answer with another body for a broken one. So the two fit for each
/// refusal, and the status that the server counts is the one that the client hears.
#[test]
fn every_refusal_has_the_body_that_it_announces() {
    for refused in every_refusal() {
        let (says, body) = refused.told();
        assert_eq!(says.body().fits(body.len() as u64), Ok(()), "{refused}");
        assert_eq!(refused.code(), says.status(), "{refused}");
    }
}

/// Bob has no key for the device that wants to know what is missing. It hears for which space, and at which place, so that it can make this one key.
#[test]
fn a_refusal_names_the_key_that_is_missing() {
    let mut bed = Bed::new(HistoryMode::Full);
    let his = bed.key_of(&person(BOB)).expect("a key of his own");
    let refused = bed.is_refused(ALICE, grant(person(BOB), GrantRole::Viewer), Vec::new());
    let lost = Lost::NoWrap {
        of: KeyOf::Space { space: SPACE },
        place: WrapPlace {
            epoch: epoch(1),
            kind: WrapKind::SpaceKey,
            recipient: his,
        },
    };
    assert_eq!(refused.told(), (Conflict { with: lost }.into(), Vec::new()));
}

/// The largest number of an entry does not come back as the first one.
#[test]
fn the_last_number_of_an_entry_is_no_problem() {
    let bed = Bed::new(HistoryMode::Full);
    let mut last = point(1);
    last.number = EntryNumber::new(u64::MAX).expect("a number from 1 on");
    let undone = heads::set_back(&bed.reg, account(), SPACE, &UpTo::Entry(last));
    assert_eq!(undone, Ok(Vec::new()));
}

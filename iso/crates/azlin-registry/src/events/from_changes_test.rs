//! Each row that somebody has to hear of makes its event, and a row that says what it said before makes none.

use azlin_chain::{ChainId, Head};
use azlin_keys::{ChainSeq, KeyId, UnixTime};
use azlin_regbase::{DeviceId, LeaderTime, RecordNumber, RequestId};
use azlin_seams::{GroupId, Hash32, Hash48};
use azlin_spaces::{
    Deletes, GrantRole, GrantState, HistoryMode, LockRule, Payer, Source, SpaceKind,
};
use azlin_sync_node::WhichLog;
use azlin_wire::ids::{HeadHash, HeadNumber};
use azlin_wire::values::Envelope;
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use super::*;
use crate::damaged::{Called, Room, Whose as WhoseWrap, Word};
use crate::entries::EntryKey;
use crate::space_rows::KeyRow;
use crate::store::{MemRegistry, RegistryStore};
use crate::sync_rows::{KeptHeads, LogEndRow, SpaceSync};
use crate::testkit::FaultyRead;

const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const CARLS: AccountId = AccountId::from_bytes([2; 16]);
const PHOTOS: SpaceId = SpaceId::from_bytes([5; 16]);
const BOB: MemberId = MemberId::from_bytes([7; 16]);
const CARL: MemberId = MemberId::from_bytes([8; 16]);
const AT: LogIndex = LogIndex::new(41);

const GUEST: Grantee = Grantee::External {
    account: CARLS,
    member: CARL,
};

fn epoch(number: u32) -> Epoch {
    Epoch::new(number).unwrap()
}

fn of_photos(fact: SpaceFact) -> Change {
    Change::PutSpaceRow(SpaceRowOf {
        account: ANNA,
        fact,
    })
}

fn photos(key: u32) -> Change {
    of_photos(SpaceFact::Now(SpaceRow {
        space: PHOTOS,
        account: ANNA,
        kind: SpaceKind::Shared,
        key_epoch: epoch(key),
        history: HistoryMode::Full,
        chain_head: Head {
            chain: ChainId::space(PHOTOS),
            seq: ChainSeq::new(3),
            hash: Hash48::from_bytes([7; 48]),
        },
        created_by: BOB,
        archived_at: None,
        history_days: None,
        new_objects: LockRule::None,
    }))
}

fn right(grantee: Grantee, role: GrantRole, state: GrantState) -> Change {
    of_photos(SpaceFact::Grant(
        PHOTOS,
        Grant {
            grantee,
            role,
            cap_bytes: None,
            payer: Payer::Owner,
            deletes: Deletes::WithinTheLimits,
            source: Source::Chain(ChainSeq::new(2)),
            state,
            added_at: UnixTime::from_secs(1),
            removed_at: None,
        },
    ))
}

fn key(to: KeyFor, number: u32) -> Change {
    key_that_is(to, number, Called::Never)
}

fn key_that_is(to: KeyFor, number: u32, called: Called) -> Change {
    let key = WrappedKey {
        kind: WrapKind::SpaceKey,
        epoch: epoch(number),
        recipient: KeyId::from_bytes([3; 32]),
        of: KeyOf::Space { space: PHOTOS },
        envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
    };
    let row = KeyRow {
        to,
        newest: key.epoch,
        called,
        key,
    };
    of_photos(SpaceFact::Key(PHOTOS, row))
}

fn team_key(of: TeamKeyOf, kind: WrapKind, recipient: u8, number: u32) -> Change {
    called_team_key(of, kind, recipient, number, Called::Never)
}

fn called_team_key(
    of: TeamKeyOf,
    kind: WrapKind,
    recipient: u8,
    number: u32,
    called: Called,
) -> Change {
    let place = WrapPlace {
        epoch: epoch(number),
        kind,
        recipient: KeyId::from_bytes([recipient; 32]),
    };
    let key = TeamKey {
        of,
        place,
        envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
        called,
    };
    Change::PutTeamRow(TeamRowOf {
        account: ANNA,
        fact: TeamFact::Key(key),
    })
}

fn entry(log: LogOf) -> Change {
    let key = EntryKey {
        log,
        seq: ChainSeq::new(1),
    };
    Change::AddEntry(EntryRow {
        account: ANNA,
        key,
        time: LeaderTime::from_secs(1),
        hash: Hash48::from_bytes([1; 48]),
        entry: vec![1],
    })
}

fn head(number: u64, holds: u32) -> Change {
    let newest = HeadPlace {
        number: HeadNumber::new(number).unwrap(),
        hash: HeadHash::from_bytes([9; 48]),
        time: LeaderTime::from_secs(5),
    };
    let heads = KeptHeads {
        oldest: HeadNumber::new(1).unwrap(),
        newest,
    };
    let now = SpaceSync {
        heads: Some(heads),
        holds,
        ..SpaceSync::EMPTY
    };
    Change::PutSyncRow(SyncRow {
        account: ANNA,
        fact: SyncFact::Now(PHOTOS, now),
    })
}

/// A registry in which Anna's photos are.
fn anna() -> MemRegistry {
    let mut rows = MemRegistry::new();
    rows.commit(&[photos(1)]).unwrap();
    rows
}

type Heard = (AccountId, EventKind, EventSubject, Audience);

/// What is told of the next order, which then counts.
fn next(rows: &mut MemRegistry, changes: &[Change]) -> Vec<Heard> {
    let events = from_changes(rows, changes, AT).unwrap();
    rows.commit(changes).unwrap();
    let heard = events.into_iter().map(|event| {
        assert_eq!(event.index, AT);
        (event.account, event.kind, event.subject, event.audience)
    });
    heard.collect()
}

fn new_key(account: AccountId, number: u32, audience: Audience) -> Heard {
    let subject = EventSubject::SpaceKey {
        space: PHOTOS,
        epoch: epoch(number),
    };
    (account, EventKind::KeyEpoch, subject, audience)
}

fn let_in(account: AccountId, audience: Audience) -> Heard {
    let subject = EventSubject::LetIn(PHOTOS);
    (account, EventKind::LogAppended, subject, audience)
}

fn is_out(account: AccountId, audience: Audience) -> Heard {
    let subject = EventSubject::Space(PHOTOS);
    (account, EventKind::Revoked, subject, audience)
}

const ALL: Audience = Audience::AllDevicesOfAccount;

#[test]
fn a_new_head_is_told_whoever_wrote_it_and_a_hold_on_the_space_is_none() {
    let mut rows = anna();
    let told = |number| {
        let subject = EventSubject::Head {
            space: PHOTOS,
            number: HeadNumber::new(number).unwrap(),
        };
        vec![(ANNA, EventKind::HeadChanged, subject, ALL)]
    };
    assert_eq!(next(&mut rows, &[head(1, 0)]), told(1));
    // the same row says more than the head
    assert_eq!(next(&mut rows, &[head(1, 1)]), []);
    assert_eq!(next(&mut rows, &[head(2, 1)]), told(2));
}

#[test]
fn an_entry_of_a_member_list_is_told_to_the_space_and_the_team_log_tells_for_itself() {
    let mut rows = anna();
    let subject = EventSubject::Space(PHOTOS);
    assert_eq!(
        next(&mut rows, &[entry(LogOf::Space(PHOTOS))]),
        [(ANNA, EventKind::LogAppended, subject, ALL)]
    );
    assert_eq!(next(&mut rows, &[entry(LogOf::Team)]), []);
}

#[test]
fn whoever_is_let_in_or_out_is_told_in_his_own_account() {
    let bob = Grantee::Member(BOB);
    let group = Grantee::Group(GroupId::from_bytes([4; 16]));
    let link = Grantee::Capability(Hash32::from_bytes([6; 32]));
    let (bobs, carls) = (Audience::MemberDevices(BOB), Audience::MemberDevices(CARL));
    let cases = [
        (bob, vec![let_in(ANNA, bobs)], vec![is_out(ANNA, bobs)]),
        (
            GUEST,
            vec![let_in(CARLS, carls)],
            vec![is_out(CARLS, carls)],
        ),
        // who is in the group is asked when it is told, as the right to read there. Of its end nobody can ask that
        (group, vec![let_in(ANNA, ALL)], vec![]),
        (link, vec![], vec![]),
    ];
    for (who, told, told_at_the_end) in cases {
        let mut rows = anna();
        let viewer = right(who, GrantRole::Viewer, GrantState::Active);
        let editor = right(who, GrantRole::Editor, GrantState::Active);
        let gone = right(who, GrantRole::Editor, GrantState::Revoked);
        assert_eq!(next(&mut rows, &[viewer.clone()]), told, "{who:?}");
        assert_eq!(next(&mut rows, &[viewer]), [], "{who:?}: he had it");
        assert_eq!(next(&mut rows, &[editor.clone()]), told, "{who:?}");
        assert_eq!(next(&mut rows, &[gone.clone()]), told_at_the_end, "{who:?}");
        assert_eq!(next(&mut rows, &[gone]), [], "{who:?}: he was out");
        assert_eq!(next(&mut rows, &[editor]), told, "{who:?}: he is back");
    }
}

/// He sends files to a request and reads none.
#[test]
fn somebody_who_only_sends_files_hears_of_no_space() {
    let mut rows = anna();
    let request = RequestId::from_bytes([3; 16]);
    let sends = GrantRole::Uploader { request };
    let bob = Grantee::Member(BOB);
    let order = [right(bob, sends, GrantState::Active)];
    assert_eq!(next(&mut rows, &order), []);
    // then he may read, and that is new to him
    let order = [right(bob, GrantRole::Viewer, GrantState::Active)];
    let told = [let_in(ANNA, Audience::MemberDevices(BOB))];
    assert_eq!(next(&mut rows, &order), told);
}

#[test]
fn a_new_record_of_a_log_is_told_and_tidying_up_is_not() {
    let mut rows = anna();
    let end = |number, gone: Option<u64>| {
        let end = RecordPlace {
            number: RecordNumber::new(number).unwrap(),
            running: Hash48::from_bytes([4; 48]),
        };
        let row = LogEndRow {
            log: WhichLog::Orders,
            end,
            time: LeaderTime::from_secs(1),
            packed: None,
            gone: gone.and_then(RecordNumber::new),
        };
        Change::PutSyncRow(SyncRow {
            account: ANNA,
            fact: SyncFact::LogEnd(PHOTOS, row),
        })
    };
    let subject = EventSubject::Space(PHOTOS);
    let told = [(ANNA, EventKind::LogAppended, subject, ALL)];
    assert_eq!(next(&mut rows, &[end(1, None)]), told);
    assert_eq!(next(&mut rows, &[end(1, Some(1))]), []);
    assert_eq!(next(&mut rows, &[end(2, Some(1))]), told);
}

#[test]
fn another_key_is_told_once_to_the_account_and_to_each_guest_in_his() {
    let mut rows = anna();
    let bobs = KeyFor::Somebody(Grantee::Member(BOB));
    let carls = KeyFor::Somebody(GUEST);
    let order = [photos(2), key(bobs, 2), key(carls, 2)];
    assert_eq!(
        next(&mut rows, &order),
        [
            new_key(ANNA, 2, ALL),
            new_key(CARLS, 2, Audience::MemberDevices(CARL)),
        ]
    );
    // the same rows once more
    assert_eq!(next(&mut rows, &order), []);
    // and a space that is made now has its first key, of which its maker knows
    let events = from_changes(&MemRegistry::new(), &[photos(1)], AT).unwrap();
    assert_eq!(events, []);
}

#[test]
fn whoever_gets_his_keys_later_is_told_of_the_newest() {
    let mut rows = anna();
    let bobs = KeyFor::Somebody(Grantee::Member(BOB));
    let order = [
        key(bobs, 3),
        key(bobs, 1),
        key(bobs, 2),
        key(KeyFor::LaterKey, 1),
    ];
    assert_eq!(
        next(&mut rows, &order),
        [new_key(ANNA, 3, Audience::MemberDevices(BOB))]
    );
}

/// Rubbish was sealed to Bob, and his phone says so. RED when only the first row in a place is told: then Bob hears of the good key that another device
/// leaves there only when he asks again.
#[test]
fn a_good_key_in_the_place_of_a_damaged_one_is_told() {
    let mut rows = anna();
    let bobs = KeyFor::Somebody(Grantee::Member(BOB));
    let told = [new_key(ANNA, 1, Audience::MemberDevices(BOB))];
    assert_eq!(next(&mut rows, &[key(bobs, 1)]), told);

    let phone = DeviceId::from_bytes([1; 16]);
    let word = Called::Never.damaged(phone, LeaderTime::from_secs(5));
    let Word::Noted(damaged) = word else {
        panic!("{word:?}");
    };
    assert_eq!(next(&mut rows, &[key_that_is(bobs, 1, damaged)]), []);

    let laptop = DeviceId::from_bytes([2; 16]);
    let room = damaged.room_for(laptop, WhoseWrap::OfAPerson);
    let Room::Open(renewed) = room else {
        panic!("{room:?}");
    };
    let good = [key_that_is(bobs, 1, renewed)];
    assert_eq!(next(&mut rows, &good), told);
    assert_eq!(next(&mut rows, &good), []);

    // the same with the key of a group
    let group = UserGroupId::from_bytes([4; 16]);
    let of_the_group = |called| {
        [called_team_key(
            TeamKeyOf::Group(group),
            WrapKind::GroupKey,
            1,
            2,
            called,
        )]
    };
    let subject = EventSubject::GroupKey {
        group,
        epoch: epoch(2),
    };
    let told = [(ANNA, EventKind::KeyEpoch, subject, ALL)];
    assert_eq!(next(&mut rows, &of_the_group(Called::Never)), told);
    assert_eq!(next(&mut rows, &of_the_group(damaged)), []);
    assert_eq!(next(&mut rows, &of_the_group(renewed)), told);
}

/// Anna's own key was due when "Sales" got a new one, so nobody could seal it to her. An hour later somebody does, and there is no entry of the log
/// for that. RED when it is told to nobody: then Anna reads the new files of "Sales" only after she asks again.
#[test]
fn a_key_of_a_group_that_comes_later_is_told_and_an_entry_tells_for_itself() {
    let sales = UserGroupId::from_bytes([4; 16]);
    let of = TeamKeyOf::Group(sales);
    let (annas, bobs) = (
        team_key(of, WrapKind::GroupKey, 1, 2),
        team_key(of, WrapKind::GroupKey, 2, 2),
    );
    let subject = EventSubject::GroupKey {
        group: sales,
        epoch: epoch(2),
    };
    let told = [(ANNA, EventKind::KeyEpoch, subject, ALL)];

    let mut rows = anna();
    let later = [annas.clone(), bobs.clone()];
    assert_eq!(next(&mut rows, &later), told, "once for both");
    assert_eq!(next(&mut rows, &later), []);

    let mut rows = anna();
    let with_an_entry = [entry(LogOf::Team), annas];
    assert_eq!(next(&mut rows, &with_an_entry), []);
    assert_eq!(next(&mut rows, &[bobs]), told, "the next one came later");
}

/// The news have no word for these two. Whoever waits for one asks for it.
#[test]
fn a_later_key_of_a_person_or_of_the_names_is_told_to_nobody() {
    let mut rows = anna();
    let order = [
        team_key(TeamKeyOf::Member(BOB), WrapKind::MemberKey, 1, 1),
        team_key(TeamKeyOf::Names, WrapKind::Names, 1, 1),
    ];
    assert_eq!(next(&mut rows, &order), []);
}

#[test]
fn rows_that_cannot_be_read_are_no_reason_to_say_less() {
    let bob = Grantee::Member(BOB);
    for change in [
        photos(2),
        head(2, 0),
        right(bob, GrantRole::Editor, GrantState::Active),
        key(KeyFor::Somebody(bob), 1),
        team_key(
            TeamKeyOf::Group(UserGroupId::from_bytes([4; 16])),
            WrapKind::GroupKey,
            1,
            1,
        ),
    ] {
        let rows = FaultyRead::new(anna(), 1);
        assert!(
            from_changes(&rows, &[change.clone()], AT).is_err(),
            "{change:?}"
        );
    }
}

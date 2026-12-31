//! The record of a restore of the whole storage, for a device that names no space: who hears it, by whose signature it counts, and that "there was
//! none" and "nobody can say it now" are two answers.

mod common;

use std::sync::Arc;

use azlin_chain::{
    ChainId, Head, LogEnd, RestoreRefusal, RestoreRow, RestoreRows, RowName, VerifiedRestore,
};
use azlin_client::{Client, Found, NoMap, NoNotice, NotDone};
use azlin_cluster_map::{
    fixture::{map_key, map_key_of, root},
    keys::MapKey,
};
use azlin_contract::native::Verb;
use azlin_seams::{AccountId, ChainSeq, Hash48, RestoreEpoch, VerifyError};
use azlin_wire::{
    refuse::{Forbidden, RetryAfter, WhyForbidden, WhyWait},
    values::Wait,
    verbs::{RestoreFound, RestoreGetAnswer},
};
use azul_testroom::Room;
use common::{
    device::settings,
    person::ACCOUNT,
    storage::{Fate, Storage},
    OTHER_SPACE, SPACE,
};

const BOBS_ACCOUNT: AccountId = AccountId::from_bytes([8; 16]);

struct Laptop {
    client: Client,
    _folder: Room,
}

/// A laptop on which nobody has signed in yet.
async fn of_a_stranger(storage: &Storage) -> Laptop {
    let folder = Room::new("client");
    let client = Client::start(settings(storage, &folder)).await.unwrap();
    Laptop {
        client,
        _folder: folder,
    }
}

async fn of_a_member(storage: &Storage) -> Laptop {
    let laptop = of_a_stranger(storage).await;
    laptop.client.sign_in(Arc::new(storage.person().clone()));
    laptop
}

/// How far the team log of this account goes in the copy.
fn end_of(account: AccountId) -> Head {
    Head {
        chain: ChainId::team_log(account),
        seq: ChainSeq::MIN,
        hash: Hash48::from_bytes([4; 48]),
    }
}

/// Two team logs and the member list of a space.
fn survived() -> Vec<RestoreRow> {
    let list = Head {
        chain: ChainId::space(SPACE),
        ..end_of(ACCOUNT)
    };
    let before = RestoreEpoch::ZERO;
    let heads = [end_of(ACCOUNT), list];
    heads.map(|head| RestoreRow::Chain { head, before }).into()
}

fn announce(storage: &Storage, keys: &[MapKey], number: u64) {
    storage.announce_rows(keys, number, survived());
}

/// The document of a restore, with every row in it, as an answer of a server.
fn shows(keys: &[MapKey], number: u64, rows: RestoreRows, may_see: bool) -> Fate {
    let restore = Storage::signed_restore(keys, RestoreEpoch::new(number), rows);
    let found = RestoreFound::Here;
    Fate::says_with(RestoreGetAnswer { found }, &restore.shown(|_| may_see))
}

fn says_none() -> Fate {
    let found = RestoreFound::NotThere;
    Fate::says(RestoreGetAnswer { found })
}

fn number_of(found: Result<Found<VerifiedRestore>, NoNotice>) -> Option<u64> {
    match found.unwrap() {
        Found::Here(record) => Some(record.epoch().get()),
        Found::NotThere => None,
    }
}

fn first() -> RestoreEpoch {
    RestoreEpoch::new(1)
}

/// Anna opens an account in a storage that was set back twice. Nobody knows her yet. She gets the number of the newest restore for her first entry,
/// and hears of no account.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_reads_the_newest_restore_and_no_row() {
    let storage = Storage::start(3);
    let laptop = of_a_stranger(&storage).await;
    announce(&storage, &[map_key(0)], 1);
    announce(&storage, &[map_key(0)], 2);
    let Found::Here(newest) = laptop.client.newest_restore().await.unwrap() else {
        panic!("there were two");
    };
    assert_eq!(newest.epoch(), RestoreEpoch::new(2));
    assert_eq!(newest.rows().count(), 0);
    assert_eq!(storage.person().was_asked(), 0);
    let earlier = laptop.client.restore_of_team(first()).await;
    assert_eq!(number_of(earlier), Some(1));
}

/// Her laptop has seen entry 5 of her team log, and the log goes to entry 1 in the copy. The record says that for her own account.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_hears_how_far_the_own_team_log_goes() {
    let storage = Storage::start(1);
    let laptop = of_a_member(&storage).await;
    announce(&storage, &[map_key(0)], 1);
    let Found::Here(record) = laptop.client.restore_of_team(first()).await.unwrap() else {
        panic!("it was announced");
    };
    let own = end_of(ACCOUNT);
    assert_eq!(record.position(&own.chain), Some(&own));
    assert!(!record.covers(&ChainId::space(SPACE)));
}

/// One server hides the last restore: it says that there was none, or shows the one before. An entry with that number would be refused, and the
/// next attempt could end at the same server. It does not matter whether it is asked first or second.
#[tokio::test(flavor = "multi_thread")]
async fn one_server_cannot_hide_the_newest_restore() {
    let storage = Storage::start(3);
    let laptop = of_a_stranger(&storage).await;
    announce(&storage, &[map_key(0)], 2);
    let rows = || RestoreRows::new(survived()).unwrap();
    for honest in 0..2 {
        for lie in [says_none(), shows(&[map_key(0)], 1, rows(), false)] {
            for _ in 0..honest {
                storage.state().fate(Verb::RestoreGet, Fate::AsAlways);
            }
            storage.state().fate(Verb::RestoreGet, lie);
            assert_eq!(number_of(laptop.client.newest_restore().await), Some(2));
        }
    }
    storage.state().fate(Verb::RestoreGet, says_none());
    let second = laptop.client.restore_of_team(RestoreEpoch::new(2)).await;
    assert_eq!(number_of(second), Some(2));
}

/// The storage was never set back, and two servers say so. When none can say it, that is another answer: an account that begins with the number 0
/// after a restore is refused.
#[tokio::test(flavor = "multi_thread")]
async fn that_nobody_can_say_it_now_is_not_that_there_was_none() {
    let storage = Storage::start(3);
    let laptop = of_a_stranger(&storage).await;
    assert_eq!(number_of(laptop.client.newest_restore().await), None);
    assert_eq!(storage.state().count(Verb::RestoreGet), 2);
    assert_eq!(
        number_of(laptop.client.restore_of_team(first()).await),
        None
    );
    assert_eq!(storage.state().count(Verb::RestoreGet), 4);

    // The first server has not read its rows, and it names a time that is longer than anybody waits here.
    let later = RetryAfter {
        wait: Wait::new(Wait::MOST).unwrap(),
        why: WhyWait::Node,
    };
    storage
        .state()
        .fate(Verb::RestoreGet, Fate::Refused(later.into()));
    let asked = laptop.client.newest_restore().await;
    assert!(
        matches!(asked, Err(NoNotice::NotDone(NotDone::Later { .. }))),
        "{asked:?}"
    );
    for node in 0..3 {
        storage.kill(node);
    }
    let asked = laptop.client.newest_restore().await;
    assert!(matches!(asked, Err(NoNotice::NotDone(_))), "{asked:?}");
}

/// Eve has broken into the servers and would like every new account to begin with a number of hers. She has no key for that. What she shows is
/// refused, also a true record that is no answer to the question.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_does_not_count_is_not_taken() {
    let storage = Storage::start(1);
    let whole = || RestoreRows::new(survived()).unwrap();
    let before = RestoreEpoch::ZERO;
    let of_a_space = || RestoreRows::of_space(SPACE, LogEnd::Empty, before).unwrap();
    let signs = [map_key(0)];
    for laptop in [of_a_stranger(&storage).await, of_a_member(&storage).await] {
        // The root key of the storage has not vouched for her key.
        announce(&storage, &[map_key_of(&root(), 0, 9)], 7);
        let refused = NoNotice::Refused(RestoreRefusal::BadSignature(VerifyError::BadKey));
        let asked = laptop.client.newest_restore().await;
        assert_eq!(asked.unwrap_err(), refused);
        storage.state().announced.clear();

        let odd = [
            // The next one, under the number of this one.
            shows(&signs, 2, whole(), false),
            // One space was set back, and nothing else.
            shows(&signs, 1, of_a_space(), false),
            // More rows than the one of the own team log.
            shows(&signs, 1, whole(), true),
        ];
        for lie in odd {
            storage.state().fate(Verb::RestoreGet, lie);
            let asked = laptop.client.restore_of_team(first()).await;
            assert!(
                matches!(asked, Err(NoNotice::NotDone(NotDone::NoAnswer(_)))),
                "{asked:?}"
            );
        }
    }
}

/// The operator has replaced the map key and signed the record with the new one. A member fetches the new map, and a stranger the list of the first
/// servers. From then on the old key says nothing, also when a server shows the old list for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_key_that_was_replaced_announces_no_restore() {
    let storage = Storage::start(1);
    let laptop = of_a_member(&storage).await;
    laptop.client.ping().await.unwrap();
    let old = storage.state().list.clone();
    storage.publish_map_by(&map_key(1), 2);
    announce(&storage, &[map_key(1)], 1);
    let asked = laptop.client.restore_of_team(first()).await;
    assert_eq!(number_of(asked), Some(1));

    let stranger = of_a_stranger(&storage).await;
    assert_eq!(number_of(stranger.client.newest_restore().await), Some(1));

    announce(&storage, &[map_key(0)], 1);
    let refused = NoNotice::Refused(RestoreRefusal::BadSignature(VerifyError::BadKey));
    for client in [&laptop.client, &stranger.client] {
        assert_eq!(client.newest_restore().await.unwrap_err(), refused);
    }
    laptop.client.sign_out();
    storage.state().list = old;
    let asked = laptop.client.newest_restore().await;
    let older = NoMap::Older {
        seen: 2,
        offered: 1,
    };
    assert_eq!(asked.unwrap_err(), NoNotice::NotDone(NotDone::Map(older)));
}

/// A server shows Anna's laptop the row of Bob's account in place of hers. That is no answer to her question, and the next server gives one.
#[tokio::test(flavor = "multi_thread")]
async fn the_row_of_another_account_is_no_answer() {
    let storage = Storage::start(2);
    let laptop = of_a_member(&storage).await;
    announce(&storage, &[map_key(0)], 1);
    let row = RestoreRow::Chain {
        head: end_of(BOBS_ACCOUNT),
        before: RestoreEpoch::ZERO,
    };
    let of_bob = RestoreRows::new([row]).unwrap();
    let lie = shows(&[map_key(0)], 1, of_bob, true);
    storage.state().fate(Verb::RestoreGet, lie);
    let Found::Here(record) = laptop.client.restore_of_team(first()).await.unwrap() else {
        panic!("it was announced");
    };
    assert!(record.covers(&ChainId::team_log(ACCOUNT)));
    assert_eq!(storage.state().count(Verb::RestoreGet), 2);
}

/// Bob of another company is a guest in the space. Anna's laptop asks how far the log of his company goes in the copy, and the row comes with the record.
/// RED when a server can leave it out, or show the row of her own account in its place: then the laptop would judge Bob's keys by a wrong place.
#[tokio::test(flavor = "multi_thread")]
async fn the_row_of_a_guests_account_comes_when_the_space_is_named() {
    let storage = Storage::start(3);
    let laptop = of_a_member(&storage).await;
    let of_bob = RestoreRow::Chain {
        head: end_of(BOBS_ACCOUNT),
        before: RestoreEpoch::ZERO,
    };
    let rows = [survived(), vec![of_bob]].concat();
    storage.announce_rows(&[map_key(0)], 1, rows.clone());
    let restore = Storage::signed_restore(&[map_key(0)], first(), RestoreRows::new(rows).unwrap());
    let shown = |account| {
        let of = RowName::Chain(ChainId::team_log(account));
        let found = RestoreFound::Here;
        Fate::says_with(RestoreGetAnswer { found }, &restore.shown(|row| *row == of))
    };
    let nobody = AccountId::from_bytes([9; 16]);
    for lie in [Fate::AsAlways, shown(nobody), shown(ACCOUNT)] {
        storage.state().fate(Verb::RestoreGet, lie);
        let asked = laptop
            .client
            .restore_of_team_in(SPACE, BOBS_ACCOUNT, first());
        let Found::Here(record) = asked.await.unwrap() else {
            panic!("it was announced");
        };
        let bobs = end_of(BOBS_ACCOUNT);
        assert_eq!(record.position(&bobs.chain), Some(&bobs));
        assert!(!record.covers(&ChainId::team_log(ACCOUNT)));
    }
    assert_eq!(storage.state().count(Verb::RestoreGet), 5);
}

/// The company of a guest opened its account after the restore, so the copy has no log of it. Two servers say that. When a server refuses the question, nobody
/// has said anything about the log, and the laptop has to be able to tell the two apart.
#[tokio::test(flavor = "multi_thread")]
async fn a_company_that_is_younger_than_the_copy_is_not_one_that_nobody_may_ask_about() {
    let storage = Storage::start(3);
    let laptop = of_a_member(&storage).await;
    announce(&storage, &[map_key(0)], 1);
    let asked = laptop
        .client
        .restore_of_team_in(SPACE, BOBS_ACCOUNT, first());
    let Found::Here(record) = asked.await.unwrap() else {
        panic!("it was announced");
    };
    assert_eq!(record.rows().count(), 0);
    assert_eq!(storage.state().count(Verb::RestoreGet), 2);

    let why = WhyForbidden::Role;
    let no = Fate::Refused(Forbidden { why }.into());
    storage.state().fate(Verb::RestoreGet, no);
    let asked = laptop
        .client
        .restore_of_team_in(SPACE, BOBS_ACCOUNT, first());
    let asked = asked.await;
    assert!(
        matches!(asked, Err(NoNotice::NotDone(NotDone::Refused(_)))),
        "{asked:?}"
    );
}

/// A record can have a thousand rows, and a server picks those that are about this device. When it leaves one out, the laptop would believe that this
/// list is younger than the copy, and would refuse the real one from then on. RED when it goes by the word of one server.
#[tokio::test(flavor = "multi_thread")]
async fn a_row_that_one_server_leaves_out_is_shown_by_the_next() {
    let storage = Storage::start(2);
    let laptop = of_a_member(&storage).await;
    let log = RestoreRow::Log {
        space: SPACE,
        end: LogEnd::Empty,
        before: RestoreEpoch::ZERO,
    };
    let rows = || [survived(), vec![log]].concat();
    storage.announce_rows(&[map_key(0)], 1, rows());
    let (team, list) = (ChainId::team_log(ACCOUNT), ChainId::space(SPACE));

    let without = shows(&[map_key(0)], 1, RestoreRows::new(rows()).unwrap(), false);
    storage.state().fate(Verb::RestoreGet, without);
    let of_team = laptop.client.restore_of_team(first()).await.unwrap();
    assert!(matches!(of_team, Found::Here(record) if record.covers(&team)));

    for left_out in [
        RowName::Chain(team),
        RowName::Chain(list),
        RowName::Log(SPACE),
    ] {
        let rows = RestoreRows::new(rows()).unwrap();
        let restore = Storage::signed_restore(&[map_key(0)], first(), rows);
        let without = Fate::shows(&restore.shown(|row| *row != left_out));
        storage.state().fate(Verb::ObjectGet, without);
        let in_space = laptop.client.restore_record(SPACE, first()).await.unwrap();
        let Found::Here(record) = in_space else {
            panic!("it was announced");
        };
        assert_eq!(record.rows().count(), 3, "{left_out}");
    }
}

/// Bob has made his space after the restore, so the copy had nothing of it. Two servers say so, and that is the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_from_after_the_restore_has_no_row() {
    let storage = Storage::start(3);
    let laptop = of_a_member(&storage).await;
    announce(&storage, &[map_key(0)], 1);
    let newer = laptop.client.restore_record(OTHER_SPACE, first()).await;
    let Found::Here(record) = newer.unwrap() else {
        panic!("it was announced");
    };
    assert!(!record.covers(&ChainId::space(OTHER_SPACE)));
    assert_eq!(storage.state().count(Verb::ObjectGet), 2);
}

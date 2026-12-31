//! What the keeper refuses, whoever asks. The program that asks can be one that somebody took over.

use azlin_content::pack::pack_name;
use azlin_content::PackId;
use azlin_proto::keys::{seal_to_b64, strong_public_of};
use azlin_proto::placement::endpoints::{
    access, Database, Draft, OpenAddress, OpenAuth, OpenPlace, Principal, RemoteKind, Roots,
    ServerSeal, SignedDatabases, TokenScope,
};
use azlin_proto::placement::fixture::{
    databases, map_key, map_key_of, root, root_of, vouched, vouched_by,
};
use azlin_proto::placement::sign::{KeyRow, MapKey};
use azlin_regbase::{MapEpoch, MapHash, MapMark, ObjectName, SpaceId};
use azlin_wire::values::{List, ShardPlace};
use azlin_wire::verbs::ReceiptText;

use super::super::bed::{at, clock_of, Bed, DAY, ME, T0};
use super::super::words::Disputed;
use super::*;
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::node_rows::places::First as Knocks;
use crate::s3d::BuildKind;

/// What the store brings with a question.
fn by(bed: &Bed) -> By {
    let current = bed.maps.current().unwrap();
    By {
        rows: Rows::of(&SqlRegistry::new(&bed.db)).unwrap(),
        map: Some(current.memory.mark().unwrap()),
        disputed: Disputed::No,
    }
}

/// The map that the store uses.
fn map_of(bed: &Bed) -> TakeMap {
    TakeMap {
        keys: bed.maps.key_rows(),
        row: bed.maps.current().unwrap().row.clone(),
    }
}

#[tokio::test]
async fn it_says_what_it_has_to_know_first() {
    let bed = Bed::founded().await;
    let keeper = bed.program();
    let numbers = || keeper.says(AskNumbers { by: by(&bed) });
    assert_eq!(numbers(), Err(First::Begin));
    keeper.begin(Before::New);
    assert_eq!(numbers(), Err(First::Map));
    assert_eq!(keeper.says(map_of(&bed)), Ok(Ok(())));
    assert!(matches!(numbers(), Ok(Ok(Numbers::Known(_)))));
}

#[test]
fn a_map_of_another_operator_does_not_count() {
    let bed = Bed::new();
    let (root, key) = (root_of(9), map_key_of(&root_of(9), 0, 9));
    let map = TakeMap {
        keys: vec![vouched_by(&root, &key, T0)],
        row: key.sign(&bed.map).unwrap(),
    };
    let answer = bed.program().says(map);
    assert!(matches!(answer, Ok(Err(_))), "{answer:?}");
}

/// The store says that this server is a new one, and the folder of the program has a map. RED when its word counts: then the numbers begin at
/// zero, and an old key counts again.
#[tokio::test]
async fn a_server_that_has_a_map_is_not_new() {
    let bed = Bed::founded().await;
    assert_eq!(bed.program().says(map_of(&bed)), Ok(Ok(())));
    let keeper = bed.program();
    keeper.begin(Before::New);
    let numbers = keeper.says(AskNumbers { by: by(&bed) });
    assert_eq!(numbers, Ok(Ok(Numbers::Missing)));
}

/// The folder with the map came out of a backup, and the numbers on the other disk know a newer map. RED when a key is sealed by the old one: a
/// server that is out since then would get a copy.
#[tokio::test]
async fn no_key_is_made_by_a_map_from_a_backup() {
    let mut bed = Bed::new();
    let old = map_of(&bed);
    bed.name_the_identity().await;
    assert_eq!(bed.lead(at(0)).await, Vec::<String>::new());
    let home = tempfile::tempdir().unwrap();
    let maps = MapState::load("eu1", Some(root().id()), BuildKind::Release, None);
    let keeper = Keeper::new(
        bed.seed.clone(),
        ME,
        home.path(),
        vec![bed.dir.path().to_path_buf()],
        Arc::new(maps),
        clock_of(&bed.time),
    );
    keeper.begin(Before::Known);
    assert_eq!(keeper.says(old), Ok(Ok(())));
    let asked = TakeStep {
        step: Step::NextKey,
        now: at(0),
        by: By {
            map: None,
            ..by(&bed)
        },
    };
    assert_eq!(keeper.says(asked.clone()), Err(First::Map));
    assert_eq!(keeper.says(map_of(&bed)), Ok(Ok(())));
    assert_eq!(keeper.says(asked), Ok(Err(NoStep::NotDue)));
}

/// Other secrets are sealed to this server too, for example its copies of the keys of the group. This question opens none of them.
#[test]
fn only_a_token_that_ends_is_given_out() {
    let bed = Bed::new();
    let keeper = bed.program();
    let ask = |secret: &[u8], to: &str| {
        let sealed = seal_to_b64(to, secret).unwrap();
        let opened = keeper.says(OpenToken { sealed }).unwrap();
        opened.map(|token| token.0.expose().clone())
    };
    let own = keeper.public().sealed_to;
    // {"exp":1760003600}
    let token = "e30.eyJleHAiOjE3NjAwMDM2MDB9.c2ln";
    assert_eq!(ask(token.as_bytes(), &own), Ok(token.to_string()));
    // {"sub":"x"}
    let no_end = "e30.eyJzdWIiOiJ4In0.c2ln";
    for secret in [no_end.as_bytes(), b"a secret word", &[0xff; 32]] {
        let why = ask(secret, &own).unwrap_err();
        assert!(!why.contains("a secret word"), "{why}");
    }
    let other = Seed::generate().box_key().public_b64();
    assert!(ask(token.as_bytes(), &other).is_err());
}

fn receipt(node: &Id, time: LeaderTime) -> ReceiptText {
    let map = MapMark::new(MapEpoch::new(1).unwrap(), MapHash::of("map 1"));
    ReceiptText {
        node: NodeId::from_bytes(*node.bytes()),
        space: SpaceId::from_bytes([4; 16]),
        name: ObjectName::Pack {
            id: PackId::from_bytes([5; 16]),
        },
        hash: pack_name(b"a pack"),
        parts: List::new(vec![ShardPlace::new(0).unwrap()]).unwrap(),
        map: map.unwrap(),
        time,
    }
}

/// The app counts the receipts of different servers before it frees its own copy. RED when one server that somebody took over can speak for the
/// others, or for next week.
#[test]
fn a_receipt_is_for_this_server_and_for_now() {
    let bed = Bed::new();
    let keeper = bed.program();
    let me = Id::of(&keeper.links().verify_keys());
    let other = Id::of(&Seed::generate().mesh_keys().verify_keys());
    let sign = |node: &Id, time| {
        let text = receipt(node, time);
        keeper.says(SignReceipt { text }).unwrap()
    };
    assert_eq!(sign(&me, at(5)).unwrap().0.text, receipt(&me, at(5)));
    assert!(sign(&other, at(5)).is_err());
    assert!(sign(&me, at(7 * DAY)).is_err());
}

#[test]
fn a_proof_needs_the_value_of_a_connection() {
    let bed = Bed::new();
    let asked = ProveLink {
        end: LinkEnd::Caller,
        other: Id::of(&Seed::generate().mesh_keys().verify_keys()),
        exporter: vec![1; 31],
    };
    assert!(bed.program().says(asked).unwrap().is_err());
}

/// The list of the databases of this server, with a token for each, signed by `key`.
fn list(bed: &Bed, key: &MapKey) -> SignedDatabases {
    let own = strong_public_of(&bed.seed.box_key().public_b64()).unwrap();
    let seal = ServerSeal::in_map(&bed.map, ME, own).unwrap();
    let opened = Database::ALL.iter().copied();
    let opened = opened.filter(|db| match access(Principal::Node, *db).token() {
        TokenScope::None => false,
        TokenScope::ReadOnly | TokenScope::ReadWrite => true,
    });
    let place = |db: Database| OpenPlace::Remote {
        kind: RemoteKind::Libsql,
        at: OpenAddress {
            url: format!("libsql://{}.example.net", db.name()),
            roots: Roots::Turso,
            auth: OpenAuth::Bearer(azlin_orders::Zeroizing::new("a token".into())),
        },
        older: Vec::new(),
    };
    let draft = Draft {
        number: 1,
        made: T0,
        databases: &opened.map(|db| (db, place(db))).collect(),
    };
    SignedDatabases::make(&draft, &seal, key).unwrap()
}

#[test]
fn the_tokens_in_a_list_open_when_the_operator_signed_it_for_this_server() {
    let bed = Bed::new();
    let keeper = bed.program();
    let ask = |list: SignedDatabases, key: KeyRow| {
        let first = Knocks::Knock;
        let keys = vec![key];
        keeper.says(OpenDatabases { keys, list, first }).unwrap()
    };
    let key = map_key(0);
    let change = ask(list(&bed, &key), vouched(&key, T0)).unwrap();
    assert!(!change.opened.is_empty());
    for token in &change.opened {
        assert_eq!(token.secret.expose(), "a token", "{}", token.bound);
    }
    let his = databases(2, 1, "example.net", &key);
    assert!(ask(his, vouched(&key, T0)).is_err(), "the list of server 2");
    let (root, stranger) = (root_of(9), map_key_of(&root_of(9), 0, 9));
    let signed = list(&bed, &stranger);
    let vouch = vouched_by(&root, &stranger, T0);
    assert!(ask(signed, vouch).is_err(), "another operator");
}

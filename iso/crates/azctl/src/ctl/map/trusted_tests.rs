//! The keys of others get into the map from where they may come from, and from nowhere else.

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;
use azlin_proto::placement::sign::PUBLIC_BYTES;
use azlin_proto::server_word::GroupKey as SaidKey;

use super::super::super::words::tests::{key_of as seed_of, says, signs, with_two_servers, write};
use super::super::{plan_doc, Draft};
use super::*;

const T0: i64 = 1_760_000_000;

/// The public key that is made of `byte` alone.
fn public(byte: u8) -> PublicKeys {
    PublicKeys::from_bytes(&[byte; PUBLIC_BYTES]).expect("a key")
}

/// [`public`] as a server writes it into its word: the number of the suite, then the key.
fn made(byte: u8) -> SaidKey {
    let bytes = [[0, 3].as_slice(), &[byte; PUBLIC_BYTES]].concat();
    SaidKey::Made {
        public: azlin_proto::hex(&bytes),
    }
}

/// A map with the servers 1 to `count`, as the operator founded the cluster at [`T0`].
fn map_of(count: u32) -> ClusterMap {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, T0);
    map.dcs.push(fixture::dc(1));
    map.servers
        .extend((1..=count).map(|id| fixture::server(id, 1)));
    map.disks.extend((1..=12).map(|id| fixture::disk(id, 1)));
    map.seeds = vec![1];
    map
}

/// Somebody with a token of the control database wants to sign in as everybody, so his key has to stand in the map. RED when azctl
/// takes a key from a report that the server did not sign.
#[test]
fn a_group_key_from_an_unsigned_row_gets_into_no_map() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        let map = map_of(1);
        let found = || first_group_key(&ctl, &map, None);
        let refused = |all: &str, part: &str| assert!(all.contains(part), "{all}");
        refused(
            &found().await.expect_err("no report").to_string(),
            "it has not reported",
        );

        // he signs with a key of his own
        signs(&ctl, 1, &seed_of(9), |facts| facts.group_key = made(6)).await;
        refused(&found().await.expect_err("his").to_string(), "not its own");
        // he changes the key in the text of the server
        says(&ctl, 1, |facts| facts.group_key = made(5)).await;
        let (from, to) = ("05".repeat(PUBLIC_BYTES), "06".repeat(PUBLIC_BYTES));
        write(
            &ctl,
            &format!("update node_status set facts = replace(facts, '{from}', '{to}')"),
        )
        .await;
        refused(
            &found().await.expect_err("changed").to_string(),
            "not its own",
        );
        // the word of server 2, which the draft does not name
        says(&ctl, 1, |facts| facts.group_key = SaidKey::NotMade).await;
        says(&ctl, 2, |facts| facts.group_key = made(6)).await;
        refused(
            &found().await.expect_err("server 2").to_string(),
            "it has made none",
        );
        // the word of last month: the machine was set up again since
        says(&ctl, 1, |facts| {
            facts.group_key = made(5);
            facts.said_at -= 30 * 86_400;
        })
        .await;
        refused(
            &found().await.expect_err("old").to_string(),
            "older than 10 minutes",
        );

        says(&ctl, 1, |facts| facts.group_key = made(5)).await;
        let key = found().await.expect("the server said it").key;
        assert_eq!(key, public(5));
    });
}

/// Three servers vote and each has made a key. The first one counts, or the one that the operator names.
#[test]
fn the_operator_can_name_the_server_whose_key_counts() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        let map = map_of(2);
        for (id, byte) in [(2, 8), (1, 7)] {
            says(&ctl, id, |facts| facts.group_key = made(byte)).await;
        }
        for (only, server, byte) in [(None, 1, 7), (Some(2), 2, 8)] {
            let found = first_group_key(&ctl, &map, only).await.expect("a key");
            assert_eq!((found.server, found.key), (server, public(byte)));
        }
    });
}

#[test]
fn the_first_key_of_a_group_is_named_once() {
    let mut map = map_of(1);
    assert_eq!(
        name_group_key(&mut map, &public(5), T0 + 60).ok(),
        Some(Named::New)
    );
    assert_eq!(map.groups[0].from, T0 + 60);
    let named = map.clone();
    assert_eq!(
        name_group_key(&mut map, &public(5), T0 + 90).ok(),
        Some(Named::Before)
    );
    let another = name_group_key(&mut map, &public(6), T0 + 90).expect_err("another one");
    assert!(another.to_string().contains("another key"), "{another}");
    assert_eq!(map, named);
}

/// A payments key follows another one. RED when the first one ends before everything that it has signed can be signed again: then
/// everybody who has paid loses his storage on the day of the change.
#[test]
fn a_new_payments_key_leaves_the_old_one_its_time() {
    let mut first = map_of(1);
    first.payments.clear();
    assert_eq!(
        name_payments_key(&mut first, &public(5), T0).ok(),
        Some(Named::New)
    );
    // this computer is an hour behind the one that signed the first map
    let mut draft = Draft::on(&first, T0 + 86_400);
    let named = name_payments_key(&mut draft.map, &public(6), T0 - 3_600);
    assert_eq!(named.ok(), Some(Named::New));
    let error = |draft: &Draft| plan_doc(Some(&first), draft, &[], 0, 1).error;
    assert_eq!(error(&draft), None);
    let until = draft.map.payments[0].until.expect("an end");
    assert!(until >= T0 + 45 * 86_400);

    draft.map.payments[0].until = Some(until - 1);
    let refused = error(&draft).expect("too early");
    assert!(refused.contains("ends before"), "{refused}");
    // the key that was replaced does not come back
    assert!(name_payments_key(&mut draft.map, &public(5), T0 + 86_400).is_err());
}

#[test]
fn a_public_key_is_read_from_a_file() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("bills.pub");
    assert!(read_key(&file).is_err(), "no file");
    let text = String::from(public(5));
    for (written, read) in [
        (format!("{text}\n"), Some(public(5))),
        (text[1..].to_string(), None),
        (String::new(), None),
    ] {
        std::fs::write(&file, written).expect("written");
        assert_eq!(read_key(&file).ok(), read);
    }
}

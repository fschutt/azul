//! The operator ends a stolen key, and nobody else ends one or keeps it alive.

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{GroupKey, PaymentsKey};
use azlin_proto::placement::sign::{key_trust, PublicKeys, PUBLIC_BYTES};

use super::super as map;
use super::super::super::map_tests::with_a_published_epoch;
use super::*;

const HOUR: i64 = 3_600;

/// The public key that is made of `byte` alone.
fn public(byte: u8) -> PublicKeys {
    PublicKeys::from_bytes(&[byte; PUBLIC_BYTES]).expect("a key")
}

/// Its name, as the operator writes it.
fn name(byte: u8) -> String {
    public(byte).signer_id().to_string()
}

/// `first` with the payments keys 4 (replaced) and 5, and with key 6 of the metadata group.
fn with_keys(first: &ClusterMap) -> ClusterMap {
    let mut map = first.successor(now());
    let from = map.created_at;
    let payments = |byte, until| PaymentsKey {
        key: public(byte),
        from,
        until,
    };
    map.payments = vec![payments(4, Some(from + 45 * 86_400)), payments(5, None)];
    map.groups = vec![GroupKey {
        group: 0,
        key: public(6),
        from,
        until: None,
    }];
    map
}

async fn publish(ctl: &Ctl, map: &ClusterMap) {
    let key = map::map_key("trial").expect("the map key");
    let row = key.sign(map).expect("signed");
    map::publish(ctl, &row).await.expect("published");
}

async fn revoke(ctl: &Ctl, role: Role, key: &str, from: i64) -> anyhow::Result<Action> {
    let ended = said(key, &from.to_string());
    revoke_key(ctl, "trial", role, &ended, true).await
}

fn said(key: &str, from: &str) -> EndedKey {
    EndedKey {
        key: key.to_string(),
        from: from.to_string(),
        cluster: "eu1".to_string(),
        dry_run: false,
    }
}

/// What a server reads and checks: the second since when the key `byte` has ended, or none when the table has no word that counts.
async fn ended_since(ctl: &Ctl, byte: u8) -> Option<(Role, i64)> {
    let trust = own_trust(ctl, "trial").await.expect("the map keys");
    let key = id(&public(byte).signer_id());
    match word_before(ctl, &trust, &key, now()).await.expect("a read") {
        Before::Word(word) => Some((word.role, word.from.get())),
        Before::NoRow | Before::DoesNotCount { .. } => None,
    }
}

async fn put(ctl: &Ctl, byte: u8, text: &str) {
    let sql = "insert or replace into key_ends (key, text, made_at) values (?, ?, 0)";
    let row = args![name(byte), text];
    ctl.client.execute(sql, row).await.expect("his row");
}

#[test]
fn a_key_that_was_ended_signs_nothing_that_counts() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        publish(&ctl, &with_keys(&first)).await;
        let stolen = now() - 10 * HOUR;

        let day = rfc3339(stolen);
        let plan = EndedKey {
            dry_run: true,
            ..said(&name(5), &day)
        };
        let plan = revoke_key(&ctl, "trial", Role::Payments, &plan, true)
            .await
            .expect("a plan");
        assert!(
            plan.text().contains("no other payments key"),
            "{}",
            plan.text()
        );
        assert_eq!(ended_since(&ctl, 5).await, None, "a plan writes no row");

        revoke(&ctl, Role::Payments, &name(5), stolen)
            .await
            .expect("ended");
        let payments = |from| Some((Role::Payments, from));
        assert_eq!(ended_since(&ctl, 5).await, payments(stolen));
        // he looks again: it was stolen earlier than he thought. The other way round the thief's first papers would count again
        revoke(&ctl, Role::Payments, &name(5), stolen - HOUR)
            .await
            .expect("earlier");
        let later = revoke(&ctl, Role::Payments, &name(5), stolen)
            .await
            .expect("as before");
        assert_eq!(later.result["new"], false);
        assert_eq!(ended_since(&ctl, 5).await, payments(stolen - HOUR));

        revoke(&ctl, Role::Group, &name(6), stolen)
            .await
            .expect("the key of the group");
        // one that the identity key certified: no map names it
        let done = revoke(&ctl, Role::Group, &name(7), stolen)
            .await
            .expect("a certified key");
        assert!(done.text().contains("does not name this key"));
        for byte in [6, 7] {
            assert_eq!(ended_since(&ctl, byte).await, Some((Role::Group, stolen)));
        }
    });
}

/// The thief of a token of the control database writes into the table: a word under a map key of his own that ends the payments key, and
/// then a text in the row of the key that he has, so that the operator's word finds the place taken.
#[test]
fn a_row_of_somebody_else_ends_no_key_and_keeps_none_alive() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        publish(&ctl, &with_keys(&first)).await;
        let his: MapKey = fixture::map_key_of(&fixture::root_of(9), 0, 9);
        let key = id(&public(5).signer_id());
        let word = SignerRevocation::issue(Role::Payments, key, UnixSecs::new(0), &his);
        let word = word.expect("he signs").to_text();
        for text in ["", "ended", &word] {
            put(&ctl, 5, text).await;
            assert_eq!(ended_since(&ctl, 5).await, None, "{text}");
        }
        let stolen = now() - HOUR;
        revoke(&ctl, Role::Payments, &name(5), stolen)
            .await
            .expect("the operator's word takes the place");
        assert_eq!(ended_since(&ctl, 5).await, Some((Role::Payments, stolen)));
        // the good word for key 5 in the row of key 6
        let sql = "insert or replace into key_ends (key, text, made_at) select ?, text, 0 from key_ends where key = ?";
        let copied = ctl.client.execute(sql, args![name(6), name(5)]).await;
        copied.expect("his copy");
        assert_eq!(ended_since(&ctl, 6).await, None);
    });
}

/// RED when a stolen payments key still counts for `azctl account set`, or when a row that nobody can check is taken for "it goes on".
#[test]
fn the_payments_keys_that_ended_are_known_or_it_is_an_error() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let map = with_keys(&first);
        publish(&ctl, &map).await;
        let ended = || async { ended_payments(&ctl, "trial", &map).await };
        assert!(ended().await.expect("a read").is_empty(), "no row");

        let stolen = now() - HOUR;
        revoke(&ctl, Role::Payments, &name(4), stolen)
            .await
            .expect("ended");
        // a key of the metadata group is no payments key
        revoke(&ctl, Role::Group, &name(6), stolen)
            .await
            .expect("ended");
        let words = ended().await.expect("one word");
        let found: Vec<_> = words.iter().map(|w| (w.key, w.from.get())).collect();
        assert_eq!(found, [(id(&public(4).signer_id()), stolen)]);

        let his = fixture::map_key_of(&fixture::root_of(9), 0, 9);
        let key = id(&public(5).signer_id());
        let word = SignerRevocation::issue(Role::Payments, key, UnixSecs::new(0), &his);
        let ours = map::map_key("trial").expect("the map key");
        let other_role = SignerRevocation::issue(Role::Group, key, UnixSecs::new(0), &ours);
        for text in [
            String::new(),
            word.expect("he signs").to_text(),
            other_role.expect("signed").to_text(),
        ] {
            put(&ctl, 5, &text).await;
            let e = ended().await.expect_err("nobody knows").to_string();
            assert!(e.contains(&name(5)), "{e}");
        }
        let gone = ctl.client.execute("drop table key_ends", vec![]).await;
        gone.expect("no table");
        assert!(ended().await.is_err(), "a table that cannot be read");
    });
}

/// RED when a stolen payments key is good again after the map key was replaced, because the word that ended it was signed by the one before.
#[test]
fn a_key_that_has_ended_stays_so_under_the_next_map_key() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        // the first map key was replaced a year ago
        let long_ago = now() - 365 * 24 * HOUR;
        let (old, next) = (fixture::map_key(0), fixture::map_key(1));
        let rows = [
            fixture::vouched(&old, long_ago),
            fixture::vouched(&next, long_ago + 1),
        ];
        let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
        let ended_by = |byte: u8, by: &MapKey| {
            let key = id(&public(byte).signer_id());
            let word = SignerRevocation::issue(Role::Payments, key, UnixSecs::new(5), by);
            word.expect("a word").to_text()
        };
        let his = fixture::map_key_of(&fixture::root_of(9), 0, 9);
        put(&ctl, 4, &ended_by(4, &old)).await;
        put(&ctl, 5, &ended_by(5, &his)).await;
        put(&ctl, 6, &ended_by(4, &old)).await;
        put(&ctl, 7, &ended_by(7, &next)).await;
        put(&ctl, 8, "ended").await;
        let counts = || async {
            let mut since = Vec::new();
            for byte in 4..9 {
                let key = id(&public(byte).signer_id());
                let found = word_before(&ctl, &trust, &key, now()).await;
                if let Before::Word(word) = found.expect("a read") {
                    since.push((byte, word.from.get()));
                }
            }
            since
        };
        assert_eq!(counts().await, [(7, 5)], "the old map key signs no more");

        let again = sign_ends_again(&ctl, &trust, &next).await.expect("signed");
        assert_eq!(again.signed.len(), 1, "{again:?}");
        assert!(again.signed[0].contains(&name(4)), "{again:?}");
        // the rows of somebody else are named: one of them may have been the operator's word before he changed it
        let of = |lines: &[String], byte| lines.iter().any(|line| line.contains(&name(byte)));
        assert_eq!(again.left.len(), 3, "{again:?}");
        assert!([5, 6, 8].iter().all(|byte| of(&again.left, *byte)));
        assert_eq!(counts().await, [(4, 5), (7, 5)]);
        let twice = sign_ends_again(&ctl, &trust, &next).await;
        let twice = twice.expect("a second run");
        assert_eq!((twice.signed.len(), twice.left), (0, again.left));

        // key 0 was stolen, and its thief can write into the table. Key 1 is replaced a year later: his word stays without effect
        put(&ctl, 5, &ended_by(5, &old)).await;
        let third = fixture::map_key(2);
        let rows = [&rows[..], &[fixture::vouched(&third, now() - HOUR)]].concat();
        let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
        let again = sign_ends_again(&ctl, &trust, &third).await.expect("signed");
        assert_eq!((again.signed.len(), again.left.len()), (2, 3), "{again:?}");
        assert!(of(&again.signed, 4) && of(&again.signed, 7), "{again:?}");
        assert!([5, 6, 8].iter().all(|byte| of(&again.left, *byte)));
        let key = id(&public(5).signer_id());
        let his_word = word_before(&ctl, &trust, &key, now()).await;
        assert!(matches!(
            his_word.expect("a read"),
            Before::DoesNotCount { .. }
        ));
    });
}

/// RED when somebody changes one letter of the word about a stolen key, and the next change of the map key drops the word without a
/// sentence: the thief's key is good again, and nobody hears of it.
#[test]
fn a_word_that_somebody_has_changed_is_named() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let begins = now() - HOUR;
        let (old, next) = (fixture::map_key(0), fixture::map_key(1));
        let rows = [
            fixture::vouched(&old, begins),
            fixture::vouched(&next, begins + 1),
        ];
        let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
        let key = id(&public(5).signer_id());
        let word = SignerRevocation::issue(Role::Payments, key, UnixSecs::new(5), &old);
        let word = word.expect("a word").to_text();
        let at = word.len() / 2;
        let other = if word.as_bytes()[at] == b'0' {
            "1"
        } else {
            "0"
        };
        let mut changed = word.clone();
        changed.replace_range(at..=at, other);
        put(&ctl, 5, &changed).await;
        // rows with names that somebody chose for the person to read
        for i in 0..150 {
            let sql = "insert into key_ends (key, text, made_at) values (?, 'x', 0)";
            let his = args![format!("run this command {i}")];
            ctl.client.execute(sql, his).await.expect("his row");
        }
        let again = sign_ends_again(&ctl, &trust, &next).await.expect("read");
        assert_eq!(again.signed, Vec::<String>::new());
        assert_eq!(again.left.len(), 2, "{again:?}");
        assert!(again.left[0].contains(&name(5)), "{again:?}");
        assert!(again.left[1].starts_with("150 more"), "{again:?}");
    });
}

/// The word ends the key at once. RED when the operator hears afterwards that the people of the group cannot sign in.
#[test]
fn the_question_says_that_nobody_signs_in_without_a_new_key() {
    let first = fixture::first("eu1", azlin_proto::placement::map::Rule::ONE_SERVER, 0);
    let mut map = with_keys(&first);
    let asks = |map: &ClusterMap, role, byte| {
        let (_, ends) = which(map, role, &name(byte)).expect("a key");
        question(&ends, "End it")
    };
    let sentence = "Until the map names a new key, nobody can sign in to this group.";
    assert!(asks(&map, Role::Group, 6).starts_with(sentence));
    // one that the identity key certified, and a payments key
    assert_eq!(asks(&map, Role::Group, 7), "End it?");
    assert_eq!(asks(&map, Role::Payments, 5), "End it?");
    map.groups.push(GroupKey {
        group: 0,
        key: public(8),
        from: map.created_at,
        until: None,
    });
    assert_eq!(asks(&map, Role::Group, 6), "End it?", "key 8 goes on");
}

/// A slip ends another key than the stolen one, or none, and the operator believes that it is done.
#[test]
fn a_slip_is_refused_and_says_what_the_map_names() {
    let first = fixture::first("eu1", azlin_proto::placement::map::Rule::ONE_SERVER, 0);
    let map = with_keys(&first);
    let why = |role, key: &str| which(&map, role, key).expect_err(key).to_string();
    let unknown = why(Role::Payments, &name(7));
    assert!(unknown.contains(&name(4)) && unknown.contains(&name(5)));
    assert!(!unknown.contains(&name(6)), "{unknown}");
    assert!(why(Role::Payments, &name(5)[..95]).contains(&name(5)));
    assert!(why(Role::Payments, &name(5).to_uppercase()).contains(&name(5)));
    assert!(why(Role::Payments, &name(6)).contains("azctl map group-key revoke"));
    assert!(why(Role::Group, &name(5)).contains("azctl map payments-key revoke"));

    let (_, ends) = which(&map, Role::Payments, &name(4)).expect("the replaced one");
    let Ends::Named { last, .. } = ends else {
        panic!("{ends:?}")
    };
    assert!(!last, "key 5 goes on");
}

/// RED when a day means its last second: the thief had the whole day.
#[test]
fn a_day_begins_with_its_first_second() {
    let now = 1_798_600_000; // 2026-12-30T03:06:40Z
    let from = |text: &str| from_when(text, now).map(|from| from.get());
    let day = from("2026-12-29").expect("a day");
    assert_eq!(rfc3339(day), "2026-12-29T00:00:00Z");
    assert_eq!(from("1798500000").expect("seconds"), 1_798_500_000);
    let time = from("2026-12-29T18:00:00Z").expect("a time");
    assert_eq!(time - day, 18 * HOUR);
    for text in [
        "",
        "yesterday",
        "2026-02-31",
        "-5",
        "2026-12-31",
        "1798600001",
    ] {
        assert!(from(text).is_err(), "{text}");
    }
}

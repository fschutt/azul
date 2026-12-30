use azlin_cluster_map::mark::MapEpoch;
use azlin_cluster_map::names::MapHash;

use super::*;
use crate::hrana::Value;
use crate::keys::Seed;

/// What the clock of the database says when azctl reads.
const NOW: i64 = 1_790_000_000;

fn seed(n: u8) -> Seed {
    Seed([n; 32])
}

fn pubkey(seed: &Seed) -> String {
    crate::b64(seed.identity().verifying_key().as_bytes())
}

/// Server 7, well, 20 seconds ago.
fn well() -> Facts {
    Facts {
        server: 7,
        said_at: NOW - 20,
        release: "v41".to_string(),
        started_at: NOW - 86_400,
        ready: Readiness::Ready,
        role: RaftRole::Follower,
        term: 12,
        applied: 900,
        raft_protocol: crate::raft::PROTOCOL,
        disk_used: 5,
        disk_total: 10,
        failed_disks: Vec::new(),
        missing: MissingPieces::Known(0),
        repair: RepairAhead::default(),
        last_scrub_at: 0,
        map: HeldMap::Map(
            MapMark::new(
                MapEpoch::new(4).expect("a number"),
                MapHash::of("the text of map 4"),
            )
            .expect("a map"),
        ),
        placed: PlacedPieces::NoneHere,
        databases: HeldList::None,
        group_key: GroupKey::NotMade,
    }
}

/// The row that the database has after `facts` were stored with `seed`'s signature, taken 20 seconds ago.
fn stored(facts: &Facts, seed: &Seed) -> WordRow {
    let stmt = SignedFacts::sign(facts, seed).expect("signs").stmt();
    let [Value::Text(text), Value::Text(sig), Value::Integer(server)] = stmt.args.as_slice() else {
        panic!("text, signature, server: {:?}", stmt.args);
    };
    assert_eq!(u64::try_from(*server), Ok(facts.server));
    WordRow {
        facts: Some(text.clone()),
        sig: Some(sig.clone()),
        received_at: Some(NOW - 20),
    }
}

fn read(row: &WordRow) -> Result<Word, NoWord> {
    Word::read(7, &pubkey(&seed(7)), Some(row), NOW)
}

#[test]
fn a_server_that_signed_is_read_as_it_said() {
    let word = read(&stored(&well(), &seed(7))).expect("its word");
    assert_eq!(*word.facts(), well());
    assert!(word.within(Secs::new(60)));
    let status = word.status();
    assert!(status.ready);
    assert_eq!(status.release.as_deref(), Some("v41"));
    assert!(status.rollout_blockers().is_empty(), "{status:?}");
}

/// Somebody who can write the database writes "ready" for a server that is off: without a signature, with one of his own, with the
/// word of another server, or with a word of this one that he changed.
#[test]
fn a_row_that_its_server_did_not_sign_never_says_well() {
    let good = stored(&well(), &seed(7));
    let unsigned = WordRow {
        sig: None,
        ..good.clone()
    };
    assert_eq!(read(&unsigned), Err(NoWord::NotSigned));
    let only_columns = WordRow {
        received_at: Some(NOW),
        ..WordRow::default()
    };
    assert_eq!(read(&only_columns), Err(NoWord::NotSigned));

    assert_eq!(
        read(&stored(&well(), &seed(9))),
        Err(NoWord::NotHis(Refused::BadSignature))
    );
    // server 8 is well and says so; its row does not speak for server 7
    let eight = Facts {
        server: 8,
        ..well()
    };
    assert_eq!(
        read(&stored(&eight, &seed(8))),
        Err(NoWord::NotHis(Refused::BadSignature))
    );
    // and a text about 8 under the number and the key of 7
    let text = serde_json::to_string(&eight).expect("a text");
    let mixed = NodeSigned::sign(FactsText { server: 7, text }, &seed(7));
    let mixed = WordRow {
        facts: Some(mixed.claimed().text.clone()),
        sig: Some(mixed.sig().to_string()),
        ..good.clone()
    };
    assert_eq!(read(&mixed), Err(NoWord::NotHis(Refused::NamesAnotherNode)));

    let ill = stored(
        &Facts {
            ready: Readiness::NotReady,
            ..well()
        },
        &seed(7),
    );
    let changed = WordRow {
        facts: ill.facts.map(|t| t.replace("not-ready", "ready")),
        ..ill
    };
    assert_eq!(read(&changed), Err(NoWord::NotHis(Refused::BadSignature)));
    assert_eq!(
        Word::read(7, &pubkey(&seed(7)), None, NOW),
        Err(NoWord::NoRow)
    );
}

/// The word of yesterday is signed too. Somebody writes it back and lets the database note the time of now.
#[test]
fn an_old_word_that_was_put_back_does_not_count_as_new() {
    let yesterday = Facts {
        said_at: NOW - 86_400,
        ..well()
    };
    let word = read(&stored(&yesterday, &seed(7))).expect("it is his word");
    assert!(!word.within(Secs::new(60)));
    assert!(!word.status().ready);
    // a server whose clock is two minutes off is still heard
    let behind = Facts {
        said_at: NOW - 140,
        ..well()
    };
    let word = read(&stored(&behind, &seed(7))).expect("his word");
    assert!(word.within(Secs::new(60)));
    assert!(word.status().ready);
}

/// A word that lies in the database for a while: the clock of the database alone says so.
#[test]
fn a_server_that_went_silent_is_not_within_the_minute() {
    let row = WordRow {
        received_at: Some(NOW - 300),
        ..stored(
            &Facts {
                said_at: NOW - 300,
                ..well()
            },
            &seed(7),
        )
    };
    let word = read(&row).expect("his word");
    assert!(!word.within(Secs::new(60)));
    assert_eq!(word.status().heard_age, Some(Secs::new(300)));
}

/// "It could not count" is not "none are missing", and groups short of pieces hold the next step as well.
#[test]
fn what_a_server_could_not_read_holds_the_next_step() {
    let blockers = |facts: Facts| {
        read(&stored(&facts, &seed(7)))
            .expect("his word")
            .status()
            .rollout_blockers()
    };
    assert!(!blockers(Facts {
        missing: MissingPieces::Unreadable,
        ..well()
    })
    .is_empty());
    let mut short = PgHealth::default();
    short.histogram.add(5);
    assert!(!blockers(Facts {
        placed: PlacedPieces::Report(Box::new(short)),
        ..well()
    })
    .is_empty());
    assert!(!blockers(Facts {
        ready: Readiness::NotReady,
        ..well()
    })
    .is_empty());
}

/// The form of the text. A server of today and an azctl of tomorrow stand beside each other during an update, so these names stay.
#[test]
fn the_text_of_a_word_has_these_names() {
    let refused = HeldList::Refused {
        uses: 3,
        offered: 4,
        databases: vec!["fleet".to_string()],
    };
    assert_eq!(
        serde_json::to_string(&refused).expect("a text"),
        r#"{"refused":{"uses":3,"offered":4,"databases":["fleet"]}}"#
    );
    assert_eq!(
        serde_json::to_string(&(Readiness::NotReady, MissingPieces::Known(3))).expect("a text"),
        r#"["not-ready",{"known":3}]"#
    );
    // a field that this program does not know is of a later release, and the rest of the word counts
    let text = serde_json::to_string(&well()).expect("a text");
    let later = text.replacen('{', r#"{"new_in_v50":1,"#, 1);
    assert_eq!(
        serde_json::from_str::<Facts>(&later).expect("reads"),
        well()
    );
    // one that is missing is no word
    let less = text.replace(r#""ready":"ready","#, "");
    assert!(serde_json::from_str::<Facts>(&less).is_err());
}

/// A server of the release before says no word about the key of the group. That is not "it has made none".
#[test]
fn a_server_that_does_not_speak_of_a_field_is_read_as_that() {
    let mut text: serde_json::Value = serde_json::to_value(well()).expect("a text");
    text.as_object_mut()
        .and_then(|fields| fields.remove("group_key"))
        .expect("the field");
    let facts: Facts = serde_json::from_value(text).expect("facts");
    assert_eq!(facts.group_key, GroupKey::DidNotSay);
}

//! Objects that are there: how they are read, deleted and listed.

use azlin_proto::contract4::native::Status;
use azlin_proto::raft::QuotaCheck;
use azlin_regbase::LeaderTime;
use azlin_wire::ids::RepositoryName;
use azlin_wire::refuse::{NotFound, Refusal};
use azlin_wire::values::Count;
use azlin_wire::verbs::ObjectClass;

use super::super::test_bed::*;
use super::*;

/// The length of a chunk of the store: a longer object lies in two.
const CHUNK: u64 = 4 << 20;

/// Asks for these names, and says what became of each.
async fn delete(bed: &Bed, guest: &Guest, names: &[&ObjectName]) -> Vec<Deleted> {
    let names = names.iter().map(|name| (*name).clone()).collect();
    let names = List::new(names).unwrap();
    let body = DeleteBody { names }.encode().unwrap();
    let got = bed.ask(guest, Delete { space: HERS }, &body).await;
    got.done::<DeleteAnswer>();
    Deletions::decode(&got.body).unwrap().outcomes.into_vec()
}

async fn list(
    bed: &Bed,
    guest: &Guest,
    class: ObjectClass,
    after: After,
    most: u64,
) -> (Vec<Listed>, Rest) {
    let ask = ObjectList {
        space: HERS,
        class,
        after,
        most: Count::new(most).unwrap(),
    };
    let got = bed.ask(guest, ask, b"").await;
    let rest = got.done::<ObjectListAnswer>().rest;
    let objects = Objects::decode(&got.body).unwrap().objects;
    (objects.into_vec(), rest)
}

/// What the other door writes under the name of a pack: its mark is an MD5.
fn written_by_the_other_door(bed: &Bed, name: &ObjectName) {
    let place = Place::object(&ALICE, &HERS, name);
    let meta = ObjectMeta {
        etag: "d41d8cd98f00b204e9800998ecf8427e".to_string(),
        ..ObjectMeta::default()
    };
    let put = RaftRequest::Put {
        bucket: place.bucket().as_str().to_string(),
        key: place.key().to_string(),
        meta,
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::of_quota(Some(azlin_proto::units::ByteSize::gib(1))),
    };
    let said = bed.desk.group.apply(&put);
    assert!(matches!(said, RaftResponse::Written { .. }), "{said:?}");
}

/// RED when a part begins or ends at another place, above all where one chunk of the store ends and the next one
/// begins.
#[tokio::test]
async fn a_part_is_the_part_that_was_asked_for() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(4 << 20);
    let whole = bytes.len() as u64;
    assert!(whole > CHUNK);
    let (name, _) = bed.store(&alice, HERS, &bytes).await;
    let count = |count| HowMuch::Bytes {
        count: ReadLength::new(count).unwrap(),
    };
    for (from, much, to) in [
        (0, HowMuch::ToTheEnd, whole),
        (0, count(24), 24),
        (100, count(1), 101),
        (CHUNK - 10, count(20), CHUNK + 10),
        (CHUNK, count(5), CHUNK + 5),
        (whole - 100, HowMuch::ToTheEnd, whole),
        // it ends where the object ends
        (whole - 100, count(5_000), whole),
        // a client that has all of it and does not know that yet asks for what comes after
        (whole, HowMuch::ToTheEnd, whole),
        (whole + 1, count(1), whole + 1),
    ] {
        let ask = get(&name, from, much);
        let got = bed.ask(&alice, ask.clone(), b"").await;
        let told = got.done::<ObjectGetAnswer>();
        assert_eq!(told.answers(&ask), Ok(()), "{ask:?}");
        let part = &bytes[from.min(whole) as usize..to.min(whole) as usize];
        assert!(got.whole && got.body == part, "{ask:?}");
    }
}

/// RED when "I cannot read" becomes "it is not there": the device then deletes its own copy too, or sends
/// everything again.
#[tokio::test]
async fn what_cannot_be_read_is_not_missing() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    bed.desk.around().fault = Some(Fault::NoRows);
    let got = bed.read(&alice, &name).await;
    assert_eq!(got.status(), Status::RetryAfter);
    let ask = ObjectList {
        space: HERS,
        class: ObjectClass::Pack,
        after: After::Start,
        most: Count::new(10).unwrap(),
    };
    let got = bed.ask(&alice, ask, b"").await;
    assert_eq!(got.status(), Status::RetryAfter);

    bed.desk.around().fault = None;
    written_by_the_other_door(&bed, &name);
    let got = bed.read(&alice, &name).await;
    assert_eq!(got.status(), Status::RetryAfter);
}

/// The row is there, and no disk gives its pieces. RED when the answer begins with "ok" before a piece was read.
#[tokio::test]
async fn an_object_without_its_bytes_is_no_answer_that_breaks_off() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    bed.desk.break_disks();
    let got = bed.read(&alice, &name).await;
    assert_eq!(got.status(), Status::RetryAfter);
    assert_eq!(bed.desk.around().turns, 8, "a place was not given back");
}

/// Nothing was ever brought back from a copy here. RED when the node makes a record up.
#[tokio::test]
async fn there_is_no_record_of_a_restore() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let ask = ObjectGet {
        object: Wanted::Restore {
            number: azlin_seams::RestoreEpoch::new(1),
        },
        ..get(&name, 0, HowMuch::ToTheEnd)
    };
    let got = bed.ask(&alice, ask, b"").await;
    let what = Missing::Restore;
    let missing: Refusal = NotFound { what }.into();
    assert_eq!(got.refused(), missing);
}

/// RED when the outcomes come in the order in which the deletes ended, or when one that was not there counts as
/// deleted.
#[tokio::test]
async fn each_name_has_its_own_outcome() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (one, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let (two, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let never = name_of(&pack(1_000));
    let gone = delete(&bed, &alice, &[&one, &never, &two]).await;
    assert_eq!(gone, [Deleted::Gone, Deleted::NotThere, Deleted::Gone]);
    assert_eq!(bed.read(&alice, &one).await.status(), Status::NotFound);
    assert_eq!(delete(&bed, &alice, &[&one]).await, [Deleted::NotThere]);
}

/// RED when an answer that got lost counts as "gone" or as "not there".
#[tokio::test]
async fn a_delete_without_an_answer_is_not_known() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (one, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let (two, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    bed.desk.around().fault = Some(Fault::LostBefore("Delete"));
    let gone = delete(&bed, &alice, &[&one, &two]).await;
    let why = WhyNotKnown::NoAnswer;
    assert_eq!(gone, [Deleted::NotKnown { why }, Deleted::Gone]);
    assert_eq!(bed.read(&alice, &one).await.status(), Status::Ok);
}

/// Somebody used the recovery code of the account. For a while nobody deletes, because it may have been a thief.
/// RED when a device that was signed in before still can.
#[tokio::test]
async fn nobody_deletes_while_the_account_waits() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let until = NOW as i64 + 60;
    bed.desk
        .change(&ALICE, |row| row.lockdown_until = Some(until));
    let time = LeaderTime::from_secs(NOW + 60);
    let held = Held::Until { time };
    let never = name_of(&pack(1_000));
    // whether it is there is no secret from the one who may read it, but nobody looked
    let outcomes = delete(&bed, &alice, &[&name, &never]).await;
    assert_eq!(outcomes, [Deleted::Locked { held }; 2]);
    assert!(!bed.desk.entries().contains(&"Delete"));
    assert_eq!(bed.read(&alice, &name).await.status(), Status::Ok);

    bed.desk.around().now = NOW + 60;
    assert_eq!(delete(&bed, &alice, &[&name]).await, [Deleted::Gone]);
}

/// RED when a list leaves something out where one part ends and the next one begins, or when it has something that
/// is no pack.
#[tokio::test]
async fn a_list_in_parts_is_the_whole_list() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let mut names = Vec::new();
    for _ in 0..5 {
        names.push(bed.store(&alice, HERS, &pack(500)).await.0);
    }
    let bytes = pack(700);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let name = RepositoryName::parse("config").unwrap();
    let config = ObjectName::Repository { name };
    let ask = commit(HERS, upload, config.clone());
    let told = bed.ask(&alice, ask, b"").await;
    let told = told.done::<azlin_wire::verbs::PackCommitAnswer>();

    let shelf = Shelf::of(&ALICE, &HERS, ObjectClass::Pack);
    names.sort_by_key(|name| shelf.key(name));
    for most in [1, 2, 3, 5, 6] {
        let (mut all, mut after) = (Vec::new(), After::Start);
        loop {
            let (part, rest) = list(&bed, &alice, ObjectClass::Pack, after, most).await;
            assert!(part.len() as u64 <= most);
            all.extend(part.into_iter().map(|object| object.name));
            match rest {
                Rest::End => break,
                Rest::More => {
                    let name = all
                        .last()
                        .expect("a part that goes on has a last name")
                        .clone();
                    after = After::Name { name };
                }
            }
        }
        assert_eq!(all, names, "in parts of {most}");
    }

    let (part, rest) = list(&bed, &alice, ObjectClass::Repository, After::Start, 9).await;
    assert_eq!(rest, Rest::End);
    let line = Listed {
        name: config,
        length: ObjectLength::new(bytes.len() as u64).unwrap(),
        version: told.version,
        time: told.time,
    };
    assert_eq!(part, [line]);
    let (part, _) = list(&bed, &alice, ObjectClass::Drop, After::Start, 9).await;
    assert!(part.is_empty());
}

/// RED when a list ends at an object that this door did not write: the packs behind it then look lost.
#[tokio::test]
async fn a_list_goes_on_behind_what_is_not_ours() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let mut names = Vec::new();
    for _ in 0..4 {
        names.push(bed.store(&alice, HERS, &pack(500)).await.0);
    }
    let shelf = Shelf::of(&ALICE, &HERS, ObjectClass::Pack);
    names.sort_by_key(|name| shelf.key(name));
    let mine = names.split_off(2);
    for name in &names {
        written_by_the_other_door(&bed, name);
    }
    let (part, _) = list(&bed, &alice, ObjectClass::Pack, After::Start, 1).await;
    let part: Vec<ObjectName> = part.into_iter().map(|object| object.name).collect();
    assert_eq!(part, mine[..1]);
}

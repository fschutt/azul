//! Objects that are there: how they are read, deleted and listed.

use azlin_content::pack::pack_name;
use azlin_creds::AppPerms;
use azlin_proto::contract4::native::Status;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse};
use azlin_regbase::{DayStart, LeaderTime};
use azlin_registry::check::Places;
use azlin_registry::dispatch::sync::NoSync;
use azlin_registry::rows::AccountState;
use azlin_registry::sync_rows::FilesBack;
use azlin_seams::ByteCount;
use azlin_wire::ids::Again;
use azlin_wire::refuse::{Forbidden, NotFound, Refusal, WhyForbidden, WhyWait};
use azlin_wire::values::{Count, ObjectLength, Setting, WhyNotKnown};
use azlin_wire::verbs::{
    Deleted, Deletions, Held, Listed, Needed, ObjectClass, Rest, WhichObjects,
};

use super::super::allowed::{May, Yes};
use super::super::names::{Place, Shelf};
use super::super::session::Guest;
use super::super::test_bed::*;
use super::*;

/// The length of a chunk of the store: a longer object lies in two.
const CHUNK: u64 = 4 << 20;

/// Sends a signed order to delete.
async fn delete(bed: &Bed, guest: &Guest) -> Got {
    let body = record().encode().unwrap();
    bed.ask(guest, ObjectDelete { space: HERS }, &body).await
}

/// The registry did an order, and this became of each object.
fn did(again: Again, outcomes: &[Deleted]) -> SyncReply {
    let outcomes = List::new(outcomes.to_vec()).unwrap();
    SyncReply::Ordered(OrderDone {
        again,
        says: OrderSays::Deleted(Deletions { outcomes }),
    })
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
        which: WhichObjects::There,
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
        which: WhichObjects::There,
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

/// What the registry gets is what somebody signed. RED when the node changes a byte of it, or takes another space or account
/// than those of the right.
#[tokio::test]
async fn a_delete_is_a_signed_order_to_the_registry() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let until = LeaderTime::from_secs(NOW + HOUR);
    let outcomes = [
        Deleted::Gone,
        Deleted::NotThere,
        Deleted::Locked {
            held: Held::LegalHold,
        },
        Deleted::TooFresh { until },
        Deleted::NotKnown {
            why: WhyNotKnown::Unreadable,
        },
    ];
    for again in [Again::Now, Again::Already] {
        bed.desk.will_say(did(again, &outcomes));
        let got = delete(&bed, &alice).await;
        assert_eq!(got.done::<ObjectDeleteAnswer>().again, again);
        let told = Deletions::decode(&got.body).unwrap();
        assert_eq!(told.outcomes.as_slice(), outcomes);
    }
    let order = SyncCmd::Order(GivenOrder {
        account: ALICE,
        space: HERS,
        way: OrderWay::Delete,
        record: record(),
    });
    assert_eq!(bed.desk.sync_orders(), [order.clone(), order]);
}

/// RED when an answer that got lost counts as "nothing was done": somebody else may then have lost the file already, and
/// this device still shows it.
#[tokio::test]
async fn a_delete_without_an_answer_is_not_known() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    for lost in [Fault::LostBefore("Registry"), Fault::LostAfter("Registry")] {
        bed.desk.around().fault = Some(lost);
        bed.desk.will_say(did(Again::Now, &[Deleted::Gone]));
        assert_eq!(
            delete(&bed, &alice).await.waits(),
            WhyWait::Node,
            "{lost:?}"
        );
        bed.desk.around().replies.clear();
    }
    bed.desk.around().fault = Some(Fault::NoLeader);
    assert_eq!(delete(&bed, &alice).await.waits(), WhyWait::TooFew);
}

/// Bob is a guest in Alice's space, and the days of her ban are over. His own account is as good as ever. RED when the state of
/// the account of whoever asks counts, and not that of the one that has the files.
#[tokio::test]
async fn a_guest_reads_nothing_in_a_closed_account() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let person = bed.authority.app(BOB, &[(HERS, AppPerms::READ)]);
    let yes = May::Yes(Yes {
        owner: Some(ALICE),
        space: Some(HERS),
        places: Places::default(),
    });
    {
        let mut around = bed.desk.around();
        around.rights.insert(person.member, yes.clone());
        around.rights_of_the_leader.insert(person.member, yes);
    }
    let bob = bed.guest(&person).await;
    assert_eq!(bed.read(&bob, &name).await.status(), Status::Ok);
    let over = DayStart::of(LeaderTime::from_secs(NOW - 48 * HOUR));
    bed.desk.change(&BOB, |row| row.ban_until = Some(over));
    assert_eq!(bed.read(&bob, &name).await.status(), Status::Ok);
    bed.desk.change(&ALICE, |row| row.ban_until = Some(over));
    let got = bed.read(&bob, &name).await;
    // not "your account is closed": his device would sign him out
    let why = WhyForbidden::Role;
    assert_eq!(got.refused(), Forbidden { why }.into());
    assert!(got.body.is_empty());
}

/// The registry says no, for example because the space has another key by now. RED when that sounds like "deleted".
#[tokio::test]
async fn an_order_that_the_registry_refuses_is_refused() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let full = NoSync::LogsFull {
        used: ByteCount::new(9),
        most: ByteCount::new(8),
    };
    bed.desk.will_say(SyncReply::No(full.clone()));
    let got = delete(&bed, &alice).await;
    let (told, body) = full.told();
    assert_eq!((got.refused(), &got.body), (told, &body));
}

/// Alice has asked for the end of her account, and has some days to think again. Until then it is read, and nobody takes
/// anything out of it. RED when a device still can, or when it cannot after she has stopped it.
#[tokio::test]
async fn nobody_deletes_in_an_account_that_is_being_deleted() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let state = |state| bed.desk.change(&ALICE, |row| row.state = state);
    state(AccountState::Deleting);
    let why = WhyForbidden::ReadOnly;
    let got = delete(&bed, &alice).await;
    assert_eq!(got.refused(), Forbidden { why }.into());
    assert!(bed.desk.sync_orders().is_empty());
    assert_eq!(bed.read(&alice, &name).await.status(), Status::Ok);

    state(AccountState::Writable);
    bed.desk.will_say(did(Again::Now, &[Deleted::Gone]));
    assert_eq!(delete(&bed, &alice).await.status(), Status::Ok);
}

/// RED when somebody who may only read deletes, or when a body that is no record gets to the registry.
#[tokio::test]
async fn an_order_that_nobody_may_give_or_read_goes_nowhere() {
    let bed = Bed::new();
    let reader = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let reader = bed.guest(&reader).await;
    let why = WhyForbidden::Role;
    let got = delete(&bed, &reader).await;
    assert_eq!(got.refused(), Forbidden { why }.into());

    let alice = bed.alice().await;
    let good = record().encode().unwrap();
    for wrong in [&good[..good.len() - 1], &[good.as_slice(), b"x"].concat()] {
        let ask = ObjectDelete { space: HERS };
        let got = bed.ask(&alice, ask, wrong).await;
        assert_eq!(got.status(), Status::BadRequest);
    }
    assert!(bed.desk.sync_orders().is_empty());
}

/// Papers that a customer sent to a request of the space. RED when a program that only reads the space gets them, or hears whether they are there.
#[tokio::test]
async fn a_reader_gets_no_file_that_lies_in_a_request() {
    let bed = Bed::new();
    let reader = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let (reader, alice) = (bed.guest(&reader).await, bed.alice().await);
    let papers = ObjectName::Drop {
        request: azlin_regbase::RequestId::from_bytes([1; 16]),
        drop: azlin_regbase::DropId::from_bytes([2; 16]),
    };
    let of_requests = ObjectList {
        space: HERS,
        class: ObjectClass::Drop,
        which: WhichObjects::There,
        after: After::Start,
        most: Count::new(10).unwrap(),
    };
    let why = WhyForbidden::Role;
    let no: Refusal = Forbidden { why }.into();
    for much in [
        HowMuch::ToTheEnd,
        HowMuch::Bytes {
            count: ReadLength::new(1).unwrap(),
        },
    ] {
        let got = bed.ask(&reader, get(&papers, 0, much), b"").await;
        assert_eq!(got.refused(), no, "{much:?}");
        let got = bed.ask(&alice, get(&papers, 0, much), b"").await;
        assert_eq!(got.status(), Status::NotFound, "{much:?}");
    }
    let got = bed.ask(&reader, of_requests.clone(), b"").await;
    assert_eq!(got.refused(), no);
    let got = bed.ask(&alice, of_requests, b"").await;
    assert_eq!(got.done::<ObjectListAnswer>().rest, Rest::End);

    // the files of the space he reads as before
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    assert_eq!(bed.read(&reader, &name).await.status(), Status::Ok);
    let (files, _) = list(&bed, &reader, ObjectClass::Pack, After::Start, 10).await;
    assert_eq!(files.len(), 1);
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
    let config = part("config");
    let told = bed.part(&alice, "config", &bytes).await;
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
        hash: pack_name(&bytes),
        time: told.time,
        hidden_until: Setting::Unset,
        // no head has named it yet
        needed: Needed::Unnamed { since: told.time },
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

/// RED when a deleted file is still in the list of those that are there, and when nobody finds it among the deleted ones: it
/// could come back, and nobody would know its name.
#[tokio::test]
async fn deleted_objects_have_a_list_of_their_own() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (stays, _) = bed.store(&alice, HERS, &pack(500)).await;
    let (goes, _) = bed.store(&alice, HERS, &pack(500)).await;
    bed.hide(&goes);
    for (which, wanted) in [(WhichObjects::There, stays), (WhichObjects::Hidden, goes)] {
        let ask = ObjectList {
            space: HERS,
            class: ObjectClass::Pack,
            which,
            after: After::Start,
            most: Count::new(10).unwrap(),
        };
        let got = bed.ask(&alice, ask, b"").await;
        assert_eq!(got.done::<ObjectListAnswer>().rest, Rest::End);
        let objects = Objects::decode(&got.body).unwrap().objects.into_vec();
        let names: Vec<ObjectName> = objects.into_iter().map(|object| object.name).collect();
        assert_eq!(names, [wanted], "{which:?}");
    }
}

/// A program looks into the list what is left to clear away. RED when a server that may be behind gives one: an object that is
/// missing there would stay for ever.
#[tokio::test]
async fn an_old_list_is_no_answer() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    bed.store(&alice, HERS, &pack(500)).await;
    bed.desk.around().fault = Some(Fault::NoLeader);
    let ask = ObjectList {
        space: HERS,
        class: ObjectClass::Pack,
        which: WhichObjects::There,
        after: After::Start,
        most: Count::new(10).unwrap(),
    };
    let got = bed.ask(&alice, ask, b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
}

/// The storage was lost, and its files come back out of a copy one by one. RED when somebody hears "it is not there" of a file that comes in an hour:
/// his device then takes the folder for damaged. RED too when the servers go on like that after the last file has come.
#[tokio::test]
async fn a_file_that_is_still_on_its_way_is_not_called_gone() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let (here, _) = bed.store(&laptop, HERS, &pack(1_000)).await;
    let coming = name_of(&pack(2_000));
    bed.desk.around().comes_back();
    assert_eq!(bed.read(&laptop, &here).await.status(), Status::Ok);
    let later = bed.read(&laptop, &coming).await.waits();
    assert_eq!(later, WhyWait::SetBack);
    let ask = ObjectList {
        space: HERS,
        class: ObjectClass::Pack,
        which: WhichObjects::There,
        after: After::Start,
        most: Count::new(10).unwrap(),
    };
    let later = bed.ask(&laptop, ask, b"").await.waits();
    assert_eq!(later, WhyWait::SetBack);

    bed.desk.around().files_of_the_copy(FilesBack::All);
    let gone = bed.read(&laptop, &coming).await;
    assert_eq!(gone.status(), Status::NotFound);
    let (objects, _) = list(&bed, &laptop, ObjectClass::Pack, After::Start, 10).await;
    assert_eq!(objects.len(), 1);
}

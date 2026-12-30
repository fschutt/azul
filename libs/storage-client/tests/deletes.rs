//! What is listed, and what may be deleted.

mod common;

use std::collections::BTreeSet;

use azlin_client::{Found, HeadStep, Instead, Named, OtherOrder, StillNeeded, Unneeded};
use azlin_content::{pack::SealedPack, PackId};
use azlin_contract::native::Verb;
use azlin_sync_node::Order;
use azlin_wire::{
    ids::{DropId, ObjectName, RepositoryName, RequestId},
    limits::NAMES_MOST,
    verbs::{After, Deleted, ObjectClass, Returned, WhichObjects},
};
use common::{
    device::{Device, Shared},
    seal::sealed,
    storage::Storage,
    OTHER_SPACE, SPACE,
};

const ANNA: u8 = 1;

/// A device with one entry in the storage, and these packs beside it.
async fn anna_with(storage: &Storage, plain: &[&[u8]]) -> (Device, Vec<Named>) {
    let anna = Device::new(storage, &Shared::default(), ANNA).await;
    anna.add("1.txt");
    anna.sync(None).await.unwrap();
    let mut packs = Vec::new();
    for plain in plain {
        let pack = sealed(SPACE, plain);
        packs.push(named(&pack));
        anna.client.store(SPACE, pack).await.unwrap();
    }
    packs.sort();
    (anna, packs)
}

fn named(pack: &SealedPack) -> Named {
    Named {
        name: ObjectName::Pack { id: pack.id() },
        hash: pack.name(),
    }
}

fn id_of(object: &Named) -> PackId {
    match &object.name {
        ObjectName::Pack { id } => *id,
        other => panic!("{other:?} is no pack"),
    }
}

/// What is deleted is hidden first. It stands in the list of the hidden ones, and another signed order brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_stored_is_listed_and_what_is_deleted_can_come_back() {
    let storage = Storage::start(1);
    let (anna, packs) = anna_with(&storage, &[b"one", b"two", b"six"]).await;
    let names: Vec<ObjectName> = packs.iter().map(|pack| pack.name.clone()).collect();
    let list_of = |which, after| {
        let list = anna.client.list(SPACE, ObjectClass::Pack, which, after);
        async move { list.await.unwrap().to_show().clone() }
    };
    let list = |after| list_of(WhichObjects::There, after);
    let page = list(After::Start).await;
    let listed: Vec<ObjectName> = page.objects.iter().map(|it| it.name.clone()).collect();
    assert_eq!((&listed, page.next), (&names, None));
    let after = After::Name {
        name: names[0].clone(),
    };
    assert_eq!(list(after).await.objects.len(), 2);

    let base = anna.stands().await;
    let gone = Unneeded::after(&base, packs[..2].to_vec(), Instead::NothingWasNeeded).unwrap();
    let order = anna.orders(gone.order());
    let gone = gone.ordered(order).unwrap();
    let is_gone = |object: &Named| (object.clone(), Deleted::Gone);
    let all_gone: Vec<_> = packs[..2].iter().map(is_gone).collect();
    // The same order once more, as after a lost answer, has the same answer.
    for _ in 0..2 {
        let became = anna.client.delete(&gone).await.unwrap();
        assert_eq!(became.to_show(), &all_gone);
    }
    assert_eq!(storage.state().orders, [gone.record().clone()]);
    assert_eq!(list(After::Start).await.objects.len(), 1);
    let id = id_of(&packs[0]);
    assert_eq!(anna.client.pack(SPACE, id).await.unwrap(), Found::NotThere);
    let hidden = list_of(WhichObjects::Hidden, After::Start).await;
    let hidden: Vec<ObjectName> = hidden.objects.iter().map(|it| it.name.clone()).collect();
    assert_eq!(hidden, names[..2]);

    let back = vec![packs[0].clone()];
    let order = anna.orders(Order::Back {
        names: back.clone(),
    });
    let returned = anna.client.restore(&order).await.unwrap();
    assert_eq!(returned.to_show()[..], [(back[0].clone(), Returned::There)]);
    let found = anna.client.pack(SPACE, id).await.unwrap();
    assert!(matches!(found, Found::Here(_)), "{found:?}");
}

/// The person signs an order for one pack, and the program has worked out two others by then. What stands in the log of orders later is
/// what was deleted, so the two do not go together.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_about_something_else_deletes_nothing() {
    let storage = Storage::start(1);
    let (mut anna, packs) = anna_with(&storage, &[b"one", b"two"]).await;
    let base = anna.stands().await;
    let of = |packs: &[Named]| {
        Unneeded::after(&base, packs.to_vec(), Instead::NothingWasNeeded).unwrap()
    };
    let names = packs.clone();
    let others = [
        anna.orders(of(&packs[..1]).order()),
        // It brings them back.
        anna.orders(Order::Back { names }),
        {
            anna.space = OTHER_SPACE;
            anna.orders(of(&packs).order())
        },
    ];
    for order in others {
        assert_eq!(of(&packs).ordered(order), Err(OtherOrder));
    }
    anna.space = SPACE;
    let order = anna.orders(of(&packs).order());
    assert!(of(&packs).ordered(order).is_ok());
}

/// The storage has all three packs, and its list lacks the second one. Whoever takes that for "gone"
/// loses the files in it. The client says which pack to ask for, it deletes nothing, here or there, and
/// the pack is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_without_a_pack_deletes_nothing() {
    let storage = Storage::start(3);
    let (anna, packs) = anna_with(&storage, &[b"one", b"two", b"six"]).await;
    let ids: BTreeSet<PackId> = packs.iter().map(id_of).collect();
    let missing = || async {
        let told = anna.client.not_listed(SPACE, &ids).await.unwrap();
        told.to_ask_next().clone()
    };
    assert_eq!(missing().await, []);

    storage.state().unlisted.insert(packs[1].name.clone());
    let there = storage.state().objects.len();
    assert_eq!(missing().await, [id_of(&packs[1])]);
    for pack in &packs {
        let found = anna.client.pack(SPACE, id_of(pack)).await.unwrap();
        assert!(matches!(found, Found::Here(_)), "{pack:?}");
    }
    let state = storage.state();
    assert_eq!(state.count(Verb::ObjectDelete), 0);
    assert_eq!(state.objects.len(), there);
}

/// The list has more than one page, and the pack that is asked for stands on the second one.
#[tokio::test(flavor = "multi_thread")]
async fn a_pack_on_the_second_page_is_listed() {
    let storage = Storage::start(1);
    let (anna, packs) = anna_with(&storage, &[b"one"]).await;
    let last = ObjectName::Pack {
        id: PackId::from_bytes([0xff; 16]),
    };
    {
        let mut state = storage.state();
        let object = state.objects[&(SPACE, packs[0].name.clone())].clone();
        for number in 0..u128::from(NAMES_MOST) {
            let id = PackId::from_bytes(number.to_be_bytes());
            let name = ObjectName::Pack { id };
            state.objects.insert((SPACE, name), object.clone());
        }
        state.objects.insert((SPACE, last.clone()), object);
    }
    let before = storage.state().count(Verb::ObjectList);
    let (first, last) = (PackId::from_bytes([0; 16]), PackId::from_bytes([0xff; 16]));
    let nowhere = PackId::from_bytes([0xfe; 16]);
    let named = BTreeSet::from([first, nowhere, last]);
    let told = anna.client.not_listed(SPACE, &named).await.unwrap();
    assert_eq!(told.to_show()[..], [nowhere]);
    assert_eq!(storage.state().count(Verb::ObjectList) - before, 2);

    // The page that has the last of them is the last one that is read.
    let before = storage.state().count(Verb::ObjectList);
    let named = BTreeSet::from([first]);
    let told = anna.client.not_listed(SPACE, &named).await.unwrap();
    assert_eq!(told.to_show()[..], []);
    assert_eq!(storage.state().count(Verb::ObjectList) - before, 1);
}

/// A new laptop hears that the space never had a head. It knows of no file, so by its own reckoning
/// nobody needs any of the packs.
#[tokio::test(flavor = "multi_thread")]
async fn who_knows_no_head_deletes_nothing() {
    let storage = Storage::start(1);
    let laptop = Device::new(&storage, &Shared::default(), ANNA).await;
    let HeadStep::NoneYet(base) = laptop.look(None).await else {
        panic!("nobody has made a head");
    };
    let pack = named(&sealed(SPACE, b"a file"));
    let gone = Unneeded::after(&base, vec![pack], Instead::NothingWasNeeded);
    assert_eq!(gone, Err(StillNeeded::NoHead));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_order_that_cannot_be_right_is_none() {
    let storage = Storage::start(1);
    let (anna, packs) = anna_with(&storage, &[b"one", b"two"]).await;
    let base = anna.stands().await;
    let order = |objects, instead| Unneeded::after(&base, objects, instead);
    let nothing = Instead::NothingWasNeeded;

    let other = Named {
        hash: packs[1].hash,
        ..packs[0].clone()
    };
    let name = other.name.clone();
    let numbered = |number| Named {
        name: ObjectName::Repository {
            name: RepositoryName::parse(&format!("log/{number}")).unwrap(),
        },
        hash: packs[0].hash,
    };
    let too_many: Vec<Named> = (0..=NAMES_MOST).map(numbered).collect();
    let entry = numbered(1);
    let with_another_hash = Named {
        hash: packs[1].hash,
        ..entry.clone()
    };
    let same_name = entry.name.clone();
    let cases = [
        (vec![], nothing, StillNeeded::Count { count: 0 }),
        // Nobody can say which of the two is meant.
        (
            vec![entry, with_another_hash],
            nothing,
            StillNeeded::OtherHash { name: same_name },
        ),
        (
            too_many,
            nothing,
            StillNeeded::Count {
                count: NAMES_MOST as usize + 1,
            },
        ),
        (vec![other], nothing, StillNeeded::OtherHash { name }),
        // It says that the content was written again, and names no pack that has it.
        (
            packs.clone(),
            Instead::WrittenAgain(&[]),
            StillNeeded::NotInThisSpace,
        ),
    ];
    for (objects, instead, why) in cases {
        assert_eq!(order(objects, instead), Err(why));
    }
    // Whoever names one twice means it once.
    let twice = [&packs[..], &packs[..]].concat();
    assert_eq!(order(twice, nothing).unwrap().objects(), packs);
}

/// A program takes a mail out of a file request and then has it deleted. That way asks for no head, because such a file is in no state of the space.
/// So it is not there for a pack: a device that knows no state of the space could otherwise have the plans of everybody deleted.
#[test]
fn only_files_of_a_request_are_taken_in() {
    let mail = Named {
        name: ObjectName::Drop {
            request: RequestId::from_bytes([1; 16]),
            drop: DropId::from_bytes([2; 16]),
        },
        hash: sealed(SPACE, b"a mail").name(),
    };
    let takes = |objects| Unneeded::taken_in(SPACE, objects, Instead::NothingWasNeeded);
    let taken = takes(vec![mail.clone()]).unwrap();
    assert_eq!(taken.objects(), std::slice::from_ref(&mail));
    let entry = Named {
        name: ObjectName::Repository {
            name: RepositoryName::parse("log/a7-3f9c").unwrap(),
        },
        ..mail.clone()
    };
    for other in [named(&sealed(SPACE, b"the plans")), entry] {
        let why = StillNeeded::NoFileOfARequest {
            name: other.name.clone(),
        };
        assert_eq!(takes(vec![mail.clone(), other]), Err(why));
    }
}

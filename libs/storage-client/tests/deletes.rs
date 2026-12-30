//! What is listed, and what may be deleted.

mod common;

use std::collections::BTreeSet;

use azlin_client::{Found, HeadStep, Instead, Named, StillNeeded, Unneeded};
use azlin_content::{pack::SealedPack, PackId};
use azlin_contract::native::Verb;
use azlin_wire::{
    ids::ObjectName,
    limits::NAMES_MOST,
    verbs::{After, Deleted, ObjectClass, Rest},
};
use common::{
    device::{Device, Shared},
    seal::sealed,
    storage::Storage,
    SPACE,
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

#[tokio::test(flavor = "multi_thread")]
async fn what_is_stored_is_listed_and_what_is_deleted_is_gone() {
    let storage = Storage::start(1);
    let (anna, packs) = anna_with(&storage, &[b"one", b"two", b"six"]).await;
    let names: Vec<ObjectName> = packs.iter().map(|pack| pack.name.clone()).collect();
    let list = |after| anna.client.list(SPACE, ObjectClass::Pack, after);
    let page = list(After::Start).await.unwrap();
    let page = page.to_show();
    let listed: Vec<ObjectName> = page.objects.iter().map(|it| it.name.clone()).collect();
    assert_eq!((&listed, page.rest), (&names, Rest::End));
    let after = After::Name {
        name: names[0].clone(),
    };
    assert_eq!(list(after).await.unwrap().to_show().objects.len(), 2);

    let base = anna.stands().await;
    let gone = Unneeded::after(&base, packs[..2].to_vec(), Instead::NothingWasNeeded).unwrap();
    let became = anna.client.delete(&gone).await.unwrap();
    assert_eq!(
        became.to_show()[..],
        [
            (names[0].clone(), Deleted::Gone),
            (names[1].clone(), Deleted::Gone)
        ]
    );
    let left = list(After::Start).await.unwrap();
    assert_eq!(left.to_show().objects.len(), 1);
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
    let cases = [
        (vec![], nothing, StillNeeded::Count { count: 0 }),
        (
            vec![packs[0].clone(); NAMES_MOST as usize + 1],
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
    assert!(order(packs.clone(), nothing).is_ok());
}

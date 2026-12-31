use azlin_keys::{Epoch, KeyId, MemberId, Secret, SeededEntropy};
use azlin_wire::{head::Header as _, question::Ask as _, values::Envelope};

use super::*;
use crate::{
    list::NotRead,
    request::SendBack,
    testing::{send_to, shared, Storage, CHEAP, SPACE},
    visit::{Files, Next, Program, Shown, Visit},
};

const BASE: &str = "https://drive.azlin.io";
const FILES: [(&str, &[u8]); 2] = [
    ("Offer/plan.txt", b"the plan"),
    ("Offer/price.txt", b"12 EUR"),
];
const BEN: MemberId = MemberId::from_bytes([2; 16]);

fn space_key() -> SealKey {
    SealKey {
        epoch: Epoch::FIRST,
        key: Secret::from_bytes([3; 32]),
    }
}

fn wish(audience: Audience) -> Wish<'static> {
    Wish {
        space: SPACE,
        kind: LinkKind::FolderSnapshot,
        options: plain(audience),
        title: Some("Offer"),
        message: Some("Hello Ben"),
        request: None,
        comments: None,
        wraps: Vec::new(),
    }
}

fn draw(audience: &Audience, password: Option<&str>, entropy: &mut SeededEntropy) -> NewLink {
    NewLink::draw_at(CHEAP, &Policy::strongest(), audience, password, entropy).unwrap()
}

/// A storage that has got the question and the body as bytes.
fn storage(link: &NewLink, wish: &Wish<'_>, entropy: &mut SeededEntropy) -> Storage {
    let (files, packs) = shared(&FILES, entropy);
    let list = link.own().seal_list(&files, entropy).unwrap();
    let (ask, parts) = link
        .create(wish, list.id(), &files, &space_key(), entropy)
        .unwrap();
    ask.check().unwrap();
    let ask = LinkCreate::decode(&ask.encode().unwrap()).unwrap();
    let parts = LinkParts::decode(&parts.encode().unwrap()).unwrap();
    assert_eq!(ask.manifest, ObjectName::Pack { id: list.id() });
    assert_eq!(parts.grants, files.grants().unwrap());
    Storage::after(ask, &parts, list.into_bytes(), packs)
}

fn visit(link: &NewLink, program: Program, storage: &mut Storage) -> Visit {
    let mut visit = Visit::new(link.own().address(BASE, link.id()).unwrap(), program);
    storage.drive(&mut visit);
    visit.open();
    storage.drive(&mut visit);
    visit
}

fn files(visit: &Visit) -> Files {
    match visit.next() {
        Next::Show(Shown::Files(files)) => files.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_link_that_is_made_here_opens_for_a_visitor() {
    let mut entropy = SeededEntropy::from_u64(1);
    let link = draw(&Audience::Anyone, None, &mut entropy);
    let anna = send_to(1);
    let wish = Wish {
        request: Some(&anna),
        ..wish(Audience::Anyone)
    };
    let mut storage = storage(&link, &wish, &mut entropy);
    let seen = files(&visit(&link, Program::Browser, &mut storage));
    assert_eq!(seen.title.as_deref(), Some("Offer"));
    assert_eq!(seen.message.as_deref(), Some("Hello Ben"));
    assert_eq!(seen.request, SendBack::To(Box::new(anna)));
    let names: Vec<&str> = seen.list.files.iter().map(|file| &*file.name).collect();
    assert_eq!(names, ["Offer/plan.txt", "Offer/price.txt"]);
    assert_eq!(link.own().for_people(), None);
}

/// A link for Ben, with a password. Somebody who has the address and the password still has no key, and neither has the storage.
#[test]
fn a_link_for_named_people_needs_the_key_in_the_envelope() {
    let mut entropy = SeededEntropy::from_u64(1);
    let people = Audience::People {
        people: List::new(vec![BEN]).unwrap(),
    };
    let link = draw(&people, Some("apple tree"), &mut entropy);
    let key = *link.own().for_people().unwrap();
    let envelope = Envelope::new(vec![1, 2, 3]).unwrap();
    let wish = Wish {
        wraps: vec![LinkWrap {
            member: BEN,
            key: KeyId::from_bytes([4; 32]),
            envelope: envelope.clone(),
        }],
        ..wish(people)
    };
    let mut storage = storage(&link, &wish, &mut entropy);
    let mut visit = visit(&link, Program::App, &mut storage);
    visit.password("apple tree");
    storage.drive(&mut visit);
    let Next::Unwrap(asked) = visit.next() else {
        panic!("{:?}", visit.next())
    };
    assert_eq!(*asked, envelope);
    visit.unwrapped(Zeroizing::new(key));
    storage.drive(&mut visit);
    assert_eq!(files(&visit).title.as_deref(), Some("Offer"));
}

#[test]
fn another_id_keeps_the_keys_and_the_stored_list() {
    let mut entropy = SeededEntropy::from_u64(1);
    let mut link = draw(&Audience::Anyone, None, &mut entropy);
    let (taken, keys) = (link.id(), link.own().clone());
    let (list, _) = shared(&FILES, &mut entropy);
    let sealed = link.own().seal_list(&list, &mut entropy).unwrap();
    link.another_id(&mut entropy).unwrap();
    assert_ne!(link.id(), taken);
    assert!(*link.own() == keys);

    let wish = wish(Audience::Anyone);
    let (ask, parts) = link
        .create(&wish, sealed.id(), &list, &space_key(), &mut entropy)
        .unwrap();
    assert_eq!(ask.link, link.id());
    // The copy for the maker belongs to the new id.
    let open = |id| Own::open(&parts.own, &SPACE, id, &space_key()).is_some();
    assert!(open(link.id()) && !open(taken));
}

/// Ben may no longer open the link. He still has its address, so the files and the texts are sealed with new keys.
#[test]
fn a_link_in_the_place_of_an_older_one_has_other_keys() {
    let mut entropy = SeededEntropy::from_u64(1);
    let older = draw(&Audience::Anyone, None, &mut entropy);
    let newer = draw(&Audience::Members, None, &mut entropy);
    let (list, _) = shared(&FILES, &mut entropy);
    let sealed = newer.own().seal_list(&list, &mut entropy).unwrap();
    let (change, parts) = newer
        .instead(
            &wish(Audience::Members),
            sealed.id(),
            &list,
            &space_key(),
            &mut entropy,
        )
        .unwrap();
    let LinkUpdating::Rotate {
        to,
        audience,
        title: Setting::Is(title),
        message: Setting::Is(message),
        ..
    } = &change
    else {
        panic!("{change:?}")
    };
    assert_eq!((*to, audience), (newer.id(), &Audience::Members));
    assert_eq!(parts.grants, list.grants().unwrap());
    assert!(older.id() != newer.id() && *older.own() != *newer.own());

    let bytes = sealed.into_bytes();
    let read = |own: &Own| own.open_list(&bytes, &SPACE);
    assert_eq!(read(newer.own()).unwrap(), list);
    assert_eq!(read(older.own()).unwrap_err(), NotRead::Closed);

    let texts = |own: &Own| {
        let key = own.opens().unwrap();
        (
            crate::text::open_title(&key, title),
            crate::text::open_message(&key, message),
        )
    };
    let both = (Some("Offer".to_string()), Some("Hello Ben".to_string()));
    assert_eq!(texts(newer.own()), both);
    assert_eq!(texts(older.own()), (None, None));
}

#[test]
fn a_link_is_not_made_for_too_many_people_or_with_a_short_password() {
    let mut entropy = SeededEntropy::from_u64(1);
    let link = draw(&Audience::Approval, None, &mut entropy);
    assert!(link.own().for_people().is_some());
    let wrap = |number: u16| LinkWrap {
        member: BEN,
        key: KeyId::from_bytes([4; 32]),
        envelope: Envelope::new(number.to_be_bytes().to_vec()).unwrap(),
    };
    let wish = Wish {
        wraps: (0..=1000).map(wrap).collect(),
        ..wish(Audience::Approval)
    };
    let (list, _) = shared(&FILES, &mut entropy);
    let stored = PackId::from_bytes([1; 16]);
    let made = link.create(&wish, stored, &list, &space_key(), &mut entropy);
    assert_eq!(made.unwrap_err(), NoLink::TooManyPeople);

    let policy = Policy::strongest();
    let short = NewLink::draw_at(CHEAP, &policy, &Audience::Anyone, Some("a"), &mut entropy);
    assert_eq!(
        short.unwrap_err(),
        NoLink::Password(PassError::Length),
        "the program says it before it stores anything"
    );
}

#[test]
fn the_changes_of_one_question_are_in_order_and_do_not_contradict_each_other() {
    let person = |number: u8| LinkChange::Person {
        wrap: LinkWrap {
            member: MemberId::from_bytes([number; 16]),
            key: KeyId::from_bytes([4; 32]),
            envelope: Envelope::new(vec![number]).unwrap(),
        },
    };
    let on = LinkChange::AppOnly { to: Switch::On };
    let off = LinkChange::AppOnly { to: Switch::Off };
    let title = LinkChange::Title { to: Setting::Unset };
    let body = changes(vec![person(2), title.clone(), person(1), on.clone()]).unwrap();
    assert_eq!(
        body.changes.as_slice(),
        [on.clone(), title, person(1), person(2)]
    );
    assert_eq!(LinkChanges::read(&body.write().unwrap()), Ok(body));

    assert_eq!(changes(vec![on, off]), None, "which of the two counts?");
    assert_eq!(changes(vec![person(1), person(1)]), None);
    assert_eq!(changes(Vec::new()), None);
}

/// "Send me the photos" is a live folder that others can send to, and on its first day it has no file. Every other link without a file is a mistake.
#[test]
fn only_somebody_who_asks_for_files_makes_a_link_without_one() {
    let mut entropy = SeededEntropy::from_u64(1);
    let link = draw(&Audience::Anyone, None, &mut entropy);
    let (mut none, _) = shared(&FILES, &mut entropy);
    none.files.clear();
    let sealed = link.own().seal_list(&none, &mut entropy).unwrap();
    let list = sealed.id();
    let read = link.own().open_list(&sealed.into_bytes(), &SPACE);
    assert_eq!(read.unwrap(), none);

    let anna = send_to(1);
    let mut create = |kind, request| {
        let wish = Wish {
            kind,
            request,
            ..wish(Audience::Anyone)
        };
        let made = link.create(&wish, list, &none, &space_key(), &mut entropy);
        made.map(|(_, parts)| parts.grants.as_slice().len())
    };
    let empty = NoLink::List(NotMade::Empty);
    assert_eq!(create(LinkKind::FolderLive, Some(&anna)), Ok(0));
    assert_eq!(create(LinkKind::FolderLive, None), Err(empty.clone()));
    assert_eq!(create(LinkKind::FolderSnapshot, Some(&anna)), Err(empty.clone()));

    // The last file of a live folder was removed, and then Carl was taken out of the space. The link gets its new address all the same.
    let wish = |kind| Wish {
        kind,
        ..wish(Audience::Anyone)
    };
    let mut instead = |kind| {
        let made = link.instead(&wish(kind), list, &none, &space_key(), &mut entropy);
        made.map(|_| ())
    };
    assert_eq!(instead(LinkKind::FolderLive), Ok(()));
    assert_eq!(instead(LinkKind::Selection), Err(empty));
}

/// A live folder has a new file. The visitors keep their address, so the new list is sealed with the keys that the maker reads
/// out of his own copy.
#[test]
fn a_live_folder_gets_its_next_list_from_any_device_of_its_maker() {
    let mut entropy = SeededEntropy::from_u64(1);
    let link = draw(&Audience::Anyone, None, &mut entropy);
    let mut storage = storage(&link, &wish(Audience::Anyone), &mut entropy);
    let copy = link
        .own()
        .seal(&SPACE, link.id(), &space_key(), &mut entropy)
        .unwrap();
    let on_the_phone = Own::open(&copy, &SPACE, link.id(), &space_key()).unwrap();

    let (list, packs) = shared(&[("Offer/new.txt", b"new")], &mut entropy);
    let sealed = on_the_phone.seal_list(&list, &mut entropy).unwrap();
    let (change, body) = new_version(sealed.id(), &list).unwrap();
    let LinkUpdating::Repoint { manifest } = change else {
        panic!("{change:?}")
    };
    assert_eq!(body.grants, list.grants().unwrap());
    storage.open.manifest = manifest;
    storage.list = sealed.into_bytes();
    storage.packs.extend(packs);
    let seen = files(&visit(&link, Program::Browser, &mut storage));
    assert_eq!(seen.list.files.len(), 1);
    assert_eq!(seen.list.files[0].name, "Offer/new.txt");

    // The last file is removed. The visitor sees an empty folder, and not the old files for ever.
    let (mut none, _) = shared(&FILES, &mut entropy);
    none.files.clear();
    let sealed = on_the_phone.seal_list(&none, &mut entropy).unwrap();
    let (change, body) = new_version(sealed.id(), &none).unwrap();
    let LinkUpdating::Repoint { manifest } = change else {
        panic!("{change:?}")
    };
    assert!(body.grants.as_slice().is_empty());
    (storage.open.manifest, storage.list) = (manifest, sealed.into_bytes());
    let seen = files(&visit(&link, Program::Browser, &mut storage));
    assert!(seen.list.files.is_empty());
}

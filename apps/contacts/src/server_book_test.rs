//! A server's address book beside this device's: what a change of the person becomes. No window, no thread, no server.

use azlin_dav::{
    account::{Account, Collection},
    shelf::{id_of, Item, Saved},
    url::Url,
};
use azlin_dav_ui::{Change, Host, NotSaved};

use super::{is_read_only, remove, settle, store, store_merged, Entry};
use crate::{
    contact::Contact,
    store as files,
    ui::{merge_place, ui_test::sample_app, take_merged_away, ContactsApp, Form, Reading},
};

const ACCOUNT: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
const BOOK: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:srv-1\r\nN:Weber;Robin;;;\r\nFN:Robin Weber\r\nX-KEEP:1\r\nTEL;TYPE=CELL:1\r\nEND:VCARD\r\n";

fn account(writable: bool) -> Account {
    let json = format!(
        r##"{{"format":"azlin.dav.account","version":1,"id":"{ACCOUNT}","name":"ann@example.org","user":"ann","hosts":["dav.example.org"],
            "collections":[{{"id":"{BOOK}","kind":"contacts","url":"https://dav.example.org/book/","name":"Team","writable":{writable},"chosen":true}}]}}"##
    );
    serde_json::from_str(&json).unwrap()
}

fn entry(account: &Account, text: &str) -> (String, Vec<Entry>) {
    let url = Url::parse("https://dav.example.org/book/1.vcf").unwrap();
    let id = id_of(&url);
    let collection: &Collection = &account.collections[0];
    (id.clone(), ContactsApp::read(account, collection, &id, &Item::from_server(&url, "\"1\"", text)))
}

/// The sample book of this device, and one contact of a server's.
fn app(writable: bool) -> (ContactsApp, String, usize) {
    let mut s = sample_app();
    let local = s.book.len();
    let account = account(writable);
    let (id, entries) = entry(&account, CARD);
    s.server.page.model.read(vec![account]);
    s.show(entries);
    (s, id, local)
}

fn contact(s: &ContactsApp, uid: &str) -> Contact {
    s.book.iter().find(|c| c.uid == uid).unwrap().clone()
}

fn only_change(s: &ContactsApp) -> Change {
    let steps: Vec<_> = s.server.page.queued().collect();
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!((steps[0].changes.len(), steps[0].changes[0].0.as_str(), steps[0].changes[0].1.as_str()), (1, ACCOUNT, BOOK));
    steps[0].changes[0].2.clone()
}

#[test]
fn a_servers_contact_is_shown_once_however_often_it_is_read() {
    let (mut s, id, local) = app(true);
    assert_eq!(s.book.len(), local + 1);
    for _ in 0..3 {
        let (_, entries) = entry(&account(true), CARD);
        s.show(entries);
    }
    assert_eq!(s.book.iter().filter(|c| c.uid == id).count(), 1);
    assert_eq!(s.book.len(), local + 1);
    s.show(Vec::new());
    assert_eq!(s.book.len(), local, "the account is gone, this device's contacts are not");
}

#[test]
fn a_change_goes_into_the_card_and_no_file_is_written() {
    let (mut s, id, _) = app(true);
    let mut c = contact(&s, &id);
    c.given = "Rob".into();
    assert!(store(&mut s, &mut c));
    let Change::Save { id: item, seen, text } = only_change(&s) else { panic!() };
    assert_eq!((item, seen.as_str()), (id, CARD));
    assert!(text.contains("N:Weber;Rob;;;\r\n") && text.contains("X-KEEP:1\r\n") && text.contains("UID:srv-1"), "{text}");
    // this device's own contact stays a file
    let mut own = s.book[0].clone();
    assert!(!store(&mut s, &mut own));
}

/// A sync brings a new version while the form is open: the form was filled from the old one, and what it saves is a
/// change of the old one (the entry's own merge puts the two together).
#[test]
fn a_form_saves_against_the_version_it_was_opened_from() {
    let (mut s, id, _) = app(true);
    s.reading = Reading::Edit(Box::new(Form::new(Some(&contact(&s, &id)))));
    let newer = CARD.replace("TEL;TYPE=CELL:1", "TEL;TYPE=CELL:2");
    let (_, entries) = entry(&account(true), &newer);
    s.show(entries);
    let (_, entries) = entry(&account(true), &newer);
    s.show(entries);
    let mut c = match &s.reading {
        Reading::Edit(form) => form.draft.clone(),
        _ => panic!(),
    };
    c.given = "Rob".into();
    assert!(store(&mut s, &mut c));
    let Change::Save { seen, text, .. } = only_change(&s) else { panic!() };
    assert_eq!(seen, CARD);
    assert!(text.contains("TEL;TYPE=CELL:1"), "the phone was not the person's change: {text}");
}

#[test]
fn a_new_contact_goes_where_the_form_says() {
    let (mut s, _, local) = app(true);
    let new = Contact { uid: files::new_uid(), given: "Ann".into(), ..Contact::default() };
    assert!(!store(&mut s, &mut new.clone()), "this device, unless another book is chosen");
    s.server.target = Some(BOOK.into());
    let mut there = new.clone();
    assert!(store(&mut s, &mut there));
    let Change::Add { url, text } = only_change(&s) else { panic!() };
    assert_eq!(there.uid, id_of(&url));
    assert!(text.contains(&format!("UID:{}", new.uid)) && text.contains("VERSION:3.0"), "{text}");
    assert_eq!(s.book.len(), local + 1, "the caller puts it into the window");
    // a book that takes nothing: the contact stays here
    let (mut s, _, _) = app(false);
    s.server.target = Some(BOOK.into());
    assert!(!store(&mut s, &mut new.clone()));
}

#[test]
fn a_deletion_names_what_was_seen_and_a_read_only_book_is_known() {
    let (mut s, id, _) = app(true);
    assert!(!is_read_only(&s, &id));
    assert!(remove(&mut s, &id));
    assert!(matches!(only_change(&s), Change::Delete { id: item, seen } if item == id && seen == CARD));
    let own = s.book[0].uid.clone();
    assert!(!remove(&mut s, &own));
    let (s, id, _) = app(false);
    assert!(is_read_only(&s, &id));
}

/// A merge deletes the second contact when the first one is written, wherever the two are.
#[test]
fn a_merge_takes_the_other_contact_out_where_it_is() {
    let (mut s, id, _) = app(true);
    let own = s.book[0].uid.clone();
    s.merged_away.push((files::contact_key(&own), files::contact_key(&id)));
    assert_eq!(take_merged_away(&mut s, &files::contact_key(&own)), None, "no file of this device goes");
    assert!(!s.book.iter().any(|c| c.uid == id), "nor is it shown any more");
    assert!(matches!(only_change(&s), Change::Delete { .. }));
    s.merged_away.push((files::contact_key("a"), files::contact_key(&own)));
    s.book.retain(|c| c.uid != own);
    assert_eq!(take_merged_away(&mut s, &files::contact_key("a")), Some(files::contact_key(&own)));
}

/// The merged contact does not get onto the disk: the other one is in the book again, and no later save deletes it.
#[test]
fn a_merge_that_does_not_land_leaves_both_contacts() {
    let (mut s, id, _) = app(true);
    let count = s.book.len();
    let mut merged = contact(&s, &id);
    merged.given = "Rob".into();
    let other = s.book.remove(0);
    s.merged_away.push((files::contact_key(&id), files::contact_key(&other.uid)));
    assert!(store_merged(&mut s, &merged, other.clone()));
    assert!(matches!(only_change(&s), Change::Save { .. }));
    let _words = crate::l10n::in_english();
    let tag = *s.server.merging.keys().next().unwrap();
    assert_eq!(settle(&mut s, tag, Err(NotSaved::Later("the disk is full".into()))), None);
    assert_eq!((s.book.len(), s.merged_away.len()), (count - 1, 1), "it is tried again");
    assert_eq!(settle(&mut s, tag, Err(NotSaved::No("azdav-too-large".into()))), None);
    assert_eq!((s.book.len(), s.merged_away.len()), (count, 0));
    assert_eq!(take_merged_away(&mut s, &files::contact_key(&id)), None, "the next save of the kept one deletes nothing");
    assert_eq!(contact(&s, &other.uid).given, other.given);
}

/// A card that cannot be changed is shown as it is, not as the person wanted it.
#[test]
fn a_card_that_cannot_be_changed_is_not_shown_as_changed() {
    let _words = crate::l10n::in_english();
    let (mut s, id, _) = app(true);
    s.server.held.get_mut(&id).unwrap().text = std::sync::Arc::from("no card");
    let mut c = contact(&s, &id);
    let before = c.given.clone();
    c.given = "Rob".into();
    assert!(store(&mut s, &mut c), "it is a server's: no file of this device is written");
    assert_eq!((s.server.page.queued().count(), &c.given), (0, &before));
    assert!(before != "Rob" && !s.notice.is_empty());
}

/// The same person here and in the account: the contact of the server stays, which the other devices have too.
#[test]
fn a_merge_keeps_the_contact_of_the_server() {
    let (mut s, id, _) = app(true);
    let mut own = contact(&s, &id);
    own.uid = files::new_uid();
    s.book.insert(0, own.clone());
    let pairs = s.duplicates();
    let pair = pairs.iter().find(|p| s.book[p.a].uid == id || s.book[p.b].uid == id).expect("they are found");
    assert_eq!((s.book[pair.a].uid.as_str(), s.book[pair.b].uid.as_str()), (id.as_str(), own.uid.as_str()));
}

/// Two contacts of a server become one: the second one is not shown again, whatever is read in between.
#[test]
fn the_second_of_two_merged_contacts_does_not_come_back() {
    let (mut s, id, local) = app(true);
    let account = account(true);
    let second = Url::parse("https://dav.example.org/book/2.vcf").unwrap();
    let both = |s: &mut ContactsApp| {
        let (_, mut all) = entry(&account, CARD);
        all.extend(ContactsApp::read(&account, &account.collections[0], &id_of(&second), &Item::from_server(&second, "\"1\"", CARD)));
        s.show(all);
    };
    both(&mut s);
    assert_eq!(s.book.len(), local + 2);
    let gone = contact(&s, &id_of(&second));
    s.book.retain(|c| c.uid != gone.uid);
    s.merged_away.push((files::contact_key(&id), files::contact_key(&gone.uid)));
    let merged = contact(&s, &id);
    assert!(store_merged(&mut s, &merged, gone.clone()));
    both(&mut s);
    assert_eq!(s.book.len(), local + 1, "it is still in the account's folder, and not shown");
    let tag = *s.server.merging.keys().next().unwrap();
    assert_eq!(settle(&mut s, tag, Ok(Saved::Done)), None, "no file of this device goes");
    assert_eq!(s.book.len(), local + 1);
    let last = s.server.page.queued().last().unwrap().changes[0].2.clone();
    assert!(matches!(&last, Change::Delete { id, .. } if *id == gone.uid), "{last:?}");
}

/// A sync ends while the person looks at a pair: the screen stays there, with what is chosen.
#[test]
fn a_sync_does_not_turn_the_page_of_the_merge_screen() {
    let (mut s, _, _) = app(true);
    for name in ["Ada Lovelace", "Grace Hopper"] {
        for _ in 0..2 {
            let (given, family) = name.split_once(' ').unwrap();
            s.book.push(Contact { uid: files::new_uid(), given: given.into(), family: family.into(), ..Contact::default() });
        }
    }
    crate::ui::open_duplicates(&mut s);
    let Reading::Merge(st) = &mut s.reading else { panic!() };
    st.index = st.pairs.len() - 1;
    st.plan.notes_both = !st.plan.notes_both;
    let plan = st.plan;
    let pair = |s: &ContactsApp| {
        let Reading::Merge(st) = &s.reading else { panic!() };
        let p = &st.pairs[st.index];
        (s.book[p.a].uid.clone(), s.book[p.b].uid.clone(), st.plan)
    };
    let before = pair(&s);
    let (_, entries) = entry(&account(true), CARD);
    s.show(entries);
    assert!(merge_place(&s).is_some());
    assert_eq!(pair(&s), before);
    assert_eq!(before.2, plan);
}

/// A form that was cancelled leaves nothing behind: the next one is filled from what is shown then.
#[test]
fn a_cancelled_form_is_no_base_for_the_next_one() {
    let (mut s, id, _) = app(true);
    s.reading = Reading::edit(Some(&contact(&s, &id)));
    let newer = CARD.replace("TEL;TYPE=CELL:1", "TEL;TYPE=CELL:2");
    let (_, entries) = entry(&account(true), &newer);
    s.show(entries);
    assert!(crate::ui::leave_reading(&mut s));
    s.reading = Reading::edit(Some(&contact(&s, &id)));
    let mut c = contact(&s, &id);
    c.given = "Rob".into();
    assert!(store(&mut s, &mut c));
    assert!(matches!(only_change(&s), Change::Save { seen, .. } if seen == newer));
}

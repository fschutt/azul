//! Two versions of a contact.

use super::*;
use crate::{contact::Labeled, dupes};

const UID: &str = "0b8f8a4e-6f0e-4c39-9a51-6c0f1e2d3a4b";

fn anna() -> Contact {
    Contact {
        uid: UID.into(),
        given: "Anna".into(),
        family: "Berg".into(),
        emails: vec![Labeled::new("home", "anna@example.org")],
        ..Contact::default()
    }
}

#[test]
fn numbers_added_on_two_devices_are_both_in() {
    let base = anna();
    let mut a = base.clone();
    a.phones.push(Labeled::new("mobile", "+49 170 1"));
    a.notes = "met in Bonn".into();
    let mut b = base.clone();
    b.phones.push(Labeled::new("work", "+49 228 2"));
    b.favorite = true;
    b.family = "Berger".into();
    let (one, conflict) = Contact::merge(Some(&base), &a, &b);
    assert!(!conflict);
    assert_eq!((one.phones.len(), one.favorite), (2, true));
    assert_eq!((one.family.as_str(), one.notes.as_str()), ("Berger", "met in Bonn"));
}

#[test]
fn a_name_both_changed_is_two_contacts_that_duplicates_finds() {
    let base = anna();
    let a = Contact { family: "Berger".into(), ..base.clone() };
    let b = Contact { family: "Bergmann".into(), ..base.clone() };
    let key = base.key();
    let Merged::Two { bytes, other_key, other } = merge_file(&key, Some(&base.bytes()), &a.bytes(), &b.bytes()) else {
        panic!("both versions are kept");
    };
    let one = Contact::read(&key, &bytes).expect("the contact");
    let other = Contact::read(&other_key, &other).expect("a contact of its own");
    assert_eq!((one.family.as_str(), other.family.as_str()), ("Berger", "Bergmann"));
    assert_eq!(dupes::find_duplicates(&[one, other], dupes::THRESHOLD, &[]).len(), 1);
}

#[test]
fn a_half_written_card_is_no_contact() {
    let c = anna();
    let whole = c.bytes();
    for cut in [0, 20, whole.len() / 2, whole.len() - 6] {
        assert_eq!(Contact::read(&c.key(), &whole[..cut]), None, "cut at {cut}");
        assert_eq!(merge_file(&c.key(), None, &whole, &whole[..cut]), Merged::Unreadable);
    }
    assert_eq!(Contact::read(&c.key(), &whole), Some(c));
}

#[test]
fn a_sync_tools_copy_is_the_contact_it_is_a_copy_of() {
    let c = anna();
    for name in [" (conflict phone 2026-12-21)", ".sync-conflict-20261221-101112-ABC", "-LAPTOP"] {
        let key = format!("contacts/{UID}{name}.vcf");
        assert!(reads(&key));
        assert_eq!(Contact::read(&key, &c.bytes()), None, "{name}");
        assert_eq!(Contact::read_copy(&key, &c.bytes()).as_ref(), Some(&c), "{name}");
    }
    // Another program's file named otherwise is a contact of its own, as before.
    assert_eq!(Contact::read("contacts/anna-berg.vcf", &c.bytes()).map(|c| c.uid).as_deref(), Some("anna-berg"));
}

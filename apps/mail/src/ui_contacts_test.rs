//! The address book in AzMail: read from AzContacts' files, searched, and written to.

use azcontacts_core::contact::Labeled;

use super::*;

fn person(uid: &str, given: &str, family: &str, email: &str) -> Contact {
    Contact {
        uid: uid.to_string(),
        given: given.to_string(),
        family: family.to_string(),
        emails: if email.is_empty() { Vec::new() } else { vec![Labeled::new("home", email)] },
        ..Contact::default()
    }
}

fn book_of(contacts: &[Contact]) -> Book {
    let mut book = Book::default();
    book.take(vec![FileOutcome::GotAll {
        prefix: String::from("contacts/"),
        files: contacts.iter().map(files::file_of).collect(),
        errors: Vec::new(),
    }]);
    book
}

#[test]
fn the_files_of_azcontacts_are_listed_by_name_and_found_without_their_accents() {
    let mut book = book_of(&[
        person("b", "Robin", "Krüger", "robin@example.org"),
        person("a", "Anna", "Berg", "anna@example.org"),
    ]);
    assert!(book.loaded && book.unread == 0);
    let names = |book: &Book| book.found().iter().map(|c| c.display_name()).collect::<Vec<_>>();
    assert_eq!(names(&book), ["Anna Berg", "Robin Krüger"]);
    book.query = String::from("kruger");
    assert_eq!(names(&book), ["Robin Krüger"]);
    book.query = String::from("nobody");
    assert!(names(&book).is_empty());
}

#[test]
fn a_damaged_file_is_counted_and_the_others_are_listed() {
    let mut book = Book::default();
    book.take(vec![FileOutcome::GotAll {
        prefix: String::from("contacts/"),
        files: vec![
            files::file_of(&person("a", "Anna", "Berg", "anna@example.org")),
            (String::from("contacts/broken.vcf"), b"hello".to_vec()),
        ],
        errors: vec![String::from("contacts/locked.vcf: denied")],
    }]);
    assert_eq!((book.contacts.len(), book.unread), (1, 2));
    assert!(book.loaded && !book.complete, "who is missing is not gone");
    book.take(Vec::new());
    assert!(!book.complete, "no list came");
    assert!(book_of(&[]).complete, "an empty list is a list");
}

#[test]
fn a_mail_to_a_person_goes_to_one_address_whatever_the_name_holds() {
    let to = |c: Contact| mail_address(&c);
    assert_eq!(to(person("a", "Anna", "Berg", "anna@example.org")).as_deref(), Some("\"Anna Berg\" <anna@example.org>"));
    assert_eq!(to(person("a", "Anna", "Berg", "")), None);
    assert_eq!(to(person("a", "Anna", "Berg", "no address")), None);
    let tricky = person("a", "Weber, \"Bob\"", "<eve@example.org>", "bob@example.org");
    let line = to(tricky).unwrap();
    let entries = crate::compose::split_addresses(&line);
    assert_eq!(entries.len(), 1, "{line}");
    assert_eq!(crate::compose::bare_address(&entries[0]).as_deref(), Some("bob@example.org"));
}

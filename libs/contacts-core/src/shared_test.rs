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

/// A contact changed here, then a sync tool puts the other device's version in its place and this one
/// beside it: the notes shown and the files at the end.
fn run_copy(uid: &str, copy_name: &str) -> (Vec<String>, Vec<String>) {
    use azul_pim::{shared_files::{save, scan, Known}, write_queue::WriteQueue};
    use azul_storage::{Drive, LocalDrive};

    let dir = azul_pim::testing::TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let (mut known, mut queue, mut book) = (Known::new(), WriteQueue::new(), Vec::<Contact>::new());
    let base = Contact { uid: uid.into(), ..anna() };
    drive.put(&base.key(), &base.bytes()).unwrap();
    let mut mine = base.clone();
    mine.notes = "typed on x".into();
    let mut theirs = base.clone();
    theirs.notes = "typed on y".into();
    for step in 0..6 {
        if step == 1 {
            book[0] = mine.clone();
            queue.put(mine.key(), mine.bytes());
        }
        if step == 3 {
            drive.put(&format!("contacts/{copy_name}"), &mine.bytes()).unwrap();
            drive.put(&base.key(), &theirs.bytes()).unwrap();
        }
        let found = scan(&drive, &["contacts/"], reads, &known.stamps()).expect("a scan");
        let changes = known.take(found, records::kind::<Contact>);
        records::apply(&mut book, &mut queue, &mut known, &changes);
        if let Some(batch) = queue.take() {
            let saved = save(&drive, known.checked(batch, &queue, reads), merge_file);
            queue.finish(saved.failed.clone());
            let changes = known.landed(&saved, records::kind::<Contact>);
            records::apply(&mut book, &mut queue, &mut known, &changes);
        }
    }
    let shown: Vec<String> = book.iter().map(|c| c.notes.clone()).collect();
    let files: Vec<String> = std::fs::read_dir(dir.0.join("contacts"))
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect();
    (shown, files)
}

/// x's own edit as a copy beside y's version.
#[test]
fn the_own_edit_of_a_contact_as_a_copy() {
    let (shown, files) = run_copy(UID, &format!("{UID} (conflict laptop 2026-12-21).vcf"));
    assert!(files.iter().any(|f| f.contains("typed on x")), "what x typed is in no file");
    assert!(shown.iter().any(|n| n == "typed on x"));
}

/// A contact whose UID is no UUID (Google, Outlook, a phone).
#[test]
fn the_copy_of_a_contact_with_another_programs_uid_is_shown() {
    let (shown, _) = run_copy("5f3e2a1c8b7d", "5f3e2a1c8b7d (conflict laptop 2026-12-21).vcf");
    assert!(shown.iter().any(|n| n == "typed on x"), "it is on the disk and in no window");
}

/// AzContacts without its window, beside other programs.
mod other_programs {
    use super::*;
    use azul_pim::{shared_files::{save, scan, Known}, write_queue::WriteQueue};
    use azul_storage::{Drive, LocalDrive};

    struct Dev {
        drive: LocalDrive,
        known: Known,
        queue: WriteQueue,
        book: Vec<Contact>,
    }

    impl Dev {
        fn look(&mut self) {
            let found = scan(&self.drive, &["contacts/"], reads, &self.known.stamps()).expect("a scan");
            let changes = self.known.take(found, records::kind::<Contact>);
            records::apply(&mut self.book, &mut self.queue, &mut self.known, &changes);
            if let Some(batch) = self.queue.take() {
                let saved = save(&self.drive, self.known.checked(batch, &self.queue, reads), merge_file);
                self.queue.finish(saved.failed.clone());
                let changes = self.known.landed(&saved, records::kind::<Contact>);
                records::apply(&mut self.book, &mut self.queue, &mut self.known, &changes);
            }
        }
        fn write(&mut self, c: Contact) {
            self.queue.put(c.key(), c.bytes());
            self.book = vec![c];
            self.look();
        }
        fn file(&self) -> String {
            String::from_utf8(self.drive.get(&anna().key()).unwrap()).unwrap()
        }
    }

    fn dev() -> (azul_pim::testing::TempDir, Dev) {
        let dir = azul_pim::testing::TempDir::create();
        let d = Dev { drive: LocalDrive::new(&dir.0), known: Known::new(), queue: WriteQueue::new(), book: Vec::new() };
        (dir, d)
    }

    /// A program behind the bridge (Thunderbird, DAVx5) keeps properties it does not know, so the line stays as it was.
    /// It changes the notes twice; AzContacts is open and only looks.
    #[test]
    fn two_edits_of_a_program_that_keeps_the_line() {
        let (_dir, mut d) = dev();
        d.write(Contact { notes: "first".into(), ..anna() });
        d.look();
        let key = anna().key();
        let one = d.file().replace("NOTE:first", "NOTE:second");
        assert!(one.contains("X-AZLIN-MADE") && one.contains("NOTE:second"));
        d.drive.put(&key, one.as_bytes()).unwrap();
        d.look();
        d.drive.put(&key, one.replace("NOTE:second", "NOTE:the third text").as_bytes()).unwrap();
        d.look();
        d.look();
        let notes: Vec<&str> = d.book.iter().map(|c| c.notes.as_str()).collect();
        assert_eq!(notes, ["the third text"]);
    }

    /// The same, and the second edit takes the first one back.
    #[test]
    fn an_edit_taken_back_in_such_a_program_stays_taken_back() {
        let (_dir, mut d) = dev();
        d.write(Contact { notes: "first".into(), ..anna() });
        d.look();
        let key = anna().key();
        let was = d.file();
        d.drive.put(&key, was.replace("NOTE:first", "NOTE:second").as_bytes()).unwrap();
        d.look();
        // Back, and another field: the text is not the first one.
        d.drive.put(&key, was.replace("anna@example.org", "anna@work.example").as_bytes()).unwrap();
        d.look();
        d.look();
        assert_eq!(d.book.len(), 1);
        assert_eq!(d.book[0].notes, "first", "the program took it back");
    }

    /// Notes with a vCard pasted into them.
    #[test]
    fn notes_that_hold_the_words_of_a_vcard() {
        let (dir, mut d) = dev();
        let notes = "from his mail: BEGIN:VCARD FN:Bo END:VCARD and the rest of the notes";
        d.write(Contact { notes: notes.into(), ..anna() });
        let mut z = Dev { drive: LocalDrive::new(&dir.0), known: Known::new(), queue: WriteQueue::new(), book: Vec::new() };
        z.look();
        assert_eq!(z.book.len(), 1);
        assert_eq!(z.book[0].notes, notes);
    }
}

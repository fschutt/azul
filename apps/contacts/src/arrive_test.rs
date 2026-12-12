//! Which files AzContacts imports: plain names, no window. (The questions about a file that is
//! there - a folder, too large, missing - are azlin-appkit's, `arrive_test.rs` of the kit.)

use super::*;

#[test]
fn a_contacts_file_is_named_vcf_vcard_or_csv_in_any_case() {
    for name in ["friends.vcf", "FRIENDS.VCF", "a.b.vcard", "outlook.csv", "Contacts.CSV", "/x/y/z.Vcf"] {
        assert!(is_contacts_file(Path::new(name)), "{name}");
    }
    for name in ["notes.txt", "photo.png", "vcf", "csv", "contacts.vcf.bak", "", "folder/"] {
        assert!(!is_contacts_file(Path::new(name)), "{name}");
    }
}

#[test]
fn the_limit_is_some_tens_of_mebibytes_and_the_extensions_are_the_documents_the_app_declares() {
    assert_eq!(MAX_FILE_BYTES, 64 * 1024 * 1024);
    assert_eq!(CONTACT_EXTENSIONS, ["vcf", "vcard", "csv"]);
}

// ---- several files at once ----

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

#[test]
fn the_first_contacts_file_opens_and_nothing_else_is_asked_of_one_file() {
    let arrival = sort_out(&paths(&["/in/friends.vcf"]));
    assert_eq!(arrival.open, Some(PathBuf::from("/in/friends.vcf")));
    assert_eq!((arrival.refused, arrival.left_out), (0, 0));
    assert_eq!(arrival.first_refused, None);
}

#[test]
fn no_files_come_to_nothing() {
    assert_eq!(sort_out(&[]), Arrival::default());
}

#[test]
fn a_file_that_is_no_contacts_file_is_named_and_the_contacts_file_after_it_opens() {
    let arrival = sort_out(&paths(&["/in/notes.txt", "/in/picture.png", "/in/outlook.csv"]));
    assert_eq!(arrival.open, Some(PathBuf::from("/in/outlook.csv")));
    assert_eq!(arrival.refused, 2);
    assert_eq!(arrival.first_refused.as_deref(), Some("notes.txt"), "the first one is named, by its last part");
    assert_eq!(arrival.left_out, 0);
}

#[test]
fn only_one_contacts_file_opens_and_the_others_are_counted() {
    let arrival = sort_out(&paths(&["a.vcf", "b.vcf", "c.CSV", "d.vcard"]));
    assert_eq!(arrival.open, Some(PathBuf::from("a.vcf")));
    assert_eq!(arrival.left_out, 3);
    assert_eq!(arrival.refused, 0);
}

#[test]
fn only_files_that_are_none_open_nothing() {
    let arrival = sort_out(&paths(&["x.png", "y.txt"]));
    assert_eq!(arrival.open, None);
    assert_eq!(arrival.refused, 2);
    assert_eq!(arrival.first_refused.as_deref(), Some("x.png"));
}

// ---- the sample files of the scenarios ----

/// A folder of this test's own under the system's temporary folder.
fn scratch(test: &str) -> PathBuf {
    std::env::temp_dir().join(format!("azcontacts-arrive-{}-{test}", std::process::id()))
}

#[test]
fn the_sample_files_are_a_vcard_a_csv_a_picture_and_a_text() {
    let names: Vec<&str> = ARRIVALS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["friends.vcf", "outlook.csv", "picture.vcf", "notes.txt"]);
    let bytes = |name: &str| ARRIVALS.iter().find(|(n, _)| *n == name).map(|(_, b)| *b).expect(name);
    let vcard = String::from_utf8(bytes("friends.vcf").to_vec()).expect("text");
    assert_eq!(vcard.matches("BEGIN:VCARD").count(), 3);
    assert_eq!(vcard.matches("END:VCARD").count(), 3);
    assert!(vcard.contains("\r\n caped"), "a line folded in the middle of a word");
    let csv = String::from_utf8(bytes("outlook.csv").to_vec()).expect("text");
    assert_eq!(csv.lines().count(), 3, "a header and two people");
    assert_eq!(csv.lines().next().map(|h| h.split(',').count()), Some(5));
    assert!(bytes("picture.vcf").contains(&0), "a NUL: no text");
    assert!(is_contacts_file(Path::new("picture.vcf")), "its name says contacts");
    assert!(!is_contacts_file(Path::new("notes.txt")));
}

#[test]
fn a_sample_file_is_written_where_it_is_asked_for() {
    let dir = scratch("write").join("arrivals");
    let path = write_sample_file(&dir, "outlook.csv").expect("written");
    assert_eq!(path, dir.join("outlook.csv"));
    assert_eq!(std::fs::read(&path).expect("read back"), ARRIVALS[1].1);
    // a second time over the first is fine
    assert!(write_sample_file(&dir, "outlook.csv").is_ok());
    let _ = std::fs::remove_dir_all(scratch("write"));
}

#[test]
fn a_name_that_is_no_sample_file_is_an_error_and_writes_nothing() {
    let dir = scratch("unknown");
    let err = write_sample_file(&dir, "../etc/passwd").expect_err("unknown");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    assert!(!dir.exists(), "no folder is made for a name that is not there");
}

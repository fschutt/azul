//! Which files AzContacts imports: plain names, no window. (The questions about a file that is
//! there - a folder, too large, missing - are azul-appkit's, `arrive_test.rs` of the kit.)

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

use super::*;

#[test]
fn a_contacts_card_is_named_after_the_contact_with_vcf_at_its_end() {
    assert_eq!(vcard_file_name("Amelie Becker"), "Amelie Becker.vcf");
    assert_eq!(vcard_file_name("Ben Krüger"), "Ben Krüger.vcf", "a letter of any script stays");
    assert_eq!(vcard_file_name("Anna-Lena_2"), "Anna-Lena_2.vcf");
}

#[test]
fn what_a_folder_or_another_app_may_not_hold_is_left_out_of_the_name() {
    assert_eq!(vcard_file_name("a/b\\c:d*e?f"), "a_b_c_d_e_f.vcf", "no separator, no wildcard");
    assert_eq!(vcard_file_name("../../etc/passwd"), "______etc_passwd.vcf", "a name cannot climb out of the folder");
    assert_eq!(vcard_file_name("Dr. Who"), "Dr_ Who.vcf", "no dot but the extension's");
    assert_eq!(vcard_file_name("  padded  "), "padded.vcf");
}

#[test]
fn a_contact_with_no_name_is_contact_and_a_long_name_is_cut_at_a_character() {
    assert_eq!(vcard_file_name(""), "contact.vcf");
    assert_eq!(vcard_file_name("   "), "contact.vcf");
    let long = "ä".repeat(200);
    let name = vcard_file_name(&long);
    assert_eq!(name.chars().count(), MAX_NAME_CHARS + ".vcf".chars().count());
    assert!(name.ends_with(".vcf"));
    assert!(name.starts_with("ä"), "cut at a character, never in the middle of one");
}

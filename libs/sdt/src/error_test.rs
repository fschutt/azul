use super::*;

#[test]
fn a_rule_is_named_in_the_sentence() {
    let e = SdtError::reject(1, "sdt-reject-magic", "the file does not start with the magic");
    assert_eq!(e.kind, Kind::Rejected);
    assert!(e.to_string().contains("rule 1 of section 2.14"));
    assert!(e.to_string().starts_with("sdt-reject-magic"));
}

#[test]
fn a_cap_names_the_setting_that_raises_it() {
    let e = SdtError::too_large("entry-bytes", "the file big.bin", 200, 100);
    assert_eq!(e.kind, Kind::TooLarge);
    assert!(e.detail.contains("entry-bytes"));
    assert!(e.detail.contains("200") && e.detail.contains("100"));
}

#[test]
fn an_error_without_a_rule_prints_code_and_sentence() {
    let e = SdtError::input("sdt-input-empty", "the name is empty");
    assert_eq!(e.to_string(), "sdt-input-empty: the name is empty");
}

#[test]
fn a_cap_of_the_zip_form_names_the_setting_and_the_value_to_raise_it_to() {
    let e = SdtError::cap("entry-bytes", "files/data/big.bin unpacks to more than 128 MiB", Some("200m".into()), "");
    assert_eq!(e.kind, Kind::TooLarge);
    assert_eq!(e.detail, "files/data/big.bin unpacks to more than 128 MiB, the limit of entry-bytes: raise it with --limit entry-bytes=200m");
    let e = SdtError::cap("ratio", "files/db/dump.sql packs 340 to 1", Some("400".into()), "store the file as it is");
    assert!(e.detail.ends_with("--limit ratio=400, or store the file as it is"), "{e}");
    let e = SdtError::cap("path-bytes", "the path /a is 2051 bytes", None, "shorten the folder names");
    assert!(e.detail.ends_with("which is the most the format allows: shorten the folder names"), "{e}");
}

//! The text of the state op: plain JSON, no window.

use super::*;

/// A state with something in every field.
fn full() -> Snapshot {
    Snapshot {
        phone: true,
        contacts: 300,
        favorites: 12,
        duplicates: 3,
        listed: 12,
        shown: "group",
        group: "Book club".to_string(),
        query: "krug".to_string(),
        sort: "last",
        selected: "Ben Kr\u{fc}ger".to_string(),
        selected_row: Some(3),
        reading: "import",
        preview: true,
        preview_open: false,
        sidebar: "rail",
        sheet: "contact",
        tab: 2,
        notice: "Exported to /tmp/x".to_string(),
        confirm_delete: true,
        import_rows: 3,
        import_problems: 1,
        import_field: "friends.vcf".to_string(),
        merge_pairs: 4,
        settings: false,
        writes_in_flight: 2,
    }
}

#[test]
fn the_answer_is_one_object_that_says_success_first() {
    let json = full().to_json();
    assert!(json.starts_with("{\"success\":true,"), "{json}");
    assert!(json.ends_with('}'));
    assert!(!json.contains(",}") && !json.contains(",,"), "{json}");
    assert_eq!(json.matches('{').count(), 1);
}

#[test]
fn every_field_is_named_once_with_its_value() {
    let json = full().to_json();
    for part in [
        "\"phone\":true",
        "\"contacts\":300",
        "\"favorites\":12",
        "\"duplicates\":3",
        "\"listed\":12",
        "\"shown\":\"group\"",
        "\"group\":\"Book club\"",
        "\"query\":\"krug\"",
        "\"sort\":\"last\"",
        "\"selected\":\"Ben Kr\u{fc}ger\"",
        "\"selected_row\":3",
        "\"reading\":\"import\"",
        "\"preview\":true",
        "\"preview_open\":false",
        "\"sidebar\":\"rail\"",
        "\"sheet\":\"contact\"",
        "\"tab\":2",
        "\"notice\":\"Exported to /tmp/x\"",
        "\"confirm_delete\":true",
        "\"import_rows\":3",
        "\"import_problems\":1",
        "\"import_field\":\"friends.vcf\"",
        "\"merge_pairs\":4",
        "\"settings\":false",
        "\"writes_in_flight\":2",
    ] {
        assert_eq!(json.matches(part).count(), 1, "{part} in {json}");
    }
}

#[test]
fn a_contact_that_is_not_in_the_list_has_no_row() {
    let json = Snapshot { selected_row: None, ..full() }.to_json();
    assert!(json.contains("\"selected_row\":null"), "{json}");
}

#[test]
fn text_is_quoted_so_that_a_json_reader_gets_it_back() {
    assert_eq!(quoted(""), "\"\"");
    assert_eq!(quoted("plain"), "\"plain\"");
    assert_eq!(quoted("say \"hi\""), "\"say \\\"hi\\\"\"");
    assert_eq!(quoted("a\\b"), "\"a\\\\b\"");
    assert_eq!(quoted("one\ntwo\tthree\rfour"), "\"one\\ntwo\\tthree\\rfour\"");
    assert_eq!(quoted("bell\u{7}"), "\"bell\\u0007\"");
    // what is no ASCII stays as it is: JSON is UTF-8
    assert_eq!(quoted("\u{141}ukasz \u{738b}\u{82b3}"), "\"\u{141}ukasz \u{738b}\u{82b3}\"");
}

#[test]
fn a_notice_with_quotes_does_not_break_the_object() {
    let json = Snapshot { notice: "\"x\" is not a file\nsorry".to_string(), ..full() }.to_json();
    assert!(json.contains("\"notice\":\"\\\"x\\\" is not a file\\nsorry\""), "{json}");
    // every quote that is not escaped opens or closes a string: an even number of them
    let bare = json.replace("\\\\", "").replace("\\\"", "");
    assert_eq!(bare.matches('"').count() % 2, 0, "{json}");
}

#[test]
fn the_empty_state_is_still_a_whole_object() {
    let json = Snapshot::default().to_json();
    assert!(json.starts_with("{\"success\":true,\"phone\":false,\"contacts\":0,"), "{json}");
    assert!(json.contains("\"shown\":\"\""));
    assert!(json.contains("\"selected_row\":null"));
}

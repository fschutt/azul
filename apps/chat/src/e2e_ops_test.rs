//! The ops: the arguments are plain JSON text.

use super::*;

#[test]
fn the_place_in_the_list_is_read_from_the_arguments() {
    assert_eq!(number_of("{\"index\": 4}", "index"), 4);
    assert_eq!(number_of("{\"index\":0}", "index"), 0);
    assert_eq!(number_of("{}", "index"), 0, "none: the first");
    assert_eq!(number_of("", "index"), 0);
    assert_eq!(number_of("not json", "index"), 0);
    assert_eq!(number_of("{\"index\": -3}", "index"), 0, "no place before the first");
    assert_eq!(number_of("{\"index\": \"two\"}", "index"), 0);
}

#[test]
fn a_text_argument_is_read_and_a_missing_one_is_empty() {
    assert_eq!(text_of("{\"from\":\"dev-anna\"}", "from"), "dev-anna");
    assert_eq!(text_of("{\"from\":\"\"}", "from"), "");
    assert_eq!(text_of("{}", "from"), "");
    assert_eq!(text_of("{\"from\": 3}", "from"), "", "a number is no device");
    assert_eq!(text_of("nonsense", "from"), "");
}

#[test]
fn the_ops_are_named_with_the_apps_prefix_and_each_once() {
    let names: Vec<&str> = OPS.iter().map(|op| op.name).collect();
    assert_eq!(names, [ON_PHONE, LOAD_SAMPLE, OPEN, TYPING, RECORD, FILL, INCOMING, BACKUP, LINK, STATE]);
    for name in &names {
        assert!(name.starts_with("azchat_"), "{name}");
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len());
}

#[test]
fn the_texts_of_a_definition_need_no_escaping() {
    for op in &OPS {
        for text in [op.summary, op.description] {
            assert!(!text.contains('"') && !text.contains('\\'), "{}: {text}", op.name);
        }
        assert!(Json::parse(AzString::from(op.args)).into_result().is_ok(), "{}: {}", op.name, op.args);
    }
}

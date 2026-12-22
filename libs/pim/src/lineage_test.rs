//! The line that says what a file was made from.

use super::*;

const JSON: &str = "{\n  \"format\": \"x\",\n  \"title\": \"Pay \\\"made\\\": rent\"\n}";
const CARD: &str = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Ann\r\nEND:VCARD\r\n";

fn made(text: &str, from: &[&Version]) -> Vec<u8> {
    let line = from.iter().fold(Vec::new(), |line, v| join(&line, &line_of(v)));
    write(text.as_bytes(), &line)
}

#[test]
fn the_line_is_read_back_and_the_text_is_as_before() {
    for text in [JSON, CARD] {
        let one = version_of(&made(text, &[]));
        assert!(one.says && one.from.is_empty());
        let file = made(text, &[&one]);
        assert_eq!(text_of(&file), text.as_bytes());
        let two = version_of(&file);
        assert_eq!((two.from.as_slice(), two.text == one.text), (&[one.id.clone()][..], true));
        assert_ne!(two.id, one.id, "the same text made from another version is another version");
        assert_eq!(write(&file, &two.from), file, "written again it is the same");
    }
    let json: serde_json::Value = serde_json::from_slice(&made(JSON, &[])).expect("it is JSON still");
    assert_eq!(json["title"], "Pay \"made\": rent");
}

#[test]
fn a_long_line_folds_in_a_vcard_and_reads_back() {
    let mut line = Vec::new();
    for n in 0..40 {
        let v = version_of(&write(CARD.replace("Ann", &format!("Ann {n}")).as_bytes(), &line));
        line = line_of(&v);
    }
    let file = write(CARD.as_bytes(), &line);
    assert!(String::from_utf8_lossy(&file).lines().all(|l| l.len() <= 75));
    let v = version_of(&file);
    assert_eq!(v.from, line[..MOST]);
    assert_eq!(text_of(&file), CARD.as_bytes());
}

#[test]
fn versions_say_what_they_are_to_each_other() {
    let one = version_of(&made(JSON, &[]));
    let two = version_of(&made(&JSON.replace("Pay", "Get"), &[&one]));
    let three = version_of(&made(&JSON.replace("Pay", "Send"), &[&one]));
    let both = version_of(&made(&JSON.replace("Pay", "Give"), &[&two, &three]));
    assert_eq!(relate(&two, &one), Relation::Newer);
    assert_eq!(relate(&one, &two), Relation::Older);
    assert_eq!(relate(&two, &three), Relation::Beside);
    assert_eq!((relate(&both, &two), relate(&three, &both)), (Relation::Newer, Relation::Older));
    // Changed back: the text of the first, but newer than the second.
    let back = version_of(&made(JSON, &[&two]));
    assert_eq!(relate(&back, &two), Relation::Newer);
    assert_eq!(relate(&version_of(b"{\n  \"other\": 1\n}"), &two), Relation::Unsaid);
}

#[test]
fn a_file_another_program_changed_is_made_from_the_one_it_changed() {
    let one = version_of(&made(JSON, &[]));
    let file = made(JSON, &[&one]);
    let known = version_of(&file);
    let edited = String::from_utf8(file).unwrap().replace("rent", "rent now");
    assert_eq!(relate(&version_of(edited.as_bytes()), &known), Relation::Newer);
}

#[test]
fn a_joined_line_is_the_same_from_both_sides() {
    let (x, y) = (vec!["c".to_string(), "a".into()], vec!["b".to_string(), "a".into(), "d".into()]);
    assert_eq!(join(&x, &y), join(&y, &x));
    assert_eq!(join(&x, &y), ["b", "c", "a", "d"]);
}

#[test]
fn a_file_with_no_place_for_a_line_stays_as_it_is() {
    for text in ["view=week\n", "{}", "", "{\n}"] {
        assert_eq!(write(text.as_bytes(), &["0123456789ab".into()]), text.as_bytes());
    }
}

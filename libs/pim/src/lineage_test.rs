//! The line that says what a file was made from.

use super::*;

const JSON: &str = "{\n  \"format\": \"x\",\n  \"title\": \"Pay \\\"made\\\": rent\"\n}";
const CARD: &str = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Ann\r\nEND:VCARD\r\n";

fn made(text: &str, from: &[&Version]) -> Vec<u8> {
    let line = from.iter().fold(Line::default(), |line, v| line.join(&v.line));
    made_from(text.as_bytes(), &line)
}

#[test]
fn the_line_is_read_back_and_the_text_is_as_before() {
    for text in [JSON, CARD] {
        let one = version_of(&made(text, &[]));
        assert!(one.says && one.edited.is_none() && one.line.runs.len() == 1);
        let file = made(text, &[&one]);
        assert_eq!(text_of(&file), text.as_bytes());
        let two = version_of(&file);
        assert!(one.is_before(&two) && !two.is_before(&one) && two.text == one.text);
        assert_ne!(two.id, one.id, "the same text made from another version is another version");
        assert_eq!(with_line(&file, &two.line), file, "written again it is the same");
    }
    let json: serde_json::Value = serde_json::from_slice(&made(JSON, &[])).expect("it is JSON still");
    assert_eq!(json["title"], "Pay \"made\": rent");
}

/// The saves of a window, one after the other.
#[test]
fn a_page_typed_with_a_save_every_few_seconds_is_one_entry() {
    let one = version_of(&made(JSON, &[]));
    let (mut line, mut chain) = (one.line.clone(), Chain::default());
    let mut versions = vec![one];
    for n in 0..500 {
        let (file, now) = made_in(JSON.replace("rent", &format!("rent {n}")).as_bytes(), &line, &chain);
        let v = version_of(&file);
        (line, chain) = (v.line.clone(), now);
        versions.push(v);
    }
    let last = &versions[500];
    assert_eq!(last.line.runs.len(), 3, "{}", last.line.text());
    assert!(versions[..500].iter().all(|v| relate(last, v) == Relation::Newer));
    // Somebody else goes on from the hundredth: a version beside the later ones.
    let theirs = version_of(&made(&JSON.replace("Pay", "Send"), &[&versions[100]]));
    assert_eq!(relate(&theirs, &versions[100]), Relation::Newer);
    assert_eq!(relate(&theirs, &versions[101]), Relation::Beside);
}

/// A window goes on with its run only when the last event of it is in the line: a file that was put back,
/// or one written over by a program that drops the line, starts another.
#[test]
fn an_event_never_says_more_than_what_the_version_was_made_from() {
    let one = version_of(&made(JSON, &[]));
    let (file, chain) = made_in(JSON.replace("rent", "a").as_bytes(), &one.line, &Chain::default());
    let two = version_of(&file);
    let (file, chain) = made_in(JSON.replace("rent", "b").as_bytes(), &two.line, &chain);
    let three = version_of(&file);
    let (file, _) = made_in(JSON.replace("rent", "c").as_bytes(), &two.line, &chain);
    assert_eq!(relate(&version_of(&file), &three), Relation::Beside, "it was made from the second one");
    let (file, _) = made_in(JSON.replace("rent", "d").as_bytes(), &one.line, &chain);
    assert_eq!(relate(&version_of(&file), &two), Relation::Beside);
}

#[test]
fn a_long_line_folds_in_a_vcard_and_reads_back() {
    let mut line = Line::default();
    for n in 0..40 {
        line = version_of(&made_from(CARD.replace("Ann", &format!("Ann {n}")).as_bytes(), &line)).line;
    }
    let file = made_from(CARD.as_bytes(), &line);
    assert!(String::from_utf8_lossy(&file).lines().all(|l| l.len() <= 75));
    let v = version_of(&file);
    assert!(v.says && v.edited.is_none());
    assert_eq!((v.line.runs.len(), v.line.top()), (MOST, 41), "the oldest are forgotten");
    assert_eq!(text_of(&file), CARD.as_bytes());
}

/// A pasted card in a note: the words of the end are no end there.
#[test]
fn the_words_of_a_vcards_end_in_a_note_are_text() {
    for note in ["NOTE:BEGIN:VCARD FN:Bo END:VCARD and more", "NOTE:x\r\n END:VCARD\r\n and more"] {
        let card = CARD.replace("FN:Ann", &format!("FN:Ann\r\n{note}"));
        let file = made(&card, &[]);
        assert_eq!(text_of(&file), card.as_bytes());
        assert!(String::from_utf8_lossy(&file).contains(&format!("{note}\r\n{VCARD_PROPERTY}:")));
        assert!(version_of(&file).says);
    }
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
    let file = String::from_utf8(made(JSON, &[&one])).unwrap();
    let known = version_of(file.as_bytes());
    let first = version_of(file.replace("rent", "rent now").as_bytes());
    let second = version_of(file.replace("rent", "rent later").as_bytes());
    assert_eq!(relate(&first, &known), Relation::Newer);
    assert_eq!(relate(&second, &first), Relation::Unsaid, "it kept the line it had read");
    assert_eq!(relate(&known, &first), Relation::Older);
}

#[test]
fn a_joined_line_is_the_same_from_both_sides_and_in_any_order() {
    let one = version_of(&made(JSON, &[]));
    let v: Vec<Version> = ["a", "b", "c"].iter().map(|t| version_of(&made(&JSON.replace("rent", t), &[&one]))).collect();
    let (a, b, c) = (&v[0].line, &v[1].line, &v[2].line);
    assert_eq!(a.join(b), b.join(a));
    assert_eq!(a.join(b).join(c), c.join(a).join(b));
    assert_eq!(a.join(b).heads.len(), 2);
    assert_eq!(a.join(&one.line), *a, "it is in it already");
    assert_eq!(a.join(a), *a);
    let merged = made_from(JSON.as_bytes(), &a.join(b));
    assert_eq!(merged, made_from(JSON.as_bytes(), &b.join(a)), "two devices write the same file");
}

/// Two devices merged the same versions and chose another text: neither holds an edit the other one lacks.
#[test]
fn two_merges_of_the_same_versions_hold_each_other() {
    let one = version_of(&made(JSON, &[]));
    let (a, b) = (version_of(&made(&JSON.replace("rent", "a"), &[&one])), version_of(&made(&JSON.replace("rent", "b"), &[&one])));
    let both = a.line.join(&b.line);
    let x = version_of(&with_line(JSON.replace("rent", "a").as_bytes(), &both));
    let y = version_of(&with_line(JSON.replace("rent", "b").as_bytes(), &both));
    assert!(x.is_held_by(&y) && y.is_held_by(&x));
    assert!(!x.is_before(&y) && !x.is_held_by(&x.clone()), "the same version is no other one");
    assert!(a.is_held_by(&x) && !x.is_held_by(&a) && !a.is_held_by(&b));
}

#[test]
fn a_file_with_no_place_for_a_line_stays_as_it_is() {
    let line = version_of(&made(JSON, &[])).line;
    for text in ["view=week\n", "{}", "", "{\n}", "BEGIN:VCARD\r\nFN:cut off"] {
        assert_eq!(made_from(text.as_bytes(), &line), text.as_bytes());
    }
}

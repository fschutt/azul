//! What is new in a word. (The edits themselves run on a page: `headless/tests/a_phones_keyboard_writes_into_the_field.rs`.)

use super::common_ends;

#[test]
fn only_what_is_new_in_a_word_is_written() {
    let new = |old: &str, word: &str| {
        let (start, end) = common_ends(old, word);
        (old[start..old.len() - end].to_string(), word[start..word.len() - end].to_string())
    };
    let is = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(new("Hall", "Hallo"), is("", "o"));
    assert_eq!(new("Wlt", "Welt"), is("", "e"));
    assert_eq!(new("teh", "the"), is("eh", "he"));
    assert_eq!(new("Hallo", "Hall"), is("o", ""));
    assert_eq!(new("", "ä"), is("", "ä"));
    assert_eq!(new("ää", "ä"), is("ä", ""), "the ends never overlap");
    assert_eq!(new("aa", "aaa"), is("", "a"));
    assert_eq!(new("ä", "ö"), is("ä", "ö"), "two characters that share a byte");
    assert_eq!(new("Hallo", "Hallo"), is("", ""));
}

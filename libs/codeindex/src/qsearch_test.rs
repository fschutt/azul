use super::*;

#[test]
fn exact_beats_prefix_beats_initials_beats_substring_beats_subsequence() {
    let exact = fuzzy_score(b"HashMap", b"hashmap");
    let prefix = fuzzy_score(b"HashMapIter", b"hashmap");
    let initials = fuzzy_score(b"HashMap", b"hm");
    let substring = fuzzy_score(b"MyHashMap", b"hash");
    let subseq = fuzzy_score(b"hamper", b"hmr");
    assert!(exact > prefix && prefix > initials && initials > substring && substring > subseq && subseq > 0, "{} {} {} {} {}", exact, prefix, initials, substring, subseq);
}

#[test]
fn case_exact_matches_rank_above_case_folded() {
    assert!(fuzzy_score(b"Foo", b"Foo") > fuzzy_score(b"Foo", b"foo"));
    assert!(fuzzy_score(b"Foobar", b"Foo") > fuzzy_score(b"Foobar", b"foo"));
}

#[test]
fn no_match_and_odd_input_give_zero() {
    assert_eq!(fuzzy_score(b"abc", b"xyz"), 0);
    assert_eq!(fuzzy_score(b"abc", b""), 0);
    assert_eq!(fuzzy_score(b"", b"a"), 0);
    assert_eq!(fuzzy_score(b"ab", b"abc"), 0);
    assert_eq!(fuzzy_score(&[0xff, 0xfe], b"a"), 0);
}

#[test]
fn shorter_names_rank_higher_among_prefix_matches() {
    assert!(fuzzy_score(b"parse", b"par") > fuzzy_score(b"parse_everything_now", b"par"));
}

#[test]
fn snake_case_initials_match() {
    assert!(fuzzy_score(b"go_to_definition", b"gtd") >= 240);
}

#[test]
fn contains_finds_bytes() {
    assert!(contains(b"hello world", b"o w"));
    assert!(contains(b"abc", b"abc"));
    assert!(!contains(b"abc", b"abcd"));
    assert!(!contains(b"abc", b"d"));
    assert!(contains(b"aab", b"ab"));
    assert!(contains(b"x", b""));
}

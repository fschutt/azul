use super::*;
use crate::lex_rust::lex_rust;
use crate::limits::Limits;
use crate::scan_go::scan_go;
use crate::scan_rust::scan_rust;

fn words_of(src: &[u8]) -> Vec<&[u8]> {
    let mut toks = Vec::new();
    lex_rust(src, &Limits::default(), &mut toks);
    toks.iter().filter(|t| t.kind == T::Ident).map(|t| &src[t.start as usize..t.end as usize]).collect()
}

#[test]
fn every_identifier_of_a_file_is_in_its_filter() {
    let src = include_str!("query.rs");
    let f = scan_rust(src.as_bytes(), &Limits::default());
    assert!(!f.bloom.is_empty());
    let words = words_of(src.as_bytes());
    assert!(words.len() > 100);
    for w in words {
        assert!(may_contain(&f.bloom, w), "{}", String::from_utf8_lossy(w));
    }
}

#[test]
fn names_that_are_not_in_the_file_are_rarely_found() {
    let src = include_str!("query.rs");
    let f = scan_rust(src.as_bytes(), &Limits::default());
    let mut hits = 0;
    let n = 4000;
    for i in 0..n {
        let name = format!("absent_name_{}", i);
        if may_contain(&f.bloom, name.as_bytes()) {
            hits += 1;
        }
    }
    assert!(hits * 20 < n, "{} of {} absent names found", hits, n);
}

#[test]
fn comments_and_strings_are_not_identifiers() {
    let f = scan_rust(b"// zebra\nfn a() { let s = \"giraffe\"; }\n", &Limits::default());
    assert!(may_contain(&f.bloom, b"a"));
    assert!(may_contain(&f.bloom, b"s"));
    assert!(!may_contain(&f.bloom, b"zebra"));
    assert!(!may_contain(&f.bloom, b"giraffe"));
}

#[test]
fn go_files_have_a_filter_too() {
    let f = scan_go(b"package p\n\nfunc Run(ctx context.Context) error { return store.Open(ctx) }\n", &Limits::default());
    for w in ["Run", "ctx", "context", "Context", "error", "store", "Open", "package", "p"] {
        assert!(may_contain(&f.bloom, w.as_bytes()), "{}", w);
    }
}

#[test]
fn an_empty_or_odd_filter_says_yes() {
    assert!(may_contain(&[], b"anything"));
    assert!(may_contain(&[0, 0, 0], b"anything"));
}

#[test]
fn the_size_follows_the_file_within_its_caps() {
    let small = scan_rust(b"fn a() {}", &Limits::default());
    assert_eq!(small.bloom.len(), MIN_WORDS);
    let big_src = "fn some_function_name(argument_one: u32) -> u32 { argument_one + 1 }\n".repeat(20_000);
    let big = scan_rust(big_src.as_bytes(), &Limits::default());
    assert!(big.bloom.len() <= MAX_WORDS);
    assert!(big.bloom.len().is_power_of_two());
    assert!(big.bloom.len() > small.bloom.len());
}

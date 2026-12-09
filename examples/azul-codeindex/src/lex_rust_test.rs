use super::lex_rust::*;
use super::limits::Limits;
use super::tok::*;

fn lex(s: &str) -> Vec<Tok> {
    let mut v = Vec::new();
    lex_rust(s.as_bytes(), &Limits::default(), &mut v);
    v
}

fn kinds(s: &str) -> Vec<T> {
    lex(s).iter().map(|t| t.kind).collect()
}

fn texts(s: &str) -> Vec<String> {
    lex(s).iter().map(|t| s[t.start as usize..t.end as usize].to_string()).collect()
}

#[test]
fn identifiers_numbers_and_punctuation() {
    assert_eq!(texts("fn foo(a: u32) -> u8 {}"), vec!["fn", "foo", "(", "a", ":", "u32", ")", "->", "u8", "{", "}"]);
    assert_eq!(texts("a::b::<C>()"), vec!["a", "::", "b", "::", "<", "C", ">", "(", ")"]);
    assert_eq!(texts("Vec<Vec<u8>>"), vec!["Vec", "<", "Vec", "<", "u8", ">", ">"]);
    assert_eq!(texts("0x1F_u8 1.5e-3f32 1..2 x.0"), vec!["0x1F_u8", "1.5e-3f32", "1", "..", "2", "x", ".", "0"]);
}

#[test]
fn comments_are_dropped_and_doc_comments_are_kept() {
    let k = kinds("// plain\n/// doc\n//! inner\nfn x() {} /* block */ /** bdoc */");
    assert_eq!(k.iter().filter(|k| **k == T::DocOuter).count(), 2);
    assert_eq!(k.iter().filter(|k| **k == T::DocInner).count(), 1);
    // four slashes and /*** are plain comments
    assert!(kinds("//// not doc\n/*** not doc ***/").is_empty());
    // nested block comments
    assert_eq!(texts("/* a /* b */ c */ x"), vec!["x"]);
}

#[test]
fn strings_hide_their_content() {
    assert_eq!(texts(r#"let s = "fn x() { // not a comment";"#), vec!["let", "s", "=", r#""fn x() { // not a comment""#, ";"]);
    assert_eq!(texts(r###"r#"a "quoted" b"# x"###), vec![r###"r#"a "quoted" b"#"###, "x"]);
    assert_eq!(texts(r#"b"bytes" c"cstr" br"raw""#).len(), 3);
    assert_eq!(texts(r#""esc \" quote" y"#), vec![r#""esc \" quote""#, "y"]);
}

#[test]
fn lifetimes_and_chars() {
    assert_eq!(kinds("'a"), vec![T::Lifetime]);
    assert_eq!(kinds("'static"), vec![T::Lifetime]);
    assert_eq!(kinds("'a'"), vec![T::Char]);
    assert_eq!(kinds("'\\n'"), vec![T::Char]);
    assert_eq!(kinds("'\\u{1F600}'"), vec![T::Char]);
    assert_eq!(kinds("b'x'"), vec![T::Char]);
    assert_eq!(kinds("'é'"), vec![T::Char]);
    assert_eq!(kinds("&'a str"), vec![T::Punct, T::Lifetime, T::Ident]);
    assert_eq!(kinds("<'a, 'b>"), vec![T::Punct, T::Lifetime, T::Punct, T::Lifetime, T::Punct]);
    assert_eq!(kinds("'{'"), vec![T::Char]);
}

#[test]
fn raw_identifiers() {
    assert_eq!(texts("r#type r#fn"), vec!["r#type", "r#fn"]);
    assert_eq!(kinds("r#type"), vec![T::Ident]);
}

#[test]
fn lines_and_columns() {
    let t = lex("a\n  b\n\n\tc /* x\ny */ d");
    assert_eq!((t[0].line, t[0].col), (0, 0));
    assert_eq!((t[1].line, t[1].col), (1, 2));
    assert_eq!((t[2].line, t[2].col), (3, 1));
    assert_eq!((t[3].line, t[3].col), (4, 5));
}

#[test]
fn bad_input_never_panics() {
    let nasty: Vec<&[u8]> = vec![
        b"\"unterminated", b"r#\"unterminated", b"/* unterminated", b"'", b"'\\", b"b'", b"r#", b"0x", b"1e", b"\xff\xfe\x00\x01 fn",
        b"#!/usr/bin/env run\nfn x() {}", b"\xef\xbb\xbffn x() {}", b"", b"\n\n\n", b"\x00",
    ];
    for n in nasty {
        let mut v = Vec::new();
        lex_rust(n, &Limits::default(), &mut v);
    }
    // every cut of a real piece of code
    let src = "pub fn f<'a>(x: &'a str) -> Option<&'a str> { let s = r#\"x\"#; /* c */ Some(&x[1..]) } // end\n";
    for cut in 0..src.len() {
        let mut v = Vec::new();
        lex_rust(&src.as_bytes()[..cut], &Limits::default(), &mut v);
    }
}

#[test]
fn a_shebang_is_skipped_but_an_inner_attribute_is_not() {
    assert_eq!(texts("#!/usr/bin/env x\nfn a"), vec!["fn", "a"]);
    assert_eq!(texts("#![allow(x)]"), vec!["#", "!", "[", "allow", "(", "x", ")", "]"]);
}

#[test]
fn a_very_long_line_becomes_one_junk_token() {
    let mut src = String::from("fn a() {}\n");
    src.push_str(&"x ".repeat(40_000));
    src.push_str("\nfn b() {}\n");
    let mut v = Vec::new();
    let info = lex_rust(src.as_bytes(), &Limits::default(), &mut v);
    assert_eq!(info.long_lines, 1);
    assert!(v.iter().any(|t| t.kind == T::Junk));
    assert!(v.len() < 40_000);
    let last = v.last().unwrap();
    assert_eq!(&src[last.start as usize..last.end as usize], "}");
}

#[test]
fn the_token_cap_stops_the_lexer() {
    let lim = Limits { max_tokens: 10, ..Limits::default() };
    let mut v = Vec::new();
    let info = lex_rust(b"a b c d e f g h i j k l m n o p", &lim, &mut v);
    assert_eq!(v.len(), 10);
    assert!(info.tokens_capped);
}

#[test]
fn the_line_count() {
    let mut v = Vec::new();
    assert_eq!(lex_rust(b"a\nb\n", &Limits::default(), &mut v).lines, 2);
    assert_eq!(lex_rust(b"a\nb", &Limits::default(), &mut v).lines, 2);
    assert_eq!(lex_rust(b"", &Limits::default(), &mut v).lines, 0);
}

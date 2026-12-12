use super::*;

fn ok(text: &str) -> Json {
    match parse(text) {
        Ok(v) => v,
        Err(e) => panic!("{:?} should parse, got {:?}", text, e),
    }
}

fn err(text: &str) -> JsonError {
    match parse(text) {
        Ok(v) => panic!("{:?} should not parse, got {:?}", text, v),
        Err(e) => e,
    }
}

/// A small deterministic random source for the garbage tests.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

const SAMPLE: &str = r#"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","message":{"children":[],"code":{"code":"E0308","explanation":null},"level":"error","message":"mismatched types é 😀","spans":[{"column_end":25,"column_start":18,"is_primary":true,"label":null,"line_end":2,"line_start":2,"text":[{"highlight_end":25,"highlight_start":18,"text":"    let x: u32 = \"hello\";"}]}],"rendered":"error[E0308]: mismatched types\n"}}"#;

#[test]
fn reads_the_scalars() {
    assert_eq!(ok("null"), Json::Null);
    assert_eq!(ok("true"), Json::Bool(true));
    assert_eq!(ok("false"), Json::Bool(false));
    assert_eq!(ok("  \n\t 7 \r\n"), Json::Num(7.0));
    assert_eq!(ok("\"x\""), Json::Str("x".to_owned()));
}

#[test]
fn reads_numbers() {
    assert_eq!(ok("0"), Json::Num(0.0));
    assert_eq!(ok("-12"), Json::Num(-12.0));
    assert_eq!(ok("3.25"), Json::Num(3.25));
    assert_eq!(ok("1e3"), Json::Num(1000.0));
    assert_eq!(ok("-2.5E-1"), Json::Num(-0.25));
    assert_eq!(ok("[1,2]"), Json::Arr(vec![Json::Num(1.0), Json::Num(2.0)]));
}

#[test]
fn rejects_bad_numbers() {
    assert!(matches!(err("-"), JsonError::BadNumber { at: 0 }));
    assert!(matches!(err("1e"), JsonError::BadNumber { .. }));
    assert!(matches!(err("--1"), JsonError::BadNumber { .. }));
    assert!(matches!(err("1e999"), JsonError::BadNumber { .. }));
    assert!(matches!(err("[1-2]"), JsonError::BadNumber { at: 1 }));
    let long = "1".repeat(5000);
    assert!(matches!(err(&long), JsonError::BadNumber { at: 0 }));
}

#[test]
fn reads_the_simple_escapes() {
    let v = ok(r#""a\"b\\c\/d\be\ff\ng\rh\ti""#);
    assert_eq!(v.as_str(), Some("a\"b\\c/d\u{8}e\u{c}f\ng\rh\ti"));
}

#[test]
fn reads_unicode_escapes() {
    assert_eq!(ok(r#""\u00e9\u20AC""#).as_str(), Some("\u{e9}\u{20ac}"));
    assert_eq!(ok(r#""\u0041\u0042C""#).as_str(), Some("ABC"));
    assert_eq!(ok(r#""\u0000""#).as_str(), Some("\u{0}"));
}

#[test]
fn joins_surrogate_pairs() {
    assert_eq!(ok(r#""\ud83d\ude00""#).as_str(), Some("\u{1f600}"));
    assert_eq!(ok(r#""x\uD834\uDD1Ey""#).as_str(), Some("x\u{1d11e}y"));
}

#[test]
fn a_lone_surrogate_becomes_the_replacement_character() {
    assert_eq!(ok(r#""\ud83d""#).as_str(), Some("\u{fffd}"));
    assert_eq!(ok(r#""\ud83dx""#).as_str(), Some("\u{fffd}x"));
    assert_eq!(ok(r#""\ude00""#).as_str(), Some("\u{fffd}"));
    // A high surrogate followed by an escape that is not a low surrogate keeps that escape.
    assert_eq!(ok(r#""\ud83d\u0041""#).as_str(), Some("\u{fffd}A"));
}

#[test]
fn rejects_bad_escapes() {
    assert!(matches!(err(r#""\x""#), JsonError::BadEscape { at: 1 }));
    assert!(matches!(err(r#""\u12g4""#), JsonError::BadEscape { at: 5 }));
    assert!(matches!(err(r#""\u12"#), JsonError::Eof { .. }));
    assert!(matches!(err("\"\\"), JsonError::Eof { .. }));
}

#[test]
fn keeps_multibyte_text() {
    assert_eq!(ok("\"gr\u{fc}\u{df}e \u{4e16}\u{754c} \u{1f600}\"").as_str(), Some("gr\u{fc}\u{df}e \u{4e16}\u{754c} \u{1f600}"));
    assert_eq!(ok("\"a\\n\u{e9}\"").as_str(), Some("a\n\u{e9}"));
}

#[test]
fn takes_raw_control_characters_in_strings() {
    assert_eq!(ok("\"a\nb\tc\"").as_str(), Some("a\nb\tc"));
}

#[test]
fn reads_nested_values() {
    let v = ok(r#" { "a": [1, {"b": null}, [true]], "c": {"d": {"e": "deep"}}, "f": "" } "#);
    assert_eq!(v.get("a").and_then(|a| a.at(0)), Some(&Json::Num(1.0)));
    assert_eq!(v.get("a").and_then(|a| a.at(1)).and_then(|o| o.get("b")), Some(&Json::Null));
    assert_eq!(v.get("a").and_then(|a| a.at(2)).and_then(|o| o.at(0)).and_then(Json::as_bool), Some(true));
    assert_eq!(v.path(&["c", "d", "e"]).and_then(Json::as_str), Some("deep"));
    assert_eq!(v.get_str("f"), Some(""));
    assert_eq!(v.get("missing"), None);
    assert_eq!(v.path(&["c", "x", "e"]), None);
}

#[test]
fn reads_empty_containers() {
    assert_eq!(ok("[]"), Json::Arr(vec![]));
    assert_eq!(ok("{}"), Json::Obj(vec![]));
    assert_eq!(ok("[ ]"), Json::Arr(vec![]));
    assert_eq!(ok("{ }"), Json::Obj(vec![]));
    assert_eq!(ok("[[],{}]"), Json::Arr(vec![Json::Arr(vec![]), Json::Obj(vec![])]));
}

#[test]
fn accepts_a_trailing_comma() {
    assert_eq!(ok("[1,2,]"), Json::Arr(vec![Json::Num(1.0), Json::Num(2.0)]));
    assert_eq!(ok(r#"{"a":1,}"#).get("a"), Some(&Json::Num(1.0)));
}

#[test]
fn rejects_broken_structure() {
    assert!(matches!(err("[1 2]"), JsonError::Unexpected { at: 3, found: '2' }));
    assert!(matches!(err("[,]"), JsonError::Unexpected { at: 1, found: ',' }));
    assert!(matches!(err("[1,,2]"), JsonError::Unexpected { at: 3, .. }));
    assert!(matches!(err(r#"{"a" 1}"#), JsonError::Unexpected { at: 5, found: '1' }));
    assert!(matches!(err(r#"{a:1}"#), JsonError::Unexpected { at: 1, found: 'a' }));
    assert!(matches!(err(r#"{"a":}"#), JsonError::Unexpected { at: 5, found: '}' }));
    assert!(matches!(err("]"), JsonError::Unexpected { at: 0, found: ']' }));
}

#[test]
fn reports_the_end_of_the_text() {
    assert!(matches!(err(""), JsonError::Eof { at: 0 }));
    assert!(matches!(err("   "), JsonError::Eof { at: 3 }));
    assert!(matches!(err("["), JsonError::Eof { at: 1 }));
    assert!(matches!(err("[1,"), JsonError::Eof { at: 3 }));
    assert!(matches!(err("{\"a\""), JsonError::Eof { .. }));
    assert!(matches!(err("{\"a\":1"), JsonError::Eof { .. }));
    assert!(matches!(err("\"abc"), JsonError::Eof { .. }));
    assert!(matches!(err("tru"), JsonError::Eof { .. }));
    assert!(matches!(err("nul"), JsonError::Eof { .. }));
}

#[test]
fn rejects_wrong_words_and_trailing_text() {
    assert!(matches!(err("trux"), JsonError::Unexpected { at: 3, found: 'x' }));
    assert!(matches!(err("nil"), JsonError::Unexpected { at: 1, .. }));
    assert!(matches!(err("1 2"), JsonError::Unexpected { at: 2, found: '2' }));
    assert!(matches!(err("{} x"), JsonError::Unexpected { at: 3, found: 'x' }));
}

#[test]
fn names_a_multibyte_character_that_does_not_fit() {
    assert!(matches!(err("[\u{e9}]"), JsonError::Unexpected { at: 1, found: '\u{e9}' }));
    assert!(matches!(err("\u{1f600}"), JsonError::Unexpected { at: 0, found: '\u{1f600}' }));
}

#[test]
fn an_error_knows_its_offset() {
    assert_eq!(err("[1 2]").at(), 3);
    assert_eq!(err("[").at(), 1);
    assert_eq!(JsonError::TooLarge { len: 9 }.at(), 0);
}

#[test]
fn skips_a_byte_order_mark() {
    assert_eq!(ok("\u{feff}{\"a\":1}").get_u64("a"), Some(1));
}

#[test]
fn nesting_up_to_the_cap_is_fine() {
    let text = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    assert!(parse(&text).is_ok());
    let text = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
    assert!(matches!(parse(&text), Err(JsonError::TooDeep { .. })));
}

#[test]
fn nesting_of_1000_is_too_deep() {
    let arrays = format!("{}{}", "[".repeat(1000), "]".repeat(1000));
    assert!(matches!(parse(&arrays), Err(JsonError::TooDeep { at: 128 })));
    let mut objects = String::new();
    for _ in 0..1000 {
        objects.push_str("{\"a\":");
    }
    objects.push('1');
    for _ in 0..1000 {
        objects.push('}');
    }
    assert!(matches!(parse(&objects), Err(JsonError::TooDeep { .. })));
    // An unclosed deep input is also an error, not a crash.
    assert!(matches!(parse(&"[".repeat(100_000)), Err(JsonError::TooDeep { .. })));
}

#[test]
fn a_document_over_the_cap_is_too_large() {
    let big = " ".repeat(MAX_INPUT_BYTES + 1);
    assert_eq!(parse(&big), Err(JsonError::TooLarge { len: MAX_INPUT_BYTES + 1 }));
}

#[test]
fn a_long_string_is_read() {
    let body = "ab\u{e9}".repeat(400_000);
    let text = format!("\"{}\"", body);
    assert_eq!(ok(&text).as_str().map(str::len), Some(body.len()));
    let escaped = format!("\"{}\"", "a\\n".repeat(300_000));
    assert_eq!(ok(&escaped).as_str().map(str::len), Some(600_000));
}

#[test]
fn a_big_array_is_read() {
    let mut text = String::from("[");
    for i in 0..100_000 {
        if i > 0 {
            text.push(',');
        }
        text.push_str(&i.to_string());
    }
    text.push(']');
    let v = ok(&text);
    assert_eq!(v.as_arr().map(|a| a.len()), Some(100_000));
    assert_eq!(v.at(99_999).and_then(Json::as_u64), Some(99_999));
}

#[test]
fn the_helpers_check_their_types() {
    let v = ok(r#"{"n":7,"neg":-3,"frac":1.5,"big":1e30,"s":"x","b":true,"a":[1],"z":null}"#);
    assert_eq!(v.get_u64("n"), Some(7));
    assert_eq!(v.get("neg").and_then(Json::as_u64), None);
    assert_eq!(v.get("neg").and_then(Json::as_i64), Some(-3));
    assert_eq!(v.get("frac").and_then(Json::as_u64), None);
    assert_eq!(v.get("frac").and_then(Json::as_i64), None);
    assert_eq!(v.get("frac").and_then(Json::as_f64), Some(1.5));
    assert_eq!(v.get("big").and_then(Json::as_u64), None);
    assert_eq!(v.get("big").and_then(Json::as_i64), None);
    assert_eq!(v.get_str("n"), None);
    assert_eq!(v.get_bool("b"), Some(true));
    assert_eq!(v.get_bool("s"), None);
    assert_eq!(v.get_arr("a").map(|a| a.len()), Some(1));
    assert_eq!(v.get_arr("s"), None);
    assert!(v.get("z").map(Json::is_null).unwrap_or(false));
    assert_eq!(v.at(0), None);
    assert_eq!(Json::Null.get("a"), None);
    assert_eq!(v.as_obj().map(|o| o.len()), Some(8));
}

#[test]
fn a_duplicate_key_gives_the_first_and_both_stay() {
    let v = ok(r#"{"k":1,"k":2}"#);
    assert_eq!(v.get_u64("k"), Some(1));
    assert_eq!(v.as_obj().map(|o| o.len()), Some(2));
}

#[test]
fn the_object_keeps_its_order() {
    let v = ok(r#"{"z":1,"a":2,"m":3}"#);
    let keys: Vec<&str> = v.as_obj().unwrap_or(&[]).iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, vec!["z", "a", "m"]);
}

#[test]
fn reads_a_real_rustc_line() {
    let v = ok(SAMPLE);
    assert_eq!(v.get_str("reason"), Some("compiler-message"));
    assert_eq!(v.path(&["message", "code", "code"]).and_then(Json::as_str), Some("E0308"));
    assert_eq!(v.path(&["message", "message"]).and_then(Json::as_str), Some("mismatched types \u{e9} \u{1f600}"));
    let span = v.path(&["message", "spans"]).and_then(|s| s.at(0));
    assert_eq!(span.and_then(|s| s.get_u64("column_start")), Some(18));
    assert_eq!(span.and_then(|s| s.get("label")).map(Json::is_null), Some(true));
}

#[test]
fn parse_prefix_stops_after_the_value() {
    let text = "  {\"a\":1} trailing";
    let (v, end) = parse_prefix(text).unwrap_or((Json::Null, 0));
    assert_eq!(v.get_u64("a"), Some(1));
    assert_eq!(&text[end..], " trailing");
    assert!(parse(text).is_err());
}

#[test]
fn parse_lines_gives_the_objects_with_their_line_numbers() {
    let text = "log line\n{\"a\":1}\n\n   {\"b\":2}\r\nnot json {\n[1]\n{\"c\":3}";
    let got: Vec<(usize, Option<u64>)> = parse_lines(text)
        .map(|(i, r)| (i, r.ok().and_then(|v| v.as_obj().and_then(|o| o.first().and_then(|(_, v)| v.as_u64())))))
        .collect();
    assert_eq!(got, vec![(1, Some(1)), (3, Some(2)), (6, Some(3))]);
}

#[test]
fn parse_lines_reports_a_broken_line_and_goes_on() {
    let text = "{\"a\":1}\n{\"b\":\n{\"c\":3}\n";
    let got: Vec<(usize, bool)> = parse_lines(text).map(|(i, r)| (i, r.is_ok())).collect();
    assert_eq!(got, vec![(0, true), (1, false), (2, true)]);
}

#[test]
fn parse_lines_of_nothing_is_empty() {
    assert_eq!(parse_lines("").count(), 0);
    assert_eq!(parse_lines("\n\n\n").count(), 0);
    assert_eq!(parse_lines("abc\ndef").count(), 0);
}

#[test]
fn every_prefix_of_a_sample_is_an_error_or_a_value() {
    let mut cuts = 0;
    for end in 0..=SAMPLE.len() {
        if let Some(prefix) = SAMPLE.get(..end) {
            let _ = parse(prefix);
            let _ = parse_prefix(prefix);
            cuts += 1;
        }
    }
    assert!(cuts > 400);
    // Only the whole sample is a document.
    assert!(parse(SAMPLE).is_ok());
    assert!(parse(&SAMPLE[..SAMPLE.len() - 1]).is_err());
}

#[test]
fn every_suffix_of_a_sample_never_panics() {
    for start in 0..SAMPLE.len() {
        if let Some(suffix) = SAMPLE.get(start..) {
            let _ = parse(suffix);
        }
    }
}

#[test]
fn random_garbage_never_panics() {
    let mut rng = Rng(0x9e3779b97f4a7c15);
    for _ in 0..300 {
        let len = (rng.next() % 200) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        let text = String::from_utf8_lossy(&bytes);
        let _ = parse(&text);
        let _ = parse_lines(&text).count();
    }
}

#[test]
fn random_json_alphabet_never_panics() {
    let alphabet: &[u8] = b"{}[]\":,\\u0123456789-+.eEtrufalsn \n\x7f";
    let mut rng = Rng(42);
    for _ in 0..2000 {
        let len = (rng.next() % 60) as usize;
        let text: String = (0..len).map(|_| alphabet[(rng.next() % alphabet.len() as u64) as usize] as char).collect();
        let _ = parse(&text);
    }
}

#[test]
fn mutating_each_byte_of_a_sample_never_panics() {
    let bytes = SAMPLE.as_bytes();
    for i in 0..bytes.len() {
        for repl in [b'"', b'\\', b'{', b'}', b'[', 0u8, b'u'] {
            let mut copy = bytes.to_vec();
            copy[i] = repl;
            let text = String::from_utf8_lossy(&copy);
            let _ = parse(&text);
        }
    }
}

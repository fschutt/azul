use super::*;

const CAP: usize = 1024 * 1024;

fn code(text: &str) -> &'static str {
    parse(text.as_bytes(), CAP).unwrap_err().code
}

fn nested(levels: usize) -> String {
    // `{"a":{"a":...{}...}}` with `levels` objects
    let mut text = String::new();
    for _ in 0..levels - 1 {
        text.push_str("{\"a\":");
    }
    text.push_str("{}");
    for _ in 0..levels - 1 {
        text.push('}');
    }
    text
}

#[test]
fn a_manifest_shaped_value_is_read_with_its_members_in_order() {
    let value = parse(br#"{"name":"A site","sdt":{"format":1,"files":[{"path":"/index.html"}],"flag":true,"none":null}}"#, CAP).unwrap();
    assert_eq!(value.get("name").and_then(Json::as_str), Some("A site"));
    let sdt = value.get("sdt").unwrap();
    assert_eq!(sdt.get("format").and_then(Json::as_int), Some(1));
    assert_eq!(sdt.get("files").and_then(Json::as_arr).map(<[Json]>::len), Some(1));
    assert_eq!(sdt.get("flag").and_then(Json::as_bool), Some(true));
    assert_eq!(sdt.get("none"), Some(&Json::Null));
    let names: Vec<&str> = sdt.as_obj().unwrap().iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["format", "files", "flag", "none"]);
}

// vector 14: nesting of 12 passes; 13, 5,000 and 100,000 are refused with constant stack use
#[test]
fn a_nesting_of_twelve_passes_and_thirteen_is_refused() {
    assert!(parse(nested(12).as_bytes(), CAP).is_ok());
    let e = parse(nested(13).as_bytes(), CAP).unwrap_err();
    assert_eq!((e.code, e.rule), ("sdt-reject-json-depth", 15));
}

#[test]
fn a_nesting_of_five_thousand_and_of_a_hundred_thousand_is_refused_without_a_deep_stack() {
    for levels in [5_000usize, 100_000] {
        // arrays this time, and not closed: the refusal comes at level 13 and the rest is never read
        let text = "[".repeat(levels);
        assert_eq!(code(&text), "sdt-reject-json-depth", "{levels} levels");
        let text = nested(levels);
        assert_eq!(code(&text), "sdt-reject-json-depth", "{levels} levels of objects");
    }
}

// vector 15: strings, names, sizes
#[test]
fn a_string_over_four_kib_and_a_name_over_sixty_four_bytes_are_refused_at_their_limit() {
    let at_limit = format!("{{\"a\":\"{}\"}}", "x".repeat(4096));
    assert!(parse(at_limit.as_bytes(), CAP).is_ok());
    let over = format!("{{\"a\":\"{}\"}}", "x".repeat(4097));
    assert_eq!(code(&over), "sdt-reject-json-string");
    let name_ok = format!("{{\"{}\":1}}", "n".repeat(64));
    assert!(parse(name_ok.as_bytes(), CAP).is_ok());
    let name_over = format!("{{\"{}\":1}}", "n".repeat(65));
    assert_eq!(code(&name_over), "sdt-reject-json-name");
}

#[test]
fn a_manifest_over_its_size_cap_is_refused_before_it_is_read() {
    let big = format!("[{}]", "1,".repeat(600) + "1");
    let e = parse(big.as_bytes(), 1000).unwrap_err();
    assert_eq!(e.code, "sdt-too-large");
    assert!(e.detail.contains("manifest-bytes"));
}

#[test]
fn a_huge_string_costs_no_more_than_the_limit() {
    // 3 MiB of text in one string: refused at 4 KiB, long before the end
    let text = format!("\"{}\"", "y".repeat(3 * 1024 * 1024));
    assert_eq!(parse(text.as_bytes(), 4 * 1024 * 1024).unwrap_err().code, "sdt-reject-json-string");
}

// vector 16: keys and numbers
#[test]
fn a_duplicate_key_is_refused_in_an_inner_object_and_after_sixteen_members() {
    assert_eq!(code(r#"{"a":1,"a":2}"#), "sdt-reject-json-duplicate");
    assert_eq!(code(r#"{"x":{"b":1,"c":2,"b":3}}"#), "sdt-reject-json-duplicate");
    let mut members: Vec<String> = (0..40).map(|n| format!("\"k{n}\":{n}")).collect();
    assert!(parse(format!("{{{}}}", members.join(",")).as_bytes(), CAP).is_ok());
    members.push("\"k33\":0".to_string());
    assert_eq!(code(&format!("{{{}}}", members.join(","))), "sdt-reject-json-duplicate");
}

#[test]
fn the_reserved_names_are_refused_anywhere() {
    assert_eq!(code(r#"{"__proto__":1}"#), "sdt-reject-json-reserved");
    assert_eq!(code(r#"{"a":[{"constructor":1}]}"#), "sdt-reject-json-reserved");
    assert_eq!(code(r#"{"a":{"b":{"prototype":{}}}}"#), "sdt-reject-json-reserved");
    // a value is no name
    assert!(parse(br#"{"a":"__proto__"}"#, CAP).is_ok());
}

#[test]
fn only_integers_from_zero_to_two_to_the_fifty_third_minus_one_pass() {
    assert_eq!(parse(b"0", CAP).unwrap(), Json::Int(0));
    assert_eq!(parse(b"9007199254740991", CAP).unwrap(), Json::Int(MAX_INT));
    for bad in ["9007199254740992", "1e3", "1E3", "1.0", "-0", "-1", "01", "1.5", "12345678901234567890"] {
        assert_eq!(code(bad), "sdt-reject-json-number", "{bad}");
    }
}

#[test]
fn a_lone_surrogate_and_a_nul_and_other_control_characters_are_refused() {
    assert_eq!(code(r#""\ud800""#), "sdt-reject-json-surrogate");
    assert_eq!(code(r#""\udc00""#), "sdt-reject-json-surrogate");
    assert_eq!(code(r#""\ud800A""#), "sdt-reject-json-surrogate");
    assert_eq!(code(r#""\u0000""#), "sdt-reject-json-control");
    assert_eq!(code(r#""\u0001""#), "sdt-reject-json-control");
    assert_eq!(code(r#""\r""#), "sdt-reject-json-control");
    assert_eq!(code("\"a\u{0}b\""), "sdt-reject-json-control");
    assert_eq!(code("\"a\u{7f}b\""), "sdt-reject-json-control");
    assert_eq!(code("\"a\tb\""), "sdt-reject-json-control", "a raw tab is no JSON; the escape is");
    assert_eq!(parse(br#""a\tb\n""#, CAP).unwrap(), Json::Str("a\tb\n".to_string()));
    // a pair of surrogates is one character
    assert_eq!(parse(br#""\ud83d\ude00""#, CAP).unwrap(), Json::Str("\u{1F600}".to_string()));
}

#[test]
fn invalid_utf_8_and_trailing_text_and_empty_input_are_refused() {
    assert_eq!(parse(&[b'"', 0xff, 0xfe, b'"'], CAP).unwrap_err().code, "sdt-reject-json-utf8");
    assert_eq!(code("{} {}"), "sdt-reject-json-trailing");
    assert_eq!(code("{}x"), "sdt-reject-json-trailing");
    assert_eq!(code(""), "sdt-reject-json-syntax");
    assert_eq!(code("{"), "sdt-reject-json-syntax");
    assert_eq!(code("[1,]"), "sdt-reject-json-syntax");
    assert_eq!(code(r#"{"a":1,}"#), "sdt-reject-json-syntax");
    assert_eq!(code("tru"), "sdt-reject-json-syntax");
    assert_eq!(code(r#""\x""#), "sdt-reject-json-syntax");
}

#[test]
fn the_writer_and_the_reader_agree_and_the_writer_escapes() {
    let value = Json::Obj(vec![
        ("name".to_string(), Json::Str("a \"quoted\" \\ name\nwith a line".to_string())),
        ("list".to_string(), Json::Arr(vec![Json::Int(1), Json::Bool(false), Json::Null])),
        ("empty".to_string(), Json::Obj(Vec::new())),
    ]);
    let text = to_text(&value);
    assert_eq!(text, "{\"name\":\"a \\\"quoted\\\" \\\\ name\\nwith a line\",\"list\":[1,false,null],\"empty\":{}}");
    assert_eq!(parse(text.as_bytes(), CAP).unwrap(), value);
}

#[test]
fn a_manifest_of_many_strings_is_read_in_linear_time() {
    // B1 of the scan of 2026-12-17: every character of a string used to validate the rest of the manifest again, which is quadratic.
    // 22,000 strings of 40 characters (with one two-byte character each) are 900 KiB; the quadratic reading needs about 10^11 byte checks.
    let item = format!("\"{}\u{e9}{}\"", "a".repeat(19), "b".repeat(20));
    let text = format!("[{}]", vec![item; 22_000].join(","));
    assert!(text.len() > 900_000);
    let before = azul_testroom::thread_time();
    let value = parse(text.as_bytes(), 1024 * 1024).unwrap();
    let took = azul_testroom::thread_time() - before;
    assert_eq!(value.as_arr().map(<[Json]>::len), Some(22_000));
    assert!(took.as_secs() < 2, "the reading took {took:?}");
}

#[test]
fn a_character_of_four_bytes_at_the_end_of_a_string_is_whole() {
    let text = "[\"a\u{1f600}\",\"\u{1f600}\"]";
    let value = parse(text.as_bytes(), 1024).unwrap();
    assert_eq!(value.as_arr().and_then(|items| items[0].as_str().map(str::to_string)).as_deref(), Some("a\u{1f600}"));
}

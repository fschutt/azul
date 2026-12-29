use super::*;

fn ok(text: &str) -> Table {
    parse(text).unwrap_or_else(|e| panic!("line {}: {}", e.line, e.what))
}

fn bad(text: &str) -> TomlError {
    parse(text).unwrap_err()
}

fn str_of<'a>(table: &'a Table, key: &str) -> &'a str {
    match table.get(key) {
        Some(Value::Str(text)) => text,
        other => panic!("{key} is {other:?}"),
    }
}

fn sub<'a>(table: &'a Table, key: &str) -> &'a Table {
    match table.get(key) {
        Some(Value::Table(inner)) => inner,
        other => panic!("{key} is {other:?}"),
    }
}

#[test]
fn keys_values_comments_and_tables_are_read() {
    let t = ok("format = 2 # the format\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = 'Example Docs'\nhosts = [\"a.example.org\", \"b.example.org\"]\nflag = true\n");
    assert_eq!(t.get("format"), Some(&Value::Int(2)));
    let site = sub(&t, "site");
    assert_eq!(str_of(site, "name"), "Example Docs");
    assert_eq!(site.get("flag"), Some(&Value::Bool(true)));
    assert_eq!(site.get("hosts"), Some(&Value::Arr(vec![Value::Str("a.example.org".into()), Value::Str("b.example.org".into())])));
    assert_eq!(site.entry("flag").map(|e| e.line), Some(7));
}

#[test]
fn an_array_of_tables_and_an_inline_array_give_the_same_data() {
    let a = ok("[[redirect]]\nfrom = \"/a\"\nto = \"/b\"\n[[redirect]]\nfrom = \"/c\"\nto = \"/d\"\n");
    let b = ok("redirect = [\n  { from = \"/a\", to = \"/b\" },\n  { from = \"/c\", to = \"/d\" },\n]\n");
    let rows = |t: &Table| match t.get("redirect") {
        Some(Value::Arr(rows)) => rows.iter().map(|row| match row {
            Value::Table(row) => (str_of(row, "from").to_string(), str_of(row, "to").to_string()),
            other => panic!("{other:?}"),
        }).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(rows(&a), rows(&b));
    assert_eq!(rows(&a).len(), 2);
}

#[test]
fn nested_tables_dotted_keys_and_a_table_written_after_its_child_are_read() {
    let t = ok("[run.limits]\nmemory_mb = 512\n[run]\ncommand = [\"php\"]\nenv.TZ = \"UTC\"\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n[[run.mount]]\nguest = \"/data\"\n");
    let run = sub(&t, "run");
    assert_eq!(sub(run, "limits").get("memory_mb"), Some(&Value::Int(512)));
    assert_eq!(str_of(sub(run, "env"), "TZ"), "UTC");
    match run.get("mount") {
        Some(Value::Arr(rows)) => assert_eq!(rows.len(), 2),
        other => panic!("{other:?}"),
    }
}

#[test]
fn strings_have_their_escapes_and_literal_strings_have_none() {
    let t = ok("a = \"x\\ty\\u00e9\\\\\"\nb = 'c:\\dir'\n\"quoted key\" = 1\n");
    assert_eq!(str_of(&t, "a"), "x\ty\u{e9}\\");
    assert_eq!(str_of(&t, "b"), "c:\\dir");
    assert_eq!(t.get("quoted key"), Some(&Value::Int(1)));
}

#[test]
fn numbers_take_underscores_and_a_sign() {
    let t = ok("a = 1_000\nb = -5\nc = +7\nd = 0\n");
    assert_eq!((t.get("a"), t.get("b"), t.get("c"), t.get("d")), (Some(&Value::Int(1000)), Some(&Value::Int(-5)), Some(&Value::Int(7)), Some(&Value::Int(0))));
}

#[test]
fn a_key_written_twice_names_both_lines() {
    let e = bad("a = 1\nb = 2\na = 3\n");
    assert_eq!(e.line, 3);
    assert!(e.what.contains("the key a is written twice") && e.what.contains("line 1"), "{}", e.what);
    let e = bad("[site]\nhosts = []\n[site]\n");
    assert_eq!(e.line, 3);
    assert!(e.what.contains("[site] is written twice"), "{}", e.what);
    let e = bad("[site]\nname = \"a\"\nname = \"b\"\n");
    assert_eq!(e.line, 3);
    let e = bad("a = { x = 1, x = 2 }\n");
    assert!(e.what.contains("the key x is written twice"), "{}", e.what);
}

#[test]
fn a_value_outside_the_subset_is_refused_with_a_sentence() {
    for (text, part) in [
        ("a = 1.5\n", "fraction"),
        ("a = 1979-05-27\n", "date"),
        ("a = 0xff\n", "base 16"),
        ("a = \"\"\"x\"\"\"\n", "several lines"),
        ("a = static\n", "written in quotes"),
        ("a = 007\n", "leading zero"),
        ("a = 99999999999999999999\n", "larger"),
        ("a = \"abc\n", "not closed"),
        ("a = \"x\\q\"\n", "no escape"),
        ("a = 1 2\n", "one key and one value"),
        ("a =\n", "value was expected"),
    ] {
        let e = bad(text);
        assert!(e.what.contains(part), "{text:?}: {}", e.what);
        assert_eq!(e.line, 1, "{text:?}");
    }
}

#[test]
fn nesting_deeper_than_twelve_levels_is_refused() {
    let deep = format!("a = {}1{}\n", "[".repeat(13), "]".repeat(13));
    assert!(bad(&deep).what.contains("deeper than 12"));
    let fine = format!("a = {}1{}\n", "[".repeat(12), "]".repeat(12));
    assert!(parse(&fine).is_ok());
    let long_key = (0..13).map(|n| format!("k{n}")).collect::<Vec<_>>().join(".");
    assert!(bad(&format!("{long_key} = 1\n")).what.contains("more than 12 parts"));
}

#[test]
fn a_long_string_and_a_long_key_are_refused() {
    let long = format!("a = \"{}\"\n", "x".repeat(MAX_STRING_BYTES + 1));
    assert!(bad(&long).what.contains("longer than"));
    let key = format!("\"{}\" = 1\n", "k".repeat(MAX_KEY_BYTES + 1));
    assert!(bad(&key).what.contains("longer than"));
}

#[test]
fn a_header_over_a_value_is_refused() {
    assert!(bad("a = 1\n[a]\nb = 2\n").what.contains("[a] is written twice") || bad("a = 1\n[a]\nb = 2\n").what.contains("written"));
    assert!(bad("[[a]]\nb = 1\n[a]\n").what.contains("written twice") || bad("[[a]]\nb = 1\n[a]\n").what.contains("written"));
    assert!(bad("a = [{ b = 1 }]\n[[a]]\nc = 2\n").what.contains("written after"));
}

#[test]
fn a_file_of_two_hundred_thousand_keys_is_read_at_once() {
    let mut text = String::from("[files]\n");
    for n in 0..200_000 {
        text.push_str(&format!("\"files/dir{}/file{n}.html\" = \"sha256-{:064x}\"\n", n % 500, n));
    }
    let started = azul_storage::testing::Worked::new();
    let t = ok(&text);
    assert_eq!(sub(&t, "files").entries.len(), 200_000);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

#[test]
fn crlf_line_ends_and_a_missing_last_newline_are_read() {
    let t = ok("a = 1\r\n[t]\r\nb = \"x\"\r\nc = 2");
    assert_eq!(str_of(sub(&t, "t"), "b"), "x");
    assert_eq!(sub(&t, "t").get("c"), Some(&Value::Int(2)));
}

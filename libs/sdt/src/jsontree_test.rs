use super::*;

fn refused(text: &str, line: usize, column: usize, part: &str) {
    let error = parse(text).expect_err(text);
    assert_eq!(line_column(text, error.at), (line, column), "{error:?}\n{text}");
    assert!(error.what.contains(part), "{part:?} is not in {:?}\n{text}", error.what);
}

fn get<'a>(spot: &'a Spot, key: &str) -> &'a Spot {
    let Node::Obj(members) = &spot.node else { panic!("{spot:?} is no object") };
    &members.iter().find(|member| member.key == key).unwrap_or_else(|| panic!("no {key}")).value
}

#[test]
fn values_and_their_places_are_read() {
    let text = "\u{feff}{\r\n  \"a\": [1, -2, true, \"\\u00e4\\ud83d\\ude00\\/\\n\"],\n\t\"b\": { \"c\": false, \"d\": {} } }\n";
    let top = parse(text).unwrap();
    let a = get(&top, "a");
    assert_eq!(line_column(text, a.at), (2, 8));
    let Node::Arr(items) = &a.node else { panic!() };
    let nodes: Vec<&Node> = items.iter().map(|item| &item.node).collect();
    assert_eq!(nodes, [&Node::Int(1), &Node::Int(-2), &Node::Bool(true), &Node::Str("\u{e4}\u{1f600}/\n".to_string())]);
    assert_eq!(line_column(text, items[2].at), (2, 16));
    assert_eq!(get(get(&top, "b"), "c").node, Node::Bool(false));
    assert_eq!(get(get(&top, "b"), "d").node, Node::Obj(Vec::new()));
    assert_eq!(parse(&format!("{{\"n\": {}}}", i64::MAX)).unwrap(), Spot { at: 0, node: Node::Obj(vec![Member { key: "n".to_string(), at: 1, value: Spot { at: 6, node: Node::Int(i64::MAX) } }]) });
}

#[test]
fn what_people_write_by_mistake_has_its_own_sentence_and_place() {
    refused("{\n  // the name\n  \"a\": 1\n}", 2, 3, "JSON has no comments");
    refused("{ \"a\": 1 /* x */ }", 1, 10, "JSON has no comments");
    refused("{\n  \"a\": 1,\n}", 2, 9, "remove it (JSON has no comma after the last key)");
    refused("{ \"a\": [1, 2,] }", 1, 13, "remove it (JSON has no comma after the last item)");
    refused("{ a: 1 }", 1, 3, "the key a is written in quotes: \"a\"");
    refused("{ 'a': 1 }", 1, 3, "\"double quotes\"");
    refused("{ \"a\": 'x' }", 1, 8, "text is written in \"double quotes\"");
    refused("{ \"a\": static }", 1, 8, "text is written in quotes (\"static\")");
    refused("{ \"a\": null }", 1, 8, "leave the key out");
    refused("{ \"a\": 1\n  \"b\": 2 }", 2, 3, "a comma is missing before this key");
    refused("{ \"a\" 1 }", 1, 7, "after the key \"a\" comes '1', and : was expected");
    refused("{ \"a\": 1, \"b\": 2,\n \"a\": 3 }", 2, 2, "written twice (first on line 1)");
    refused("{ \"a\": \"x\ny\" }", 1, 8, "not closed in its line");
    refused("{ \"a\": \"x", 1, 8, "not closed");
    refused("{ \"a\": \"C:\\dir\" }", 1, 11, "a backslash itself is \\\\");
    refused("{ \"a\": [1, 2", 1, 8, "the list that starts here is not closed with ]");
    refused("{ \"a\": { \"b\": 1", 1, 8, "the object that starts here is not closed with }");
    refused("{ \"a\": 1 } x", 1, 12, "after the last } comes 'x'");
    refused("", 1, 1, "the file is empty");
    refused("format = 3\n", 1, 1, "format is no value");
}

#[test]
fn numbers_are_whole_numbers() {
    for (text, part) in [("1.5", "no whole number"), ("1e3", "no whole number"), ("+1", "no whole number"), ("-", "no whole number"), ("007", "leading zero"), ("-01", "leading zero"), ("0x10", "no whole number"), (".5", "no whole number"), ("9223372036854775808", "larger than")] {
        refused(&format!("{{ \"a\": {text} }}"), 1, 8, part);
    }
    assert!(parse("{ \"a\": -9223372036854775808, \"b\": 0, \"c\": -0 }").is_ok());
}

#[test]
fn escapes_and_control_characters() {
    refused("{ \"a\": \"\\ud800\" }", 1, 9, "half of a character");
    refused("{ \"a\": \"\\ud800\\u0041\" }", 1, 9, "half of a character");
    refused("{ \"a\": \"\\udc00\" }", 1, 9, "half of a character");
    refused("{ \"a\": \"\\u12\" }", 1, 9, "4 hexadecimal digits");
    refused("{ \"a\": \"\\u+123\" }", 1, 9, "4 hexadecimal digits");
    refused("{ \"a\": \"\\", 1, 9, "a backslash starts an escape");
    refused("{ \"a\": \"\t\" }", 1, 9, "a control character is in the text");
    refused("{ \"a\": \"\u{7f}\" }", 1, 9, "a control character is in the text");
    refused("{ \"a\": \"\\\u{e4}\" }", 1, 9, "a backslash starts an escape");
}

#[test]
fn a_hostile_file_is_refused_at_its_cap_and_never_takes_the_stack() {
    let deep = format!("{{\"a\":{}{}}}", "[".repeat(MAX_DEPTH - 1), "]".repeat(MAX_DEPTH - 1));
    assert!(parse(&deep).is_ok());
    refused(&format!("{{\"a\":{}{}}}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH)), 1, 6 + MAX_DEPTH - 1, "nested deeper than 12 levels");
    assert!(parse(&"[".repeat(1_000_000)).is_err());
    assert!(parse(&"{\"a\":".repeat(200_000)).is_err());
    refused(&format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_STRING_BYTES + 1)), 1, 6, "a text is longer than 65536 bytes");
    assert!(parse(&format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_STRING_BYTES))).is_ok());
    refused(&format!("{{\"{}\":1}}", "k".repeat(MAX_KEY_BYTES + 1)), 1, 2, "a key is longer than 4096 bytes");
    let many = format!("{{\"a\":[{}0]}}", "0,".repeat(MAX_VALUES));
    assert!(parse(&many).unwrap_err().what.contains("more than 100000 values"));
    assert!(parse(&" ".repeat(MAX_FILE_BYTES + 1)).unwrap_err().what.contains("the most is 1048576"));
    let twice: String = (0..50_000).map(|at| format!("\"k{at}\":0,")).collect();
    let started = azul_storage::testing::Worked::new();
    assert!(parse(&format!("{{{twice}\"k0\":1}}")).unwrap_err().what.contains("written twice"));
    assert!(started.elapsed().as_secs() < 20, "the time grows with the size and not with its square");
}

/// A small generator: each seed is one text of pieces that a reader stumbles over.
#[test]
fn no_text_makes_the_reader_panic() {
    let pieces = ["{", "}", "[", "]", ":", ",", "\"", "\\", "\"a\"", "\"\\u", "d800", "0", "-", "1e", "true", "nul", " ", "\n", "/", "\u{e4}", "\u{1f600}", "\u{0}", "'", "a"];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..12 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            text.push_str(pieces[(state % pieces.len() as u64) as usize]);
        }
        if let Err(error) = parse(&text) {
            let _ = line_column(&text, error.at);
        }
    }
}

#[test]
fn the_writer_and_the_reader_agree() {
    let text = "{\n  \"a\": \"\\\"\\\\\\n\\t\\r\\u0001\\u007f \u{e4}\",\n  \"b\": [{ \"c\": 1 }, [], {}, true, -5],\n  \"long\": [\n    \"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\",\n    \"yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy\"\n  ]\n}\n";
    let read = parse(text).unwrap();
    assert_eq!(pretty(&read.node), text);
    assert_eq!(pretty(&parse(&pretty(&read.node)).unwrap().node), text);
    assert!(pretty(&read.node).lines().all(|line| line.chars().count() <= 120));
    assert_eq!(inline(&Node::Obj(Vec::new())), "{}");
}

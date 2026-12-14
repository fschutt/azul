use std::io::Cursor;

use super::*;

static TOOLS: [Tool; 2] = [
    Tool { name: "demo_echo", description: "Gives back the text it is given.", schema: r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}"# },
    Tool { name: "demo_fail", description: "Always fails, with a reason.", schema: r#"{"type":"object","properties":{}}"# },
];

static SPEC: Spec = Spec {
    name: "demo",
    version: "9.8.7",
    instructions: "Demo runs nothing. Call demo_echo once.",
    tools: &TOOLS,
    cut_note: "demo_echo gives the end of a text, `demo get` the whole of it",
};

struct Demo;

impl Handler for Demo {
    fn call(&self, tool: &str, args: &Value, now: u64) -> Reply {
        match tool {
            "demo_echo" => match args.get("text").and_then(Value::as_str) {
                Some("long") => Reply::Text("é".repeat(MOST_TEXT_BYTES)),
                Some(text) => Reply::Text(format!("{text} at {now}")),
                None => Reply::Failed("demo_echo needs text (a string)".to_string()),
            },
            _ => Reply::Failed("this always fails".to_string()),
        }
    }
}

/// Sends the messages through `serve`, over a pipe made of memory, and gives the answers.
fn ask(messages: &[Value]) -> Vec<Value> {
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let mut out = Vec::new();
    serve(&SPEC, &Demo, &mut Cursor::new(input.into_bytes()), &mut out, &|| 42).unwrap();
    String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON ({e}): {l}"))).collect()
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

#[test]
fn initialize_tools_list_and_a_call_go_over_a_pipe() {
    let answers = ask(&[
        request(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        request(2, "tools/list", json!({})),
        request(3, "tools/call", json!({"name": "demo_echo", "arguments": {"text": "hi"}})),
        request(4, "ping", json!({})),
    ]);
    assert_eq!(answers.len(), 4, "a notification has no answer: {answers:?}");
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[0]["result"]["serverInfo"], json!({"name": "demo", "version": "9.8.7"}));
    assert_eq!(answers[0]["result"]["instructions"], SPEC.instructions);
    let names: Vec<&str> = answers[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["demo_echo", "demo_fail"]);
    assert_eq!(answers[1]["result"]["tools"][0]["inputSchema"]["required"], json!(["text"]));
    assert_eq!(answers[2]["result"]["content"][0]["text"], "hi at 42");
    assert_eq!(answers[2]["result"]["isError"], false);
    assert_eq!(answers[3]["result"], json!({}));
    assert_eq!(answers.iter().map(|a| a["id"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4]);
}

#[test]
fn a_version_that_is_not_known_gets_the_newest_one() {
    let answers = ask(&[request(1, "initialize", json!({"protocolVersion": "1999-01-01"})), request(2, "initialize", json!({})), request(3, "initialize", json!({"protocolVersion": "2024-11-05"}))]);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[1]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[2]["result"]["protocolVersion"], "2024-11-05");
}

#[test]
fn a_tool_that_fails_is_an_error_of_the_tool_and_an_unknown_one_is_an_error_of_the_protocol() {
    let answers = ask(&[
        request(1, "tools/call", json!({"name": "demo_fail"})),
        request(2, "tools/call", json!({"name": "demo_echo", "arguments": {}})),
        request(3, "tools/call", json!({"name": "demo_nothing"})),
        request(4, "tools/call", json!({})),
        request(5, "tools/call", json!({"name": "demo_echo", "arguments": "text"})),
    ]);
    assert_eq!((answers[0]["result"]["isError"].as_bool(), answers[0]["result"]["content"][0]["text"].as_str()), (Some(true), Some("this always fails")));
    assert_eq!(answers[1]["result"]["isError"], true);
    assert_eq!(answers[2]["error"]["code"], -32602);
    assert_eq!(answers[2]["error"]["message"], "no tool demo_nothing");
    assert_eq!(answers[3]["error"]["code"], -32602);
    // arguments that are no object are no arguments: the tool says what it needs
    assert_eq!(answers[4]["result"]["isError"], true);
}

#[test]
fn a_message_that_is_not_a_request_is_answered_with_the_error_of_the_protocol() {
    let mut out = Vec::new();
    let input = "not json\n[1,2]\n{\"jsonrpc\":\"2.0\",\"id\":7}\n{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"nothing/here\"}\n{\"jsonrpc\":\"2.0\",\"id\":9,\"result\":{}}\n\n   \n";
    serve(&SPEC, &Demo, &mut Cursor::new(input.as_bytes().to_vec()), &mut out, &|| 0).unwrap();
    let answers: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(answers.len(), 4, "an answer of the client and the empty lines are no requests: {answers:?}");
    assert_eq!(answers[0]["error"]["code"], -32700);
    assert_eq!(answers[0]["id"], Value::Null);
    assert_eq!(answers[1]["error"]["code"], -32600);
    assert_eq!((answers[2]["id"].as_u64(), answers[2]["error"]["code"].as_i64()), (Some(7), Some(-32600)));
    assert_eq!((answers[3]["id"].as_u64(), answers[3]["error"]["code"].as_i64()), (Some(8), Some(-32601)));
}

#[test]
fn a_message_over_the_limit_is_skipped_and_the_next_one_is_read() {
    let big = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"pad\":\"{}\"}}\n", "x".repeat(MOST_MESSAGE_BYTES + 10));
    let next = format!("{}\n", request(2, "ping", json!({})));
    let mut out = Vec::new();
    serve(&SPEC, &Demo, &mut Cursor::new(format!("{big}{next}").into_bytes()), &mut out, &|| 0).unwrap();
    let answers: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[0]["error"]["code"], -32600);
    assert!(answers[0]["error"]["message"].as_str().unwrap().contains(&MOST_MESSAGE_BYTES.to_string()));
    assert_eq!(answers[1]["id"], 2);
}

#[test]
fn a_line_is_read_without_more_than_the_limit_in_memory() {
    let mut input = Cursor::new(b"one\r\ntwo\nlast".to_vec());
    assert_eq!(read_line_capped(&mut input, 10).unwrap(), Line::Message("one".to_string()));
    assert_eq!(read_line_capped(&mut input, 10).unwrap(), Line::Message("two".to_string()));
    assert_eq!(read_line_capped(&mut input, 10).unwrap(), Line::Message("last".to_string()));
    assert_eq!(read_line_capped(&mut input, 10).unwrap(), Line::Eof);
    let mut long = Cursor::new(b"0123456789abc\nnext\n".to_vec());
    assert_eq!(read_line_capped(&mut long, 10).unwrap(), Line::TooLong);
    assert_eq!(read_line_capped(&mut long, 10).unwrap(), Line::Message("next".to_string()));
    // a line of exactly the limit is read, one byte more is not
    assert_eq!(read_line_capped(&mut Cursor::new(b"0123456789\n".to_vec()), 10).unwrap(), Line::Message("0123456789".to_string()));
    assert_eq!(read_line_capped(&mut Cursor::new(b"0123456789a\n".to_vec()), 10).unwrap(), Line::TooLong);
    // a line that has no end and is too long
    assert_eq!(read_line_capped(&mut Cursor::new(b"0123456789abc".to_vec()), 10).unwrap(), Line::TooLong);
}

#[test]
fn the_server_writes_nothing_but_one_line_for_each_answer() {
    let mut out = Vec::new();
    let input = format!("{}\n{}\n{}\n", request(1, "ping", json!({})), json!({"jsonrpc": "2.0", "method": "notifications/cancelled"}), request(2, "tools/list", json!({})));
    serve(&SPEC, &Demo, &mut Cursor::new(input.into_bytes()), &mut out, &|| 0).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 2);
    assert!(text.ends_with('\n'));
    assert!(text.lines().all(|l| l.starts_with('{') && l.ends_with('}') && !l.contains('\n')));
}

#[test]
fn a_text_over_the_limit_is_cut_at_a_character_with_a_line_that_says_where_the_rest_is() {
    let answers = ask(&[request(1, "tools/call", json!({"name": "demo_echo", "arguments": {"text": "long"}}))]);
    let text = answers[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.len() < MOST_TEXT_BYTES + 200, "{}", text.len());
    assert!(text.contains(&format!("... cut at {MOST_TEXT_BYTES} bytes: demo_echo gives the end of a text, `demo get` the whole of it")));
    assert!(text.starts_with('é'));
    assert_eq!(cut(&SPEC, "short"), "short");
}

#[test]
fn a_whole_number_is_a_number_of_zero_or_more_and_a_missing_one_is_none() {
    assert_eq!(whole(None), Ok(None));
    assert_eq!(whole(Some(&Value::Null)), Ok(None));
    assert_eq!(whole(Some(&json!(7))), Ok(Some(7)));
    assert!(whole(Some(&json!(-1))).unwrap_err().contains("not a whole number"));
    assert!(whole(Some(&json!("7"))).is_err());
    assert!(whole(Some(&json!(1.5))).is_err());
}

#[test]
fn what_the_tools_cost_is_the_bytes_of_the_list_and_the_instructions_over_four() {
    let cost = tokens(&SPEC);
    assert_eq!((tools_json(&SPEC).to_string().len() + SPEC.instructions.len()) / 4, cost);
    assert!(cost < TOKEN_BUDGET, "{cost}");
    let lines = tool_lines(&SPEC);
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "demo_echo: Gives back the text it is given.");
    assert_eq!(lines[2], SPEC.instructions);
    assert!(lines[3].starts_with(&format!("about {cost} tokens in every request of a session")) && lines[3].contains("the budget is 400"), "{}", lines[3]);
}

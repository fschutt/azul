//! The Model Context Protocol on stdin and stdout (JSON-RPC 2.0, one message a line), written by hand with serde_json, for every program that
//! has tools for an agent. A program gives a [`Spec`] (its name, its sentences, its table of tools) and a [`Handler`] (what a tool does); the
//! protocol, the caps and the count of the tokens are here once.
//!
//! The descriptions of the tools are input tokens on every request of the session, so a program has a few tools of one sentence each, and
//! its own test keeps the list under [`TOKEN_BUDGET`] tokens (see [`tokens`]). A big answer is never put into a message: it is a path and the
//! command that reads it. The server writes nothing to stdout but answers.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

/// The versions of the protocol this server speaks, the newest first. A client that asks for another one is given the first.
static VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// More than this in one message is skipped with an error: nothing here is read into memory without a limit.
pub const MOST_MESSAGE_BYTES: usize = 1 << 20;
/// The text of one answer is cut here, with a line that says where the rest is.
pub const MOST_TEXT_BYTES: usize = 8000;
/// The tools of a program together with the sentences of its server stay under this many tokens (bytes / 4, model output).
pub const TOKEN_BUDGET: usize = 400;

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// The JSON schema of the arguments, as text.
    pub schema: &'static str,
}

/// What a program tells its clients about itself.
pub struct Spec {
    /// `serverInfo.name`: the name of the program.
    pub name: &'static str,
    pub version: &'static str,
    /// What the client is told about the server. It says what is not built, so that no agent looks for it.
    pub instructions: &'static str,
    pub tools: &'static [Tool],
    /// The line that follows a text that was cut: where the whole of it is (a command of the program).
    pub cut_note: &'static str,
}

/// What a tool says: text, and whether it is an error of the tool (a job that failed is no error of the tool).
pub enum Reply {
    Text(String),
    Failed(String),
}

/// What the tools of a program do. `tool` is the name of one of `Spec::tools`; `args` is an object.
pub trait Handler {
    fn call(&self, tool: &str, args: &Value, now: u64) -> Reply;
}

/// A JSON-RPC error: its code and message.
type Rpc = (i64, String);

/// The `tools` of a `tools/list` answer.
pub fn tools_json(spec: &Spec) -> Value {
    Value::Array(
        spec.tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "inputSchema": serde_json::from_str::<Value>(t.schema).unwrap_or(Value::Null)}))
            .collect(),
    )
}

/// What the tools and the sentences of the server cost a session in every request: bytes / 4. Model output, not a count of a tokenizer.
pub fn tokens(spec: &Spec) -> usize {
    (tools_json(spec).to_string().len() + spec.instructions.len()) / 4
}

/// The lines `<program> mcp --tools` prints: each tool and its sentence, the instructions, and what they cost.
pub fn tool_lines(spec: &Spec) -> Vec<String> {
    let mut lines: Vec<String> = spec.tools.iter().map(|t| format!("{}: {}", t.name, t.description)).collect();
    lines.push(spec.instructions.to_string());
    lines.push(format!("about {} tokens in every request of a session (bytes / 4: model output; the budget is {TOKEN_BUDGET})", tokens(spec)));
    lines
}

/// Reads messages from `input` until it ends, and writes one line for each that asks for an answer. `clock` gives the time in milliseconds.
pub fn serve(spec: &Spec, handler: &dyn Handler, input: &mut dyn BufRead, output: &mut dyn Write, clock: &dyn Fn() -> u64) -> io::Result<()> {
    loop {
        let answer = match read_line_capped(input, MOST_MESSAGE_BYTES)? {
            Line::Eof => return Ok(()),
            Line::TooLong => Some(error_line(&Value::Null, -32600, &format!("a message is {MOST_MESSAGE_BYTES} bytes at most: it was skipped"))),
            Line::Message(text) if text.trim().is_empty() => None,
            Line::Message(text) => handle(spec, handler, &text, clock()),
        };
        if let Some(line) = answer {
            writeln!(output, "{line}")?;
            output.flush()?;
        }
    }
}

/// The answer to one message, or none when it is a notification.
pub fn handle(spec: &Spec, handler: &dyn Handler, text: &str, now: u64) -> Option<String> {
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Some(error_line(&Value::Null, -32700, &format!("parse error: {e}"))),
    };
    let Some(request) = value.as_object() else {
        return Some(error_line(&Value::Null, -32600, "a request is a JSON object"));
    };
    let id = request.get("id").cloned();
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        // an answer of the client to a request of ours (there is none), or a message that is none
        return if request.contains_key("result") || request.contains_key("error") { None } else { id.map(|id| error_line(&id, -32600, "a request has a method")) };
    };
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let outcome: Result<Value, Rpc> = match method {
        "initialize" => Ok(initialize(spec, &params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools_json(spec) })),
        "tools/call" => call(spec, handler, &params, now),
        m if m.starts_with("notifications/") => return None,
        other => Err((-32601, format!("no method {other}"))),
    };
    let id = id?;
    Some(match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
        Err((code, message)) => error_line(&id, code, &message),
    })
}

fn initialize(spec: &Spec, params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
    let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": spec.name, "version": spec.version},
        "instructions": spec.instructions,
    })
}

fn call(spec: &Spec, handler: &dyn Handler, params: &Value, now: u64) -> Result<Value, Rpc> {
    let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "tools/call needs the name of a tool".to_string()))?;
    if !spec.tools.iter().any(|t| t.name == name) {
        return Err((-32602, format!("no tool {name}")));
    }
    let none = json!({});
    let args = params.get("arguments").filter(|a| a.is_object()).unwrap_or(&none);
    let (text, is_error) = match handler.call(name, args, now) {
        Reply::Text(t) => (t, false),
        Reply::Failed(t) => (t, true),
    };
    Ok(json!({"content": [{"type": "text", "text": cut(spec, &text)}], "isError": is_error}))
}

/// A text of more than [`MOST_TEXT_BYTES`] is cut at a character, with the line that says so.
pub fn cut(spec: &Spec, text: &str) -> String {
    if text.len() <= MOST_TEXT_BYTES {
        return text.to_string();
    }
    let mut end = MOST_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... cut at {MOST_TEXT_BYTES} bytes: {}", &text[..end], spec.cut_note)
}

pub fn error_line(id: &Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// A whole number from a JSON value that may be missing.
pub fn whole(value: Option<&Value>) -> Result<Option<u64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("{v} is not a whole number of 0 or more")),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the lines of the input

#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Eof,
    Message(String),
    TooLong,
}

/// One line of `input`, without reading more than `most` bytes of it into memory: a longer line is read to its end and dropped.
pub fn read_line_capped(input: &mut dyn BufRead, most: usize) -> io::Result<Line> {
    let mut buf: Vec<u8> = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok(match (too_long, buf.is_empty()) {
                (true, _) => Line::TooLong,
                (false, true) => Line::Eof,
                (false, false) => Line::Message(String::from_utf8_lossy(&buf).into_owned()),
            });
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let take = end.unwrap_or(chunk.len());
        if !too_long {
            if buf.len() + take > most {
                too_long = true;
                buf = Vec::new();
            } else {
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        input.consume(end.map_or(take, |at| at + 1));
        if end.is_some() {
            if too_long {
                return Ok(Line::TooLong);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(Line::Message(String::from_utf8_lossy(&buf).into_owned()));
        }
    }
}

#[cfg(test)]
#[path = "rpc_test.rs"]
mod tests;

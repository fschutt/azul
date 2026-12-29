//! What this program and the runner of the server say to each other, on the standard input and output. `functions/frame.rs` of azrun describes it: a frame is
//! one letter, the length of the body as four bytes, the largest first, and the body.

use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    panic,
    process::exit,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde_json::{json, Map, Value};

use crate::{Call, Failed, Hook, Refused, Wrong};

/// What this program writes before its first frame, so that nothing printed before is taken for one.
static MAGIC: &[u8] = b"\0azl-fn 1\n";
/// The type of a text that a webhook answers with.
static TEXT: &str = "text/plain; charset=utf-8";

/// Takes the one call of this program and answers it with what `handler` gives: a JSON object with the fields of `output`, or a number, a text or a bool, which
/// becomes the field `value`. Call it once, as the last thing in `main`.
///
/// A webhook answers with `null` (status 204), a status, a text, or `{ "status": 200, "type": "text/html", "body": "..." }`.
///
/// A panic is a line in the log with its place, and the call has failed.
pub fn serve(handler: impl FnOnce(&Call) -> Result<Value, Wrong>) {
    let out = match own_output() {
        Ok(out) => out,
        Err(error) => {
            eprintln!("the output of this program cannot be kept for its answer: {error}");
            exit(1);
        }
    };
    let answers = Arc::new(Mutex::new(Answers { out, stand: Stand::NoCall }));
    note_panics(&answers);
    match serve_on(&mut io::stdin().lock(), &answers, handler) {
        Ok(()) => {}
        // The runner has no call for this program any more.
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => exit(0),
        Err(error) => {
            eprintln!("the runner and this program do not understand each other: {error}");
            exit(3);
        }
    }
}

/// Whether the call has its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    NoCall,
    Called,
    Answered,
}

/// The way back to the runner.
struct Answers {
    out: Box<dyn Write + Send>,
    stand: Stand,
}

impl Answers {
    fn frame(&mut self, kind: u8, body: &[u8]) -> io::Result<()> {
        let length = u32::try_from(body.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "an answer has less than 4 GiB"))?;
        let mut bytes = Vec::with_capacity(5 + body.len());
        bytes.push(kind);
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend_from_slice(body);
        self.out.write_all(&bytes)?;
        self.out.flush()
    }

    fn json(&mut self, kind: u8, value: &Value) -> io::Result<()> {
        self.stand = Stand::Answered;
        self.frame(kind, value.to_string().as_bytes())
    }

    fn failed(&mut self, message: &str, place: &str) -> io::Result<()> {
        self.json(b'E', &json!({ "message": message.chars().take(2000).collect::<String>(), "where": place }))
    }
}

fn locked(answers: &Mutex<Answers>) -> MutexGuard<'_, Answers> {
    answers.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A panic of the code of the site ends the program at once: its sentence goes to the runner before that.
fn note_panics(answers: &Arc<Mutex<Answers>>) {
    let answers = Arc::clone(answers);
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        // The lock is held only while a frame is written, and no code of the site runs then.
        if let Ok(mut answers) = answers.try_lock() {
            if answers.stand == Stand::Called {
                let payload = info.payload();
                let text = payload.downcast_ref::<&str>().map(|text| (*text).to_string()).or_else(|| payload.downcast_ref::<String>().cloned()).unwrap_or_default();
                // drop: the runner that would hear of it is gone
                let _ = answers.failed(&format!("panic: {text}"), &info.location().map(ToString::to_string).unwrap_or_default());
            }
        }
        usual(info);
    }));
}

fn take(from: &mut dyn Read, kind: u8) -> io::Result<Vec<u8>> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    if head[0] != kind {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("the frame {} came and not {}", head[0].escape_ascii(), kind.escape_ascii())));
    }
    let length = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    let mut body = Vec::new();
    // Read in pieces: a length alone makes no memory.
    let came = from.take(u64::from(length)).read_to_end(&mut body)?;
    if came < length as usize { Err(io::ErrorKind::UnexpectedEof.into()) } else { Ok(body) }
}

fn read_json(from: &mut dyn Read, kind: u8) -> io::Result<Value> {
    Ok(serde_json::from_slice(&take(from, kind)?)?)
}

fn serve_on(from: &mut dyn Read, answers: &Mutex<Answers>, handler: impl FnOnce(&Call) -> Result<Value, Wrong>) -> io::Result<()> {
    let init = read_json(from, b'I')?;
    {
        let mut answers = locked(answers);
        answers.out.write_all(MAGIC)?;
        answers.frame(b'R', b"")?;
    }
    let mut request = read_json(from, b'C')?;
    let body = if request.get("hook").is_some() { Some(take(from, b'B')?) } else { None };
    let call = call_of(&init, &mut request, body);
    locked(answers).stand = Stand::Called;
    let result = handler(&call).and_then(|value| {
        let answer = if call.hook.is_some() { to_a_webhook(value) } else { fields_of(value).map(|fields| (fields, None)) };
        answer.map_err(Failed)
    });
    let mut answers = locked(answers);
    match result {
        Ok((answer, body)) => {
            answers.json(b'A', &answer)?;
            body.map_or(Ok(()), |body| answers.frame(b'B', body.as_bytes()))
        }
        Err(Refused(sentence)) => answers.json(b'N', &json!({ "message": sentence })),
        Err(Failed(why)) => answers.failed(&why, ""),
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn texts(value: &Value) -> BTreeMap<String, String> {
    value.as_object().into_iter().flatten().map(|(name, value)| (name.clone(), text(value))).collect()
}

fn call_of(init: &Value, request: &mut Value, body: Option<Vec<u8>>) -> Call {
    let name = text(&request["name"]);
    let headers: BTreeMap<String, String> = texts(&request["hook"]["headers"]).into_iter().map(|(name, value)| (name.to_ascii_lowercase(), value)).collect();
    Call {
        function: text(&init["functions"][&name]["function"]),
        name,
        input: request["input"].take(),
        identity: request["identity"].take(),
        hook: body.map(|body| Hook { body, headers }),
        site: text(&init["site"]),
        version: init["version"].as_u64().unwrap_or_default(),
        variables: texts(&request["env"]),
    }
}

/// The answer to a page has fields.
fn fields_of(value: Value) -> Result<Value, String> {
    match value {
        Value::Object(_) => Ok(value),
        Value::Null => Ok(json!({})),
        Value::Bool(_) | Value::Number(_) | Value::String(_) => Ok(json!({ "value": value })),
        Value::Array(_) => Err("a server function answers with fields that have names, and not with a list".to_string()),
    }
}

/// The answer to another server: the status and the type, and then the body.
fn to_a_webhook(value: Value) -> Result<(Value, Option<String>), String> {
    let (status, kind, body) = match value {
        Value::Null => (204, TEXT.to_string(), String::new()),
        Value::Number(_) => (status_of(&value)?, TEXT.to_string(), String::new()),
        Value::String(body) => (200, TEXT.to_string(), body),
        Value::Object(fields) => parts_of(&fields)?,
        Value::Bool(_) | Value::Array(_) => return Err("a webhook answers with null, a status, a text, or status, type and body".to_string()),
    };
    Ok((json!({ "status": status, "type": kind }), Some(body)))
}

fn status_of(value: &Value) -> Result<u64, String> {
    value.as_u64().filter(|status| (200..=599).contains(status)).ok_or_else(|| format!("a webhook answers with a status from 200 to 599, and not with {value}"))
}

fn parts_of(fields: &Map<String, Value>) -> Result<(u64, String, String), String> {
    if let Some(other) = fields.keys().find(|name| !["status", "type", "body"].contains(&name.as_str())) {
        return Err(format!("the answer of a webhook has status, type and body, and no {other}"));
    }
    let part = |name: &str, usual: &str| match fields.get(name) {
        None => Ok(usual.to_string()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{name} in the answer of a webhook is a text")),
    };
    Ok((fields.get("status").map_or(Ok(200), status_of)?, part("type", TEXT)?, part("body", "")?))
}

/// The output for the frames alone. What the site prints with `println!` goes to the log from here on, like what it prints with `eprintln!`: on the output of
/// the frames one word of it would spoil the answer.
#[cfg(target_os = "wasi")]
fn own_output() -> io::Result<Box<dyn Write + Send>> {
    use std::{fs::File, os::fd::FromRawFd};

    use crate::network::system::{copy_of, put_in_place_of};

    let own = copy_of(1)?;
    put_in_place_of(copy_of(2)?, 1)?;
    // SAFETY: the number was made two lines ago for this one use, and nobody else has it.
    Ok(Box::new(unsafe { File::from_raw_fd(own) }))
}

/// A program that runs on the computer of its author, for a try without a server.
#[cfg(not(target_os = "wasi"))]
fn own_output() -> io::Result<Box<dyn Write + Send>> {
    Ok(Box::new(io::stdout()))
}

#[cfg(test)]
#[path = "wire_test.rs"]
mod tests;

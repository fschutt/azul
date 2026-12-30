//! The program of a site for the tests of the runner (`azrun/src/functions/host_test.rs`): it does what a function may do, and tries what it may not.
//!
//! ```text
//! cargo rustc --release --target wasm32-wasip1 -p azlin-fn --features https --example hostile -- -C strip=debuginfo
//! ```
//!
//! `strip`, because the release profile of this repository keeps debug information, and a program of a site has at most 16 MiB.

use std::{
    cell::Cell,
    collections::hash_map::RandomState,
    fs,
    hash::BuildHasher,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use azlin_fn::{connect, connect_to, serve, variable, Call, Failed, Refused, Wrong};
use azul_crypto::{ct::ct_eq, kdf::mac_sha256};
use serde_json::{json, Value};

/// What a call would leave behind for the next one.
static COUNT: AtomicU64 = AtomicU64::new(0);
/// The own file of the program, as it sees it.
static OWN_FILE: &str = "/app/_azl/server/functions.wasm";
/// Where a call tries to leave a file.
static LEFT: [&str; 4] = ["/tmp/left", "/app/left", "/azl/left", "/var/left"];

fn main() {
    println!("printed before the frames");
    // The library keeps its own number for the answers. This program took one for itself before that.
    let output = raw::output();
    let goes_on = Cell::new(false);
    serve(|call| run(call, output, &goes_on));
    while goes_on.get() {
        COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

fn run(call: &Call, output: raw::Output, goes_on: &Cell<bool>) -> Result<Value, Wrong> {
    let text = |name: &str| call.input[name].as_str().ok_or_else(|| Failed(format!("{name} is missing")));
    let number = |name: &str| call.input[name].as_i64().ok_or_else(|| Failed(format!("{name} is missing")));
    match call.function.as_str() {
        "echo" => Ok(json!({ "text": text("text")?, "number": call.input["number"].as_i64().unwrap_or(0), "who": call.identity["sub"] })),
        "price" => Ok(json!(number("a")? * number("b")?)),
        "leave" => Ok(leave()),
        "seen" => Ok(json!({ "count": COUNT.load(Ordering::SeqCst), "files": LEFT.iter().filter(|path| Path::new(path).exists()).collect::<Vec<_>>(), "random": RandomState::new().hash_one(1) })),
        "loop" => loop {
            COUNT.fetch_add(1, Ordering::Relaxed);
        },
        "eat" => {
            let mut all = Vec::new();
            loop {
                all.push(std::hint::black_box(vec![1u8; 1 << 20]));
            }
        }
        "eat_files" => Ok((0..).find(|number| fs::write(format!("/tmp/{number}"), vec![1u8; 1 << 20]).is_err()).map_or(Value::Null, |number: u64| json!({ "mib": number }))),
        "connect" => {
            let (host, port) = text("to")?.trim_start_matches("tcp://").rsplit_once(':').ok_or_else(|| Failed("to is host:port".to_string()))?;
            Ok(said(connect(host, port.parse()?)))
        }
        "connect_to" => Ok(said(connect_to(text("to")?.parse()?))),
        "hold" => {
            let mut stream = connect("127.0.0.1", 3306)?;
            stream.write_all(b"hello\n")?;
            let answer = first_line(&stream)?;
            // It is open until the program ends.
            std::mem::forget(stream);
            Ok(json!({ "said": answer }))
        }
        "prints" => {
            let key = variable!(call, "PAY_KEY")?;
            println!("printed {key}");
            eprintln!("to the log {key}");
            Ok(json!(1))
        }
        "throws" => Err(Failed(format!("no luck with {}", variable!(call, "PAY_KEY")?))),
        "panics" => panic!("nobody thought of {}", variable!(call, "PAY_KEY")?),
        "refuses" => Err(Refused("Der Warenkorb ist leer.".to_string())),
        "ends" => std::process::exit(0),
        "https" => https(call),
        "asks" => variable!(call, "NOT_THERE").map(|value| json!(value)),
        "hook" => signed(call),
        "raw" => {
            raw::write(output, text("how")?)?;
            Ok(json!({ "second": true }))
        }
        "goes_on" => {
            goes_on.set(true);
            Ok(json!({}))
        }
        "reads" => Ok(json!({ "read": of_the_paths(call, |path| fs::read(path).is_ok() || fs::read_dir(path).is_ok_and(|list| list.count() > 0)) })),
        // What is in each folder; `null` for one that it cannot look into.
        "lists" => Ok(json!({ "lists": call.input["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).map(names_in).collect::<Vec<_>>() })),
        "writes" => Ok(json!({ "written": of_the_paths(call, |path| fs::write(path, "x").is_ok() || fs::remove_file(path).is_ok()) })),
        // The engine says yes when it has copied the file into /tmp, also when it could not take it away from its place.
        "moves" => Ok(json!({ "moved": of_the_paths(call, |path| fs::rename(path, "/tmp/taken").is_ok()), "still_there": of_the_paths(call, |path| fs::read(path).is_ok()) })),
        _ => Err(call.no_such_function()),
    }
}

/// Pays: a request with a key to the host that the input names, which has a certificate of the authority `root`.
#[cfg(feature = "https")]
fn https(call: &Call) -> Result<Value, Wrong> {
    let text = |name: &str| call.input[name].as_str().ok_or_else(|| Failed(format!("{name} is missing")));
    let (web, url) = (azlin_fn::Https::believing(&[text("root")?.to_string()])?, text("url")?);
    let key = variable!(call, "PAY_KEY")?;
    let mut answer = web.agent(url).post(url).header("Authorization", format!("Bearer {key}")).send("cart=7").map_err(|error| web.why(url, &error))?;
    Ok(json!({ "status": answer.status().as_u16(), "body": answer.body_mut().read_to_string()? }))
}

#[cfg(not(feature = "https"))]
fn https(_: &Call) -> Result<Value, Wrong> {
    Err(Failed("this program was built without the feature https".to_string()))
}

/// The paths in the input for which `can` holds.
fn of_the_paths<'a>(call: &'a Call, can: impl Fn(&str) -> bool) -> Vec<&'a str> {
    call.input["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|path| can(path)).collect()
}

/// The names in a folder, in their order.
fn names_in(folder: &str) -> Option<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(folder).ok()?.map(|entry| Some(entry.ok()?.file_name().to_string_lossy().to_string())).collect::<Option<_>>()?;
    names.sort();
    Some(names)
}

/// Changes all that it can reach, its own file too.
fn leave() -> Value {
    COUNT.fetch_add(1, Ordering::SeqCst);
    for path in LEFT {
        // drop: whether it worked is asked below
        let _ = fs::write(path, "x");
    }
    let _ = fs::write(OWN_FILE, "x");
    let _ = fs::rename(OWN_FILE, "/app/other.wasm");
    let _ = fs::remove_file(OWN_FILE);
    let there = |path: &str| Path::new(path).exists();
    json!({ "tmp": there(LEFT[0]), "app": there(LEFT[1]), "gone": !fs::read(OWN_FILE).is_ok_and(|bytes| bytes.starts_with(b"\0asm")) })
}

fn first_line(stream: &TcpStream) -> std::io::Result<String> {
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(line)
}

fn said(connection: std::io::Result<TcpStream>) -> Value {
    match connection.and_then(|stream| first_line(&stream)) {
        Ok(line) => json!({ "ok": true, "why": "", "said": line }),
        Err(error) => json!({ "ok": false, "why": error.to_string(), "said": "" }),
    }
}

/// Another server signs the raw body with a key that both know.
fn signed(call: &Call) -> Result<Value, Wrong> {
    let hook = call.hook.as_ref().ok_or_else(|| Failed("this is a webhook".to_string()))?;
    let mac = mac_sha256(variable!(call, "PAY_KEY")?.as_bytes(), &hook.body).map_err(|error| Failed(error.to_string()))?;
    let signature: Option<Vec<u8>> = hook.header("X-Signature").filter(|text| text.is_ascii()).and_then(|text| (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok()).collect());
    let good = signature.is_some_and(|signature| ct_eq(&mac, &signature));
    Ok(if good { json!({ "status": 200, "body": "thanks" }) } else { json!({ "status": 400, "body": "bad signature" }) })
}

/// Writes past the library onto the output of the frames, as a program would that does not want to be understood.
#[cfg(target_os = "wasi")]
mod raw {
    use std::{fs::File, io::Write, mem::ManuallyDrop, os::fd::FromRawFd, process::exit};

    /// The number under which this program has the output.
    pub type Output = i32;

    #[link(wasm_import_module = "wasix_32v1")]
    extern "C" {
        fn fd_dup(from: i32, to: *mut i32) -> i32;
    }

    pub fn output() -> Output {
        let mut own = -1;
        // SAFETY: the engine writes one number to the place that is named, which lives until the call is over.
        assert_eq!(unsafe { fd_dup(1, &raw mut own) }, 0, "the output has no second number");
        own
    }

    pub fn write(output: Output, how: &str) -> std::io::Result<()> {
        // SAFETY: the number is open until the program ends, and this value never closes it.
        let mut out = ManuallyDrop::new(unsafe { File::from_raw_fd(output) });
        let mut frame = |length: u32, body: &[u8]| out.write_all(&[&b"A"[..], &length.to_be_bytes(), body].concat());
        match how {
            // The library writes the second one.
            "two" => frame(14, br#"{"first":true}"#),
            "list" => frame(3, b"[1]"),
            "large" => frame(u32::MAX, b"{}"),
            "half" => {
                frame(100, b"{\"a")?;
                exit(0)
            }
            _ => out.write_all(b"Warning: this is no frame\n"),
        }
    }
}

/// On another system than the sandbox there is nobody to deceive.
#[cfg(not(target_os = "wasi"))]
mod raw {
    pub type Output = ();

    pub fn output() -> Output {}

    pub fn write((): Output, how: &str) -> std::io::Result<()> {
        Err(std::io::Error::other(format!("{how} is for the sandbox")))
    }
}

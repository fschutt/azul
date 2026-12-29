//! A program that speaks the frames, for the tests of the pool: the test program runs itself with the test `fake_functions_entry`, which is
//! then the program. What a function does is in its input: `{"do": "echo"}`.

use std::{
    collections::BTreeSet,
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

use serde_json::{json, Value};

use super::{
    frame::{self, Kind},
    set::{Code, Function, FunctionSet, Runtime},
};

/// What a function of a site would leave behind: a value that lives as long as the program.
static LEFT_BEHIND: AtomicU64 = AtomicU64::new(0);

/// The words that start the program.
pub fn command() -> Vec<String> {
    vec![std::env::current_exe().unwrap().display().to_string(), "fake_functions_entry".to_string(), "--nocapture".to_string(), "--test-threads".to_string(), "1".to_string()]
}

pub fn function(name: &str) -> Function {
    Function { name: name.to_string(), code: Code::Function(name.replace('.', "_")), hook: false, reach: Vec::new(), time_ms: 5_000, memory_bytes: 64 << 20, output_bytes: 64 * 1024, env: Vec::new() }
}

/// Whose program has the functions. A test that is about the calls runs for both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Tools,
    TheSite,
}

pub static BOTH: [Of; 2] = [Of::Tools, Of::TheSite];

/// The functions `test.run` and `test.hook` of a version.
pub fn set_of(of: Of, site: &str, version: u64, tree: &Path) -> FunctionSet {
    match of {
        Of::Tools => set(site, version, tree),
        Of::TheSite => set_of_the_site(site, version, tree),
    }
}

/// The same functions in a program that the site brings, each with a secret of its own.
fn set_of_the_site(site: &str, version: u64, tree: &Path) -> FunctionSet {
    let module = format!("_azl/server/v{version}.wasm");
    let words: Vec<String> = command().iter().map(|word| format!("'{word}'")).collect();
    std::fs::create_dir_all(tree.join("_azl/server")).unwrap();
    std::fs::write(tree.join(&module), format!("export AZL_FAKE_FUNCTIONS=1 VERSION=v{version}\nexec {}\n", words.join(" "))).unwrap();
    let mut set = set(site, version, tree);
    set.runtime = Runtime::OfTheSite { module, called: "server/own.wasm".to_string() };
    set.env = Vec::new();
    set.secrets.push(("HOOK_KEY".to_string(), "sk-hook-9876543210".to_string()));
    for (function, key) in set.functions.iter_mut().zip(["PAY_KEY", "HOOK_KEY"]) {
        function.code = Code::Module(function.name.replace('.', "_"));
        function.env = vec![(key.to_string(), format!("${{secret:{key}}}"))];
    }
    set
}

/// The functions `test.run` and `test.hook` of a version.
pub fn set(site: &str, version: u64, tree: &Path) -> FunctionSet {
    let mut hook = function("test.hook");
    hook.hook = true;
    FunctionSet {
        site: site.to_string(),
        version,
        tree: tree.to_path_buf(),
        guest: "/app".to_string(),
        runtime: Runtime::FromTools { sha256: format!("sha256-{}", "0".repeat(64)), program: "php".to_string(), command: command() },
        env: vec![("AZL_FAKE_FUNCTIONS".to_string(), "1".to_string()), ("VERSION".to_string(), format!("v{version}"))],
        secrets: vec![("PAY_KEY".to_string(), "sk-test-0123456789".to_string())],
        relay: None,
        reach_socket: None,
        functions: vec![function("test.run"), hook],
        live: true,
    }
}

fn note(input: &Value) {
    if let Some(path) = input.get("note").and_then(Value::as_str) {
        let mut file = std::fs::File::options().create(true).append(true).open(path).unwrap();
        writeln!(file, "{}", std::process::id()).unwrap();
    }
}

/// Not a test: the program of the sandboxes. Without its variable it does nothing.
#[test]
fn fake_functions_entry() {
    if std::env::var("AZL_FAKE_FUNCTIONS").is_err() {
        return;
    }
    let (mut from, mut to) = (std::io::stdin().lock(), std::io::stdout());
    let init: Value = serde_json::from_slice(&frame::read(&mut from, 1 << 20).unwrap().body).unwrap();
    if let Ok(path) = std::env::var("BROKEN_WHILE") {
        if Path::new(&path).exists() {
            println!("the site has an error in its code");
            std::process::exit(9);
        }
    }
    if let Some(ms) = std::env::var("START_MS").ok().and_then(|text| text.parse().ok()) {
        thread::sleep(Duration::from_millis(ms));
    }
    to.write_all(frame::MAGIC).unwrap();
    frame::write(&mut to, Kind::Ready, b"").unwrap();
    let Ok(call) = frame::read(&mut from, 1 << 20) else { std::process::exit(0) };
    let call: Value = serde_json::from_slice(&call.body).unwrap();
    let input = &call["input"];
    note(input);
    // PHP has its secrets from its start, a program of the site gets the ones of the function with the call.
    let secret = || init.pointer("/secrets/PAY_KEY").or_else(|| call.pointer("/env/PAY_KEY")).and_then(Value::as_str).unwrap();
    let names = || call["env"].as_object().map(|env| env.keys().cloned().collect::<BTreeSet<_>>());
    let mut answer = |value: Value| frame::write(&mut to, Kind::Answer, value.to_string().as_bytes()).unwrap();
    if call.get("hook").is_some() {
        let body = frame::read(&mut from, 1 << 20).unwrap();
        assert_eq!(body.kind, Kind::Body);
        answer(json!({ "status": 202, "type": call["hook"]["headers"]["x-signature"], "names": names() }));
        frame::write(&mut std::io::stdout(), Kind::Body, &body.body).unwrap();
        std::process::exit(0);
    }
    match input["do"].as_str().unwrap_or("") {
        "echo" => answer(json!({ "input": input, "identity": call["identity"], "pid": std::process::id(), "version": std::env::var("VERSION").unwrap(), "secret_is": secret().len() })),
        "variables" => {
            let has_secrets = [init.to_string(), format!("{:?}", std::env::vars().collect::<Vec<_>>())].map(|text| text.contains("sk-"));
            answer(json!({ "names": names(), "first_frame": init.as_object().unwrap().keys().collect::<BTreeSet<_>>(), "has_secrets": has_secrets }));
        }
        "leave" => {
            LEFT_BEHIND.store(input["value"].as_u64().unwrap(), Ordering::SeqCst);
            answer(json!({ "pid": std::process::id() }));
        }
        "seen" => answer(json!({ "seen": LEFT_BEHIND.load(Ordering::SeqCst), "pid": std::process::id() })),
        "slow" => {
            thread::sleep(Duration::from_millis(input["ms"].as_u64().unwrap()));
            answer(json!({ "pid": std::process::id() }));
        }
        "hang" => loop {
            std::hint::spin_loop();
        },
        "die" => std::process::exit(4),
        "eat" => {
            let mut held = Vec::new();
            loop {
                held.push(vec![1u8; 1 << 20]);
                thread::sleep(Duration::from_millis(1));
            }
        }
        "print" => {
            to.write_all(b"Warning: the key is sk-test-0123456789\n").unwrap();
            to.flush().unwrap();
            thread::sleep(Duration::from_secs(5));
        }
        "tell the secret" => answer(json!({ "text": format!("Bearer {}", secret()) })),
        "too much" => answer(json!({ "text": "x".repeat(100_000) })),
        "no" => frame::write(&mut to, Kind::No, br#"{"message":"The cart is empty."}"#).unwrap(),
        "error" => frame::write(&mut to, Kind::Error, br#"{"message":"Error: key sk-test-0123456789 refused","where":"/app/pay.php:7"}"#).unwrap(),
        "after" => {
            answer(json!({}));
            thread::sleep(Duration::from_millis(100));
            note(&json!({ "note": input["after"] }));
        }
        _ => answer(json!({})),
    }
    // Ends like a program: what stands behind the answer is no part of it.
    let mut rest = Vec::new();
    let _ = from.take(1).read_to_end(&mut rest);
    std::process::exit(0);
}

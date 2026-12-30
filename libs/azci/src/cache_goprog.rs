//! `azci cache go-prog`: the cache program of the go command (GOCACHEPROG, Go 1.24 and later).
//!
//! The go command starts this program once for a build and talks to it in JSON lines: a request of `get` asks for the output of an action
//! (a hash that go makes of the package, the compiler, the flags and every source), a request of `put` hands over an output with its bytes
//! (a line of base64 follows the request), `close` ends it. The program keeps every output in `<cache folder>/go/out/<output id>` and the
//! action that made it in `go/act/<action id>`, so a second build finds them. A package whose compile took at least `--min-ms`
//! milliseconds (from its `get` that missed to its `put`) and whose archive is free of the names of this machine is also kept as an entry of the
//! ecosystem `go`, which `azci cache store` shares and the pool serves to other machines. Outputs that come from the pool are checked
//! by sampling: one hit of `AZCI_CACHE_VERIFY` is answered as a miss, go compiles the package, and the program compares the output id
//! it gets with the one of the entry.
//!
//! What stays on this machine is decided by [`Guard`]: the module of the build (its `module` line and its `replace` targets), the
//! patterns of GOPRIVATE and its relatives, this folder, the home folder and the module cache are looked for in the archive.

use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use azul_crypto::hash::HashRole;
use serde_json::{json, Map, Value};

use crate::{
    cache::{self, CacheStore, ChainStore, Entry, Mark, Meta, Output, Producer},
    cache_meta,
    rustc_cache::{self, Config},
};

/// How an archive of a package begins.
const ARCHIVE_MAGIC: &[u8] = b"!<arch>\n";
/// The most bytes of one output that are taken in.
const MOST_BODY_BYTES: u64 = cache::MOST_BLOB_BYTES;
/// The shortest text that is looked for in an archive (a shorter one would be found in every archive).
const SHORTEST_FORBIDDEN: usize = 3;
/// Levels above the working folder that are searched for go.mod.
const MOST_LEVELS: usize = 32;

/// What go asks and gets, one line each.
pub struct Prog<'a> {
    config: &'a Config,
    chain: ChainStore,
    /// `<cache folder>/go`.
    dir: PathBuf,
    min_ms: u64,
    guard: Guard,
    /// The actions that missed and wait for their `put`, with the time of the miss.
    started: HashMap<String, Instant>,
    /// The hits that were answered as a miss to check them: the action, with the key of its entry and the output id the entry names.
    checks: HashMap<String, Check>,
}

struct Check {
    key: String,
    output: String,
}

/// What keeps an archive on this machine.
#[derive(Debug, Clone, Default)]
pub struct Guard {
    /// Why this build stays on this machine (a missing go.mod, a vendor folder, a workspace, a pattern that covers everything).
    off: Option<String>,
    /// Text that no shared archive holds, with what it is.
    forbidden: Vec<(String, Vec<u8>)>,
}

impl Guard {
    /// The guard of a build that runs in `cwd`; `get` reads the environment.
    pub fn from_env(cwd: &Path, get: &dyn Fn(&str) -> Option<String>, secrets: &[String]) -> Guard {
        let mut guard = Guard::default();
        let Some(root) = find_up(cwd, "go.mod") else {
            guard.off = Some("no go.mod in the working folder or above it".to_string());
            return guard;
        };
        if root.join("vendor").exists() {
            guard.off = Some("the module has a vendor folder".to_string());
        }
        if find_up(cwd, "go.work").is_some() {
            guard.off = Some("the build is in a workspace".to_string());
        }
        if get("GOFLAGS").is_some_and(|flags| flags.contains("-mod=vendor") || flags.contains("-modfile")) {
            guard.off = Some("GOFLAGS names the vendor folder or another go.mod".to_string());
        }
        let (module, replaced) = fs::read_to_string(root.join("go.mod")).map(|text| parse_go_mod(&text)).unwrap_or_default();
        match module {
            Some(module) => guard.add("the module path of the build", &module),
            None => guard.off = Some("go.mod names no module".to_string()),
        }
        for target in &replaced {
            guard.add("a replace target of go.mod", target);
        }
        for name in ["GOPRIVATE", "GONOPROXY", "GONOSUMDB", "GONOSUMCHECK"] {
            for pattern in get(name).unwrap_or_default().split(',').map(str::trim).filter(|p| !p.is_empty()) {
                let literal = pattern.split(['*', '?', '[']).next().unwrap_or("").trim_end_matches('/');
                if literal.len() < SHORTEST_FORBIDDEN {
                    guard.off = Some(format!("{name} has a pattern that covers every module"));
                } else {
                    guard.add(&format!("a pattern of {name}"), literal);
                }
            }
        }
        guard.add("the working folder", &cwd.display().to_string());
        for name in ["HOME", "USERPROFILE", "GOMODCACHE"] {
            if let Some(value) = get(name) {
                guard.add(name, &value);
            }
        }
        if let Some(value) = get("GOPATH") {
            for part in std::env::split_paths(&value) {
                guard.add("GOPATH", &part.display().to_string());
            }
        }
        for secret in secrets {
            guard.forbidden.push(("the value of a secret variable".to_string(), secret.as_bytes().to_vec()));
        }
        guard
    }

    fn add(&mut self, what: &str, text: &str) {
        let text = text.trim();
        if text.len() >= SHORTEST_FORBIDDEN && text != "/" {
            self.forbidden.push((what.to_string(), text.as_bytes().to_vec()));
        }
    }

    /// Whether the archive may be shared; the answer when it may not says why, and repeats the kind of the text that was found.
    pub fn allows(&self, body: &[u8]) -> Result<(), String> {
        if let Some(why) = &self.off {
            return Err(why.clone());
        }
        if !body.starts_with(ARCHIVE_MAGIC) {
            return Err("the output is no package archive".to_string());
        }
        for (what, text) in &self.forbidden {
            if rustc_cache::contains_bytes(body, text) {
                return Err(format!("the archive holds {what}"));
            }
        }
        Ok(())
    }
}

/// The folder at or above `start` that holds a file called `name`.
fn find_up(start: &Path, name: &str) -> Option<PathBuf> {
    let mut at = Some(start);
    for _ in 0..MOST_LEVELS {
        let dir = at?;
        if dir.join(name).is_file() {
            return Some(dir.to_path_buf());
        }
        at = dir.parent();
    }
    None
}

/// The module path of a go.mod and the targets of its `replace` lines.
fn parse_go_mod(text: &str) -> (Option<String>, Vec<String>) {
    let unquoted = |t: &str| t.trim().trim_matches(|c| c == '"' || c == '`').to_string();
    let mut module = None;
    let mut replaced = Vec::new();
    let mut in_block = false;
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if in_block {
            if line == ")" {
                in_block = false;
            } else if let Some((_, target)) = line.split_once("=>") {
                replaced.extend(target.split_whitespace().next().map(unquoted));
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("module ") {
            module = Some(unquoted(rest));
        } else if line.starts_with("replace") && line.ends_with('(') {
            in_block = true;
        } else if let Some(rest) = line.strip_prefix("replace ") {
            if let Some((_, target)) = rest.split_once("=>") {
                replaced.extend(target.split_whitespace().next().map(unquoted));
            }
        }
    }
    (module, replaced)
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding, the form of a byte string in the JSON that go writes.
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(BASE64[(n >> 18) as usize & 63] as char);
        out.push(BASE64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { BASE64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { BASE64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut have) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = BASE64.iter().position(|&b| b == byte)? as u32;
        bits = (bits << 6) | value;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    Some(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len() / 2).map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

/// An output id is the SHA-256 of the output as go made it: 64 hex digits.
fn valid_output(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The text a key is made of: the kind of the action, the action id and the scope. The compiler, the flags and the sources are inside the
/// action id that go made.
fn key_text(action: &str, scope: &str) -> String {
    format!("azci-action 1 go\naction {action}\nscope {scope}\n")
}

fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::fsio::write_whole(path, data).map_err(io::Error::other)
}

/// One line of the answer, with its id.
fn answer(id: u64, mut fields: Map<String, Value>) -> String {
    fields.insert("ID".to_string(), json!(id));
    Value::Object(fields).to_string()
}

fn fields(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
}

impl<'a> Prog<'a> {
    pub fn new(config: &'a Config, chain: ChainStore, min_ms: u64, guard: Guard) -> Prog<'a> {
        Prog { config, chain, dir: config.dir.join("go"), min_ms, guard, started: HashMap::new(), checks: HashMap::new() }
    }

    fn out_path(&self, output: &str) -> PathBuf {
        self.dir.join("out").join(output)
    }

    fn act_path(&self, action: &str) -> PathBuf {
        self.dir.join("act").join(action)
    }

    fn event(&self, event: &str, took_ms: u128, note: &str) {
        rustc_cache::log_event(self.config, event, "go", took_ms, note);
    }

    /// The output this machine holds for the action: its id and size.
    fn local_hit(&self, action: &str) -> Option<(String, u64)> {
        let text = fs::read_to_string(self.act_path(action)).ok()?;
        let (output, size) = text.trim().split_once(' ')?;
        let size: u64 = size.parse().ok()?;
        (valid_output(output) && fs::metadata(self.out_path(output)).ok()?.len() == size).then(|| (output.to_string(), size))
    }

    fn remember(&self, action: &str, output: &str, size: u64) -> io::Result<()> {
        write_atomic(&self.act_path(action), format!("{output} {size}\n").as_bytes())
    }

    /// The output of an entry of the pool or of a node, written here: the files are checked by the chain before they get here.
    fn from_entry(&mut self, action: &str) -> Option<(String, u64)> {
        let key = cache::id_of(HashRole::Id, &[key_text(action, &self.config.scope).as_bytes()]);
        let found = match self.chain.find(&key, &self.config.scope) {
            Ok(Some(found)) => found,
            Ok(None) => return None,
            Err(why) => {
                self.event("error", 0, &why);
                eprintln!("AzCI: go cache: {why} (go compiles the package)");
                return None;
            }
        };
        let (Some(output), Some(data)) = (found.entry.outputs.first(), found.blobs.first()) else { return None };
        if found.entry.bad || found.entry.outputs.len() != 1 || !valid_output(&output.name) || found.entry.ecosystem != "go" {
            return None;
        }
        if found.class == "pool" && rustc_cache::sampled(self.config, &key) {
            self.checks.insert(action.to_string(), Check { key, output: output.name.clone() });
            self.event("verify", 0, "a hit of the pool is compiled again and compared");
            return None;
        }
        let size = data.len() as u64;
        if write_atomic(&self.out_path(&output.name), data).is_err() || self.remember(action, &output.name, size).is_err() {
            return None;
        }
        self.event("hit", 0, found.class);
        Some((output.name.clone(), size))
    }

    /// Whether this local hit is one of the sampled: the entry of the action is kept here, and one hit of `AZCI_CACHE_VERIFY` is answered as a
    /// miss, so go compiles the package again and the output ids are compared (see [`Prog::verify`]).
    fn sampled_local(&mut self, action: &str) -> bool {
        if self.config.verify_every == 0 {
            return false;
        }
        let key = cache::id_of(HashRole::Id, &[key_text(action, &self.config.scope).as_bytes()]);
        let Ok(Some(entry)) = self.chain.local.entry(&key) else { return false };
        if entry.bad || entry.ecosystem != "go" || entry.outputs.len() != 1 || !rustc_cache::sampled(self.config, &key) {
            return false;
        }
        let output = entry.outputs[0].name.clone();
        self.checks.insert(action.to_string(), Check { key, output });
        self.event("verify", 0, "a hit of this machine is compiled again and compared");
        true
    }

    /// The answer to a `get`.
    fn get(&mut self, id: u64, action: &[u8]) -> String {
        let action = hex(action);
        let local = self.local_hit(&action);
        let hit = if local.is_some() && self.sampled_local(&action) { None } else { local.or_else(|| self.from_entry(&action)) };
        match hit {
            Some((output, size)) => answer(
                id,
                fields(&[
                    ("OutputID", json!(base64_encode(&unhex(&output).unwrap_or_default()))),
                    ("Size", json!(size)),
                    ("DiskPath", json!(self.out_path(&output).display().to_string())),
                ]),
            ),
            None => {
                self.started.insert(action, Instant::now());
                answer(id, fields(&[("Miss", json!(true))]))
            }
        }
    }

    /// The answer to a `put`: the output is written, and kept as an entry when it may be shared.
    fn put(&mut self, id: u64, action: &[u8], output: &[u8], body: Vec<u8>) -> String {
        let (action, output) = (hex(action), hex(output));
        if !valid_output(&output) {
            return answer(id, fields(&[("Err", json!("the output id is no SHA-256"))]));
        }
        let path = self.out_path(&output);
        let stored = (|| {
            if !fs::metadata(&path).is_ok_and(|m| m.len() == body.len() as u64) {
                write_atomic(&path, &body)?;
            }
            self.remember(&action, &output, body.len() as u64)
        })();
        if let Err(why) = stored {
            return answer(id, fields(&[("Err", json!(format!("{}: {why}", path.display())))]));
        }
        let waited = self.started.remove(&action).map(|at| at.elapsed());
        match self.checks.remove(&action) {
            Some(check) => self.verify(&check, &output),
            None => {
                if let Some(waited) = waited {
                    self.share(&action, &output, body, waited.as_millis());
                }
            }
        }
        answer(id, fields(&[("DiskPath", json!(path.display().to_string()))]))
    }

    /// A sampled hit was compiled again: the output id that go made is compared with the one of the entry.
    fn verify(&self, check: &Check, output: &str) {
        let mark = if check.output == output {
            self.event("verified", 0, "the same output id");
            Mark::Same
        } else {
            self.event("bad", 0, "another output id: the key is not used again");
            eprintln!("AzCI: go cache: a package compiled to another output than its entry of the pool; the entry is marked bad here");
            Mark::Differs
        };
        if let Err(why) = self.chain.mark(&check.key, mark) {
            self.event("error", 0, &why);
        }
    }

    /// Keeps the output as an entry of the ecosystem `go` when the compile took long enough and the archive is free of the names of this machine.
    fn share(&self, action: &str, output: &str, body: Vec<u8>, took_ms: u128) {
        if took_ms < u128::from(self.min_ms) {
            self.event("short", took_ms, "stays in the go folder only");
            return;
        }
        if let Err(why) = self.guard.allows(&body) {
            self.event("kept", took_ms, &why);
            return;
        }
        let key = cache::id_of(HashRole::Id, &[key_text(action, &self.config.scope).as_bytes()]);
        let (cores, memory, cpu) = cache_meta::machine();
        let entry = Entry {
            key: key.clone(),
            crate_name: "package".to_string(),
            version: String::new(),
            target: this_machine(),
            toolchain: String::new(),
            meta: Meta { profile: String::new(), target_cpu: String::new(), edition: String::new(), in_files: 0, in_bytes: 0, cores, memory, cpu, registry: true },
            signer: None,
            scope: self.config.scope.clone(),
            producer: Producer {
                azci: env!("CARGO_PKG_VERSION").to_string(),
                rustc: String::new(),
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                node: String::new(),
                at_s: crate::clock::now_s(),
            },
            outputs: vec![Output { name: output.to_string(), blob: cache::blob_id(&body), size: body.len() as u64 }],
            stderr: String::new(),
            compile_ms: u64::try_from(took_ms).unwrap_or(u64::MAX),
            verified: 0,
            bad: false,
            ecosystem: "go".to_string(),
            action: "compile".to_string(),
            // as for a compile of rustc: the word of the machine, never of the job
            lane: crate::mesh::settings::cache_lane_setting().unwrap_or_default(),
        };
        match self.chain.save(&key, &entry, &[body]) {
            Ok(()) => self.event("stored", took_ms, &format!("{} bytes", entry.outputs[0].size)),
            Err(why) => self.event("error", took_ms, &why),
        }
    }

    /// Talks to go until `close` or the end of the input.
    pub fn serve(&mut self, input: &mut dyn BufRead, output: &mut dyn Write) -> Result<(), String> {
        let say = |output: &mut dyn Write, line: &str| -> Result<(), String> {
            writeln!(output, "{line}").and_then(|()| output.flush()).map_err(|e| format!("go closed the pipe: {e}"))
        };
        say(output, &json!({"ID": 0, "KnownCommands": ["get", "put", "close"]}).to_string())?;
        let mut line = String::new();
        loop {
            line.clear();
            if input.read_line(&mut line).map_err(|e| format!("reading go: {e}"))? == 0 {
                return Ok(());
            }
            if line.trim().is_empty() {
                continue;
            }
            // go counts its requests from 1 and treats an answer with another id as a fault of this program, so a line that is no request is
            // said on stderr and skipped
            let request = serde_json::from_str::<Value>(&line).ok().filter(|r| r["ID"].as_u64().is_some_and(|id| id > 0));
            let Some(request) = request else {
                eprintln!("AzCI: go cache: a line that is no request of go was skipped");
                continue;
            };
            let id = request["ID"].as_u64().unwrap_or(0);
            let ids = |name: &str| request[name].as_str().and_then(base64_decode).filter(|b| !b.is_empty() && b.len() <= 64);
            let reply = match request["Command"].as_str().unwrap_or("") {
                "get" => match ids("ActionID") {
                    Some(action) => self.get(id, &action),
                    None => answer(id, fields(&[("Err", json!("get needs an ActionID"))])),
                },
                "put" => {
                    let size = request["BodySize"].as_u64().unwrap_or(0);
                    let body = self.read_body(input, size);
                    match (ids("ActionID"), ids("OutputID"), body) {
                        (Some(action), Some(out), Ok(body)) => self.put(id, &action, &out, body),
                        (_, _, Err(why)) => answer(id, fields(&[("Err", json!(why))])),
                        _ => answer(id, fields(&[("Err", json!("put needs an ActionID and an OutputID"))])),
                    }
                }
                "close" => {
                    say(output, &answer(id, Map::new()))?;
                    return Ok(());
                }
                other => answer(id, fields(&[("Err", json!(format!("the command {other:?} is not one of get, put, close")))])),
            };
            say(output, &reply)?;
        }
    }

    /// The body of a put: after the empty line that follows the request, one line, a JSON string of base64. A body over the limit is read past
    /// and refused.
    fn read_body(&self, input: &mut dyn BufRead, size: u64) -> Result<Vec<u8>, String> {
        if size == 0 {
            return Ok(Vec::new());
        }
        if size > MOST_BODY_BYTES {
            loop {
                let seen = {
                    let buffer = input.fill_buf().map_err(|e| format!("reading go: {e}"))?;
                    if buffer.is_empty() {
                        break;
                    }
                    buffer.iter().position(|&b| b == b'\n').map_or((buffer.len(), false), |at| (at + 1, true))
                };
                input.consume(seen.0);
                if seen.1 {
                    break;
                }
            }
            return Err(format!("a body of {size} bytes is over the limit of {MOST_BODY_BYTES}"));
        }
        // go writes an empty line after every request, then the body as one line
        let mut line = String::new();
        while line.trim().is_empty() {
            line.clear();
            if input.read_line(&mut line).map_err(|e| format!("reading go: {e}"))? == 0 {
                return Err("the body of the put is missing".to_string());
            }
        }
        let text: String = serde_json::from_str(line.trim()).map_err(|e| format!("the body is no JSON string: {e}"))?;
        let body = base64_decode(&text).ok_or("the body is no base64")?;
        if body.len() as u64 != size {
            return Err(format!("the body has {} bytes and BodySize says {size}", body.len()));
        }
        Ok(body)
    }
}

/// `azci cache go-prog [--dir DIR] [--min-ms N]`: go runs this with the standard input and output as its pipes.
pub fn command(args: &[String]) -> Result<u8, String> {
    let value = |name: &str| -> Result<Option<String>, String> {
        match args.iter().position(|a| a == name) {
            None => Ok(None),
            Some(at) => args.get(at + 1).cloned().map(Some).ok_or_else(|| format!("{name} needs a value")),
        }
    };
    let mut config = Config::from_env()?;
    if let Some(dir) = value("--dir")? {
        config.dir = PathBuf::from(dir);
        config.limit_bytes = cache::default_limit(&config.dir);
        if std::env::var("AZCI_CACHE_LOG").is_err() {
            config.log = config.dir.join("events.log");
        }
    }
    let min_ms = match value("--min-ms")? {
        Some(text) => text.parse::<u64>().map_err(|_| format!("--min-ms {text}: a number of milliseconds is expected"))?,
        None => config.min_compile_ms,
    };
    let chain = config.chain_for("go")?;
    let cwd = std::env::current_dir().map_err(|e| format!("no working folder: {e}"))?;
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let guard = Guard::from_env(&cwd, &get, &rustc_cache::secret_values(&config.env));
    let mut prog = Prog::new(&config, chain, min_ms, guard);
    let stdin = io::stdin();
    let stdout = io::stdout();
    prog.serve(&mut stdin.lock(), &mut stdout.lock())?;
    Ok(0)
}

/// The system and the processor of this machine, as an entry of `go` names its target.
pub fn this_machine() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(test)]
#[path = "cache_goprog_test.rs"]
mod tests;

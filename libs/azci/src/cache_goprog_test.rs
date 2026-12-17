//! The cache program of the go command, driven the way go drives it: JSON lines in, JSON lines out.

use std::io::Cursor;

use super::*;
use crate::scratch::Scratch;
use crate::cache::LocalStore;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-go-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(fs::canonicalize(&folder).unwrap())
}

fn config_in(dir: &Path, verify_every: u64) -> Config {
    Config {
        dir: dir.to_path_buf(),
        limit_bytes: 1 << 30,
        verify_every,
        min_compile_ms: 0,
        scope: "pool".to_string(),
        log: dir.join("events.log"),
        peers: Vec::new(),
        strict: false,
        env: Vec::new(),
    }
}

fn chain_in(dir: &Path) -> ChainStore {
    ChainStore::new(LocalStore::open(dir, 1 << 30).unwrap(), Vec::new(), false)
}

fn allow_all() -> Guard {
    Guard::default()
}

/// A package archive as go writes it, with a text inside.
fn archive(text: &str) -> Vec<u8> {
    let mut body = ARCHIVE_MAGIC.to_vec();
    body.extend_from_slice(format!("__.PKGDEF 0 0 0 644 {}\n{text}", text.len()).as_bytes());
    body
}

fn action(n: u8) -> Vec<u8> {
    vec![n; 32]
}

fn output(n: u8) -> Vec<u8> {
    vec![n.wrapping_add(100); 32]
}

/// Go ends every request with an empty line; the body of a put follows that line.
fn get(id: u64, action: &[u8]) -> String {
    format!("{}\n", json!({"ID": id, "Command": "get", "ActionID": base64_encode(action)}))
}

fn put(id: u64, action: &[u8], output: &[u8], body: &[u8]) -> String {
    let mut text = json!({"ID": id, "Command": "put", "ActionID": base64_encode(action), "OutputID": base64_encode(output), "BodySize": body.len()}).to_string();
    text.push_str("\n\n");
    if !body.is_empty() {
        text.push_str(&json!(base64_encode(body)).to_string());
    }
    text
}

fn close(id: u64) -> String {
    format!("{}\n", json!({"ID": id, "Command": "close"}))
}

/// One session of go: the lines it sends, the lines the program answers.
fn session(prog: &mut Prog, lines: &[String]) -> Vec<Value> {
    let mut input = Cursor::new(format!("{}\n", lines.join("\n")).into_bytes());
    let mut written = Vec::new();
    prog.serve(&mut input, &mut written).unwrap();
    String::from_utf8(written).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn events(dir: &Path) -> String {
    fs::read_to_string(dir.join("events.log")).unwrap_or_default()
}

#[test]
fn base64_and_hex_round_trip_the_bytes_go_sends() {
    for length in 0..40usize {
        let bytes: Vec<u8> = (0..length).map(|i| (i * 37 + 11) as u8).collect();
        assert_eq!(base64_decode(&base64_encode(&bytes)).unwrap(), bytes, "{length} bytes");
    }
    assert_eq!(base64_encode(b"Man"), "TWFu");
    assert_eq!(base64_encode(b"Ma"), "TWE=");
    assert!(base64_decode("***").is_none());
    assert_eq!(unhex(&hex(&[0, 15, 255])).unwrap(), [0, 15, 255]);
    assert!(unhex("abc").is_none() && unhex("zz").is_none());
}

#[test]
fn the_program_greets_misses_takes_an_output_and_gives_it_back_on_the_next_get() {
    let dir = folder("session");
    let config = config_in(&dir, 0);
    let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
    let body = archive("package one");
    let lines = session(&mut prog, &[get(1, &action(1)), put(2, &action(1), &output(1), &body), get(3, &action(1)), get(4, &action(2)), close(5)]);
    assert_eq!(lines[0], json!({"ID": 0, "KnownCommands": ["get", "put", "close"]}));
    assert_eq!(lines[1], json!({"ID": 1, "Miss": true}));
    let path = lines[2]["DiskPath"].as_str().unwrap();
    assert_eq!(lines[2]["ID"], 2);
    assert_eq!(fs::read(path).unwrap(), body, "the output is on disk where the answer says");
    assert_eq!(lines[3]["ID"], 3);
    assert_eq!(base64_decode(lines[3]["OutputID"].as_str().unwrap()).unwrap(), output(1));
    assert_eq!(lines[3]["Size"], body.len());
    assert_eq!(fs::read(lines[3]["DiskPath"].as_str().unwrap()).unwrap(), body);
    assert_eq!(lines[4], json!({"ID": 4, "Miss": true}), "another action is a miss");
    assert_eq!(lines[5], json!({"ID": 5}), "close is answered, and the program ends");
    // a second session of go finds the output of the first
    let again = session(&mut prog, &[get(1, &action(1)), close(2)]);
    assert_eq!(again[1]["Size"], body.len());
}

#[test]
fn a_put_with_a_body_that_does_not_fit_its_size_is_an_error_and_the_next_request_is_read() {
    let dir = folder("errors");
    let config = config_in(&dir, 0);
    let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
    let mut bad = put(1, &action(1), &output(1), b"abcdef");
    bad = bad.replace("\"BodySize\":6", "\"BodySize\":7");
    let lines = session(&mut prog, &[bad, "not json".to_string(), json!({"ID": 3, "Command": "delete"}).to_string(), json!({"ID": 4, "Command": "get"}).to_string(), get(5, &action(1)), close(6)]);
    assert!(lines[1]["Err"].as_str().unwrap().contains("BodySize"), "{}", lines[1]);
    assert_eq!(lines[1]["ID"], 1);
    assert!(lines[2]["Err"].as_str().unwrap().contains("delete"), "{}", lines[2]);
    assert!(lines[3]["Err"].as_str().unwrap().contains("ActionID"), "{}", lines[3]);
    assert_eq!(lines[4], json!({"ID": 5, "Miss": true}), "the refused put left no output");
    assert_eq!(lines[5], json!({"ID": 6}));
    assert_eq!(lines.len(), 6, "a line that is no request gets no answer: go takes an answer with an id it did not send as a fault");
}

#[test]
fn an_output_that_is_shared_becomes_an_entry_of_the_go_ecosystem_and_a_machine_without_the_go_folder_gets_it_from_the_entry() {
    let dir = folder("share");
    let config = config_in(&dir, 0);
    let body = archive("package shared: a public library");
    {
        let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
        session(&mut prog, &[get(1, &action(7)), put(2, &action(7), &output(7), &body), close(3)]);
    }
    let key = cache::id_of(HashRole::Id, &[key_text(&hex(&action(7)), "pool").as_bytes()]);
    let chain = chain_in(&dir);
    let entry = chain.local.entry(&key).unwrap().expect("the entry is kept");
    assert_eq!((entry.ecosystem.as_str(), entry.action.as_str(), entry.scope.as_str()), ("go", "compile", "pool"));
    assert!(entry.meta.registry, "an entry that passed the guard may leave the machine");
    assert_eq!(entry.outputs.len(), 1);
    assert_eq!(entry.outputs[0].name, hex(&output(7)));
    assert_eq!(chain.local.blob(&entry.outputs[0].blob).unwrap().unwrap(), body);
    assert!(events(&dir).contains("\tstored\tgo\t"), "{}", events(&dir));
    // the go folder of this machine is gone: the entry answers
    fs::remove_dir_all(dir.join("go")).unwrap();
    let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
    let lines = session(&mut prog, &[get(1, &action(7)), close(2)]);
    assert_eq!(lines[1]["Size"], body.len(), "{}", lines[1]);
    assert_eq!(fs::read(lines[1]["DiskPath"].as_str().unwrap()).unwrap(), body);
    assert!(events(&dir).contains("\thit\tgo\t"));
}

#[test]
fn a_package_that_names_this_machine_or_compiled_quickly_stays_in_the_go_folder() {
    let dir = folder("kept");
    let config = config_in(&dir, 0);
    let module = folder("kept-module");
    fs::write(module.join("go.mod"), "module example.com/private/app\n\ngo 1.24\n").unwrap();
    let get_env = |_: &str| -> Option<String> { None };
    let guard = Guard::from_env(&module, &get_env, &[]);
    let mut prog = Prog::new(&config, chain_in(&dir), 0, guard.clone());
    let own = archive("import example.com/private/app/util");
    let public = archive("import github.com/google/uuid");
    session(&mut prog, &[get(1, &action(1)), put(2, &action(1), &output(1), &own), get(3, &action(2)), put(4, &action(2), &output(2), &public), close(5)]);
    let chain = chain_in(&dir);
    let key = |n: u8| cache::id_of(HashRole::Id, &[key_text(&hex(&action(n)), "pool").as_bytes()]);
    assert!(chain.local.entry(&key(1)).unwrap().is_none(), "the archive that names the module of the build is not shared");
    assert!(chain.local.entry(&key(2)).unwrap().is_some(), "a public archive is");
    let log = events(&dir);
    assert!(log.contains("\tkept\tgo\t") && log.contains("the module path of the build"), "{log}");
    assert!(!log.contains("example.com/private/app"), "the log names the kind of what was found: {log}");
    // both outputs are in the go folder: go finds them on the next build
    let again = session(&mut prog, &[get(1, &action(1)), get(2, &action(2)), close(3)]);
    assert!(again[1]["Size"].is_number() && again[2]["Size"].is_number());
    // a compile shorter than --min-ms is not shared
    let dir = folder("short");
    let config = config_in(&dir, 0);
    let mut prog = Prog::new(&config, chain_in(&dir), 3_600_000, allow_all());
    session(&mut prog, &[get(1, &action(3)), put(2, &action(3), &output(3), &public), close(3)]);
    assert!(chain_in(&dir).local.entry(&cache::id_of(HashRole::Id, &[key_text(&hex(&action(3)), "pool").as_bytes()])).unwrap().is_none());
    assert!(events(&dir).contains("\tshort\tgo\t"));
    // a put that no get announced has no compile time and is kept in the go folder only
    let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
    session(&mut prog, &[put(1, &action(4), &output(4), &public), close(2)]);
    assert!(chain_in(&dir).local.entry(&cache::id_of(HashRole::Id, &[key_text(&hex(&action(4)), "pool").as_bytes()])).unwrap().is_none());
}

#[test]
fn the_guard_reads_the_module_the_replace_targets_the_private_patterns_and_the_folders_of_this_machine() {
    let module = folder("guard");
    fs::write(
        module.join("go.mod"),
        "module \"example.com/team/app\" // the app\n\ngo 1.24\n\nrequire github.com/google/uuid v1.6.0\n\nreplace github.com/old/lib => ../lib\n\nreplace (\n\tgithub.com/a/b v1.0.0 => github.com/fork/b v1.0.1\n)\n",
    )
    .unwrap();
    let sub = module.join("cmd").join("tool");
    fs::create_dir_all(&sub).unwrap();
    let env = |name: &str| match name {
        "GOPRIVATE" => Some("corp.example.net/*,*.internal".to_string()),
        "HOME" => Some("/home/somebody".to_string()),
        "GOMODCACHE" => Some("/home/somebody/go/pkg/mod".to_string()),
        _ => None,
    };
    let guard = Guard::from_env(&sub, &env, &["a-secret-value-123".to_string()]);
    assert!(guard.off.is_some(), "a pattern that starts with a wildcard covers every module: {:?}", guard.off);
    let env = |name: &str| match name {
        "GOPRIVATE" => Some("corp.example.net/*".to_string()),
        "HOME" => Some("/home/somebody".to_string()),
        "GOMODCACHE" => Some("/home/somebody/go/pkg/mod".to_string()),
        _ => None,
    };
    let guard = Guard::from_env(&sub, &env, &["a-secret-value-123".to_string()]);
    assert_eq!(guard.off, None, "go.mod is found above the working folder");
    let refused = |text: &str| guard.allows(&archive(text)).unwrap_err();
    assert!(refused("example.com/team/app/x").contains("module path"));
    assert!(refused("../lib").contains("replace target"));
    assert!(refused("github.com/fork/b").contains("replace target"));
    assert!(refused("corp.example.net/secret/pkg").contains("GOPRIVATE"));
    assert!(refused("/home/somebody/go/pkg/mod/github.com/x").contains("HOME"));
    assert!(refused(&format!("{}/main.go", sub.display())).contains("working folder"));
    assert!(refused("a-secret-value-123").contains("secret"));
    assert_eq!(guard.allows(&archive("github.com/google/uuid and the standard library")), Ok(()));
    assert!(guard.allows(b"not an archive").unwrap_err().contains("no package archive"));
}

#[test]
fn a_vendor_folder_a_workspace_or_no_go_mod_keeps_everything_on_this_machine() {
    let none = |_: &str| -> Option<String> { None };
    let bare = folder("guard-bare");
    assert!(Guard::from_env(&bare, &none, &[]).off.unwrap().contains("go.mod"));
    let vendored = folder("guard-vendor");
    fs::write(vendored.join("go.mod"), "module example.com/v\n").unwrap();
    fs::create_dir_all(vendored.join("vendor")).unwrap();
    assert!(Guard::from_env(&vendored, &none, &[]).off.unwrap().contains("vendor"));
    let work = folder("guard-work");
    fs::write(work.join("go.mod"), "module example.com/w\n").unwrap();
    fs::write(work.join("go.work"), "go 1.24\nuse .\n").unwrap();
    assert!(Guard::from_env(&work, &none, &[]).off.unwrap().contains("workspace"));
    let flags = |name: &str| (name == "GOFLAGS").then(|| "-mod=vendor".to_string());
    let plain = folder("guard-flags");
    fs::write(plain.join("go.mod"), "module example.com/f\n").unwrap();
    assert!(Guard::from_env(&plain, &flags, &[]).off.unwrap().contains("GOFLAGS"));
    assert_eq!(Guard::from_env(&plain, &none, &[]).off, None);
    assert!(Guard::from_env(&plain, &none, &[]).allows(&archive("x")).is_ok());
}

#[test]
fn a_sampled_hit_is_compiled_again_and_the_output_ids_are_compared() {
    let dir = folder("verify");
    let config = config_in(&dir, 1);
    let body = archive("package checked");
    {
        let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
        session(&mut prog, &[get(1, &action(5)), put(2, &action(5), &output(5), &body), close(3)]);
    }
    let key = cache::id_of(HashRole::Id, &[key_text(&hex(&action(5)), "pool").as_bytes()]);
    // the same output id: the entry counts one more run that gave the same files
    let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
    prog.checks.insert(hex(&action(5)), Check { key: key.clone(), output: hex(&output(5)) });
    prog.started.insert(hex(&action(5)), Instant::now());
    session(&mut prog, &[put(1, &action(5), &output(5), &body), close(2)]);
    let entry = chain_in(&dir).local.entry(&key).unwrap().unwrap();
    assert_eq!((entry.verified, entry.bad), (1, false));
    assert!(events(&dir).contains("\tverified\tgo\t"));
    // another output id: the entry is bad and is not used again
    prog.checks.insert(hex(&action(5)), Check { key: key.clone(), output: hex(&output(5)) });
    session(&mut prog, &[put(1, &action(5), &output(6), &archive("package other")), close(2)]);
    let entry = chain_in(&dir).local.entry(&key).unwrap().unwrap();
    assert!(entry.bad);
    assert!(events(&dir).contains("\tbad\tgo\t"));
    let lines = session(&mut Prog::new(&config, chain_in(&dir), 0, allow_all()), &[get(1, &action(5)), close(2)]);
    assert_eq!(lines[1]["Size"], archive("package other").len(), "the go folder holds the output of the last put: the entry is not asked");
}

#[test]
fn a_local_hit_of_a_shared_package_is_compiled_again_when_it_is_sampled() {
    let dir = folder("sampled-local");
    let body = archive("package twice");
    let key = cache::id_of(HashRole::Id, &[key_text(&hex(&action(8)), "pool").as_bytes()]);
    {
        let config = config_in(&dir, 0);
        let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
        session(&mut prog, &[get(1, &action(8)), put(2, &action(8), &output(8), &body), close(3)]);
        let lines = session(&mut prog, &[get(1, &action(8)), close(2)]);
        assert!(lines[1]["Size"].is_number(), "a build with the checks off takes the hit: {}", lines[1]);
    }
    // a build that checks every hit: the hit is a miss, go compiles the package, and the same output id counts as one more run
    let config = config_in(&dir, 1);
    let mut prog = Prog::new(&config, chain_in(&dir), 0, allow_all());
    let lines = session(&mut prog, &[get(1, &action(8)), put(2, &action(8), &output(8), &body), close(3)]);
    assert_eq!(lines[1], json!({"ID": 1, "Miss": true}));
    let entry = chain_in(&dir).local.entry(&key).unwrap().unwrap();
    assert_eq!((entry.verified, entry.bad), (1, false));
    // a package that has no entry here is a plain hit even when every hit is checked
    let other = session(&mut prog, &[put(1, &action(9), &output(9), &archive("package alone")), get(2, &action(9)), close(3)]);
    assert!(other[2]["Size"].is_number(), "{}", other[2]);
}

#[test]
fn the_text_of_a_key_names_the_kind_the_action_and_the_scope() {
    assert_eq!(key_text("ab12", "pool"), "azci-action 1 go\naction ab12\nscope pool\n");
    assert!(valid_output(&hex(&output(1))) && !valid_output("../etc") && !valid_output(&"A".repeat(64)));
    assert_eq!(parse_go_mod("module a/b\nreplace x => ./y\n").1, ["./y"]);
}

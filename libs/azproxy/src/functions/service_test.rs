use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixListener,
    sync::Mutex,
    thread,
};

use azrun::functions::doors;
use azul_storage::testing::TempDir;
use serde_json::{json, Value};

use super::*;
use crate::app_database::Need;
use crate::{fixtures::{container_with, keyset, open, HOST, PROGRAM, SITE}, runner_says::socket_for};

fn text(functions: bool) -> String {
    let list = "[[site.web.server_functions]]\nname = \"cart.count\"\ncode = \"count_cart\"\nwho = [\"anon\"]\n\
                [[site.web.server_functions]]\nname = \"pay.begin\"\ncode = \"Shop\\\\Pay::begin\"\nreach = [\"https://api.pay.test\"]\n";
    format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n[site.web.php]\nruns = \"browser\"\n{}\n\
         [run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\nsecrets = [\"PAY_SECRET\"]\n\n[run.env]\nPAY_SECRET = \"${{secret:PAY_SECRET}}\"\n\n[[run.mount]]\nguest = \"/srv/app\"\nfrom = \"tree\"\n",
        if functions { list } else { "" },
        "f2".repeat(32)
    )
}

fn version(dir: &TempDir, number: u64, functions: bool) -> Site {
    let keys = keyset();
    let files: [(&str, &[u8]); 2] = [("index.php", b"<?php echo 1;"), (set::BOOT_FILE, b"<?php")];
    let (bytes, _) = container_with(&keys, &text(functions), SITE, number, &files);
    let folder = store(dir).versions_dir().join(format!("{number}-test"));
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Site::load(&folder).unwrap()
}

fn store(dir: &TempDir) -> Store {
    Store::new(dir.path().join("r")).ensure_site(HOST).unwrap()
}

/// A runner that writes down what it is told, and knows what it was told.
#[derive(Default)]
struct Runner {
    told: Mutex<Vec<(String, Value)>>,
}

fn runner(dir: &TempDir) -> Arc<Runner> {
    std::fs::create_dir_all(dir.path().join("r")).unwrap();
    let listener = UnixListener::bind(socket_for(&dir.path().join("r"))).unwrap();
    let runner = Arc::new(Runner::default());
    let told = Arc::clone(&runner);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) <= 2 {
                    break;
                }
                if let Some(text) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = text.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            let path = first.split(' ').nth(1).unwrap_or("").to_string();
            let mut told = told.told.lock().unwrap();
            if path != "/v1/state" {
                told.push((path, serde_json::from_slice(&body).unwrap_or(Value::Null)));
            }
            let mut versions = std::collections::BTreeMap::new();
            for (path, call) in told.iter() {
                let number = call["version"].as_u64().unwrap_or(0);
                match path.as_str() {
                    "/v1/functions" => drop(versions.insert(number, json!({ "version": number, "ready": 1, "ok": 0 }))),
                    "/v1/functions/stop" => drop(versions.remove(&number)),
                    _ => {}
                }
            }
            let mut state = json!({ "server_functions": true, "functions": { "sites": {} } });
            state["functions"]["sites"][HOST] = json!({ "versions": versions.into_values().collect::<Vec<_>>() });
            let text = state.to_string();
            let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}", text.len()).as_bytes());
        }
    });
    runner
}

impl Runner {
    fn take(&self) -> Vec<(String, Value)> {
        // The calls stay, because the state is made of them; the test sees the new ones.
        self.told.lock().unwrap().clone()
    }
}

fn look(service: &mut Service, store: &Store, shared: &Shared, now: u64) -> (bool, Vec<String>) {
    let mut lines = Vec::new();
    let again = service.look(store, shared, now, &mut |line| lines.push(line.to_string()));
    (again, lines)
}

#[test]
fn a_version_with_functions_is_announced_once_with_its_secrets_and_its_door() {
    let dir = TempDir::new("fn-service");
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(version(&dir, 1, true))));
    let mut service = Service::default();
    assert_eq!(look(&mut service, &store, &shared, 1000), (false, Vec::new()));
    let told = runner.take();
    assert_eq!(told.len(), 1, "{told:?}");
    let call = &told[0].1;
    assert_eq!((&call["site"], &call["version"], &call["live"], &call["guest"]), (&json!(HOST), &json!(1), &json!(true), &json!("/srv/app")));
    assert_eq!(call["functions"][1]["class"], "Shop\\Pay");
    assert_eq!(call["functions"][1]["reach"], json!([["api.pay.test", 443]]));
    // 32 letters and digits: 190 bits, and as many bytes as the key of a cipher has.
    let secret = call["secrets"]["PAY_SECRET"].as_str().unwrap();
    assert!(secret.len() == 32 && secret.bytes().all(|byte| byte.is_ascii_alphanumeric()), "{} bytes", secret.len());
    assert!(Path::new(call["reach_socket"].as_str().unwrap()).exists());
    // The runner itself reads the announcement.
    FunctionSet::from_json(&call.to_string()).unwrap();
    assert!(shared.functions().unwrap().any());
    assert_eq!(ServiceState::load(&store.functions_state_file()).unwrap().word, Word::Ready);
    look(&mut service, &store, &shared, 1001);
    assert_eq!(runner.take().len(), 1, "nothing changed, nothing is told");
}

#[test]
fn the_functions_of_a_version_that_was_replaced_stay_for_the_open_pages_and_go_after_a_while() {
    let dir = TempDir::new("fn-service");
    let (first, second) = (version(&dir, 1, true), version(&dir, 2, true));
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(first)));
    let mut service = Service::default();
    look(&mut service, &store, &shared, 1000);
    shared.set(second);
    look(&mut service, &store, &shared, 2000);
    let told: Vec<(String, u64, bool)> = runner.take().iter().map(|(path, call)| (path.clone(), call["version"].as_u64().unwrap(), call["live"] == true)).collect();
    assert!(told.contains(&("/v1/functions".to_string(), 1, false)) && told.contains(&("/v1/functions".to_string(), 2, true)), "{told:?}");
    let functions = shared.functions().unwrap();
    let asked = |version: u64| super::super::reach::Asked { version, function: "pay.begin".to_string(), host: "api.pay.test".to_string(), port: 443 };
    assert!(functions.may_reach(&asked(1)).is_ok() && functions.may_reach(&asked(2)).is_ok());
    look(&mut service, &store, &shared, 2000 + GRACE_SECONDS + 1);
    assert_eq!(runner.take().last().unwrap().0, "/v1/functions/stop");
    assert!(functions.may_reach(&asked(1)).is_err());
}

#[test]
fn a_site_that_has_no_functions_any_more_lets_go_of_everything() {
    let dir = TempDir::new("fn-service");
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(version(&dir, 1, true))));
    let mut service = Service::default();
    look(&mut service, &store, &shared, 1000);
    shared.set(version(&dir, 2, false));
    look(&mut service, &store, &shared, 1001);
    assert!(shared.functions().is_some(), "for the pages that are open");
    let (_, lines) = look(&mut service, &store, &shared, 1001 + GRACE_SECONDS + 1);
    assert_eq!(lines, ["functions: the site has no server functions any more"]);
    assert!(shared.functions().is_none() && !store.functions_state_file().exists());
    assert_eq!(runner.take().last().unwrap().0, "/v1/functions/stop");
}

#[test]
fn a_server_without_a_runner_says_so_once_and_calls_get_an_answer() {
    let dir = TempDir::new("fn-service");
    let (store, shared) = (store(&dir), Shared::new(Some(version(&dir, 1, true))));
    let mut service = Service::default();
    let (again, lines) = look(&mut service, &store, &shared, 1000);
    assert!(again && lines.len() == 1 && lines[0].contains("azproxy install --runner"), "{lines:?}");
    assert_eq!(look(&mut service, &store, &shared, 1001).1, Vec::<String>::new());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let answer = shared.functions().unwrap().call(None, "cart.count", b"{}", &crate::relay::VisitorClaims::anonymous(), until);
    assert_eq!(answer, Err(super::super::CallError::Away));
    assert_eq!(ServiceState::load(&store.functions_state_file()).unwrap().word, Word::Failed);
}

/// Two functions of a program: one with nothing, and one with a secret and a host.
const ROWS: &str = r#"
[[site.web.server_functions]]
name = "cart.count"
code = "files/server/pay.wasm::cart_count"
who = ["anon"]
[[site.web.server_functions]]
name = "pay.begin"
code = "files/server/pay.wasm::pay_begin"
reach = ["https://api.pay.test"]
env = { PAY_KEY = "${secret:PAY_SECRET}" }
"#;

/// A site of files without `[run]` whose functions are in a program that it brings. `at` is where the package has it.
fn with_a_program(dir: &TempDir, number: u64, at: &str, rows: &str) -> Site {
    let keys = keyset();
    let files: [(&str, &[u8]); 2] = [("index.html", b"<p>hello"), (at, b"\0asm\x01\0\0\0")];
    let (bytes, _) = container_with(&keys, &crate::fixtures::authored(rows), SITE, number, &files);
    let folder = store(dir).versions_dir().join(format!("{number}-test"));
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Site::load(&folder).unwrap()
}

/// Writes a secret where `azproxy set --site HOST --secret NAME` puts it.
fn set_secret(store: &Store, name: &str, value: &str) {
    let folder = store.proxy().secrets_dir().join(HOST);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), value).unwrap();
}

/// The key of a payment company cannot be made up here: with a random one every payment would fail at the company, and the log would say that the
/// key is wrong.
#[test]
fn a_program_waits_for_a_secret_that_nobody_has_set_and_the_other_versions_go_on() {
    let dir = TempDir::new("fn-service");
    let module = "_azl/server/functions.wasm";
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(with_a_program(&dir, 1, module, ROWS))));
    let mut service = Service::default();
    let (again, lines) = look(&mut service, &store, &shared, 1000);
    let sentence = format!("functions: the secret PAY_SECRET is not set for {HOST}: azproxy set --site {HOST} --secret PAY_SECRET --network NAME");
    assert!(again && lines == [sentence.as_str()], "{lines:?}");
    assert!(runner.take().is_empty() && Secret::read(&store.proxy(), HOST, "PAY_SECRET").is_none(), "nothing is made up");
    assert_eq!(ServiceState::load(&store.functions_state_file()).unwrap().word, Word::Failed);
    // It would be looked at with all its files every few seconds, for as long as nobody sets the secret.
    let tree = shared.get().unwrap().dir().join("tree");
    assert!(!tree.exists(), "its files are laid out while it waits");

    set_secret(&store, "PAY_SECRET", "of-the-owner");
    assert_eq!(look(&mut service, &store, &shared, 1001), (false, Vec::new()));
    assert!(tree.join(module).is_file());
    assert_eq!(runner.take()[0].1["secrets"], json!({ "PAY_SECRET": "of-the-owner" }));

    // The next version asks for one more. It waits, and the version before it answers the pages that are open.
    shared.set(with_a_program(&dir, 2, module, &ROWS.replace("PAY_SECRET", "NEW_SECRET")));
    let (_, lines) = look(&mut service, &store, &shared, 2000);
    assert!(lines.len() == 1 && lines[0].contains("NEW_SECRET is not set"), "{lines:?}");
    let last: Vec<(u64, bool)> = runner.take().iter().map(|(_, call)| (call["version"].as_u64().unwrap(), call["live"] == true)).collect();
    assert_eq!(last, [(1, true), (1, false)], "version 1 is told that it is live no more, and keeps running");

    // The same for a version that is not live: the live one is ready, and the sentence stands beside it.
    shared.set(with_a_program(&dir, 3, module, ROWS));
    let (_, lines) = look(&mut service, &store, &shared, 2001);
    assert!(lines.len() == 1 && lines[0].contains("version 2 waits: the secret NEW_SECRET is not set"), "{lines:?}");
    let state = ServiceState::load(&store.functions_state_file()).unwrap();
    assert!(state.word == Word::Ready && state.note.contains("NEW_SECRET"), "{state:?}");
}

/// Version 1 stays for the pages that are open, and it cannot be announced. It stands before version 2 in the list.
#[test]
fn a_version_that_cannot_be_announced_keeps_the_live_one_from_nothing() {
    let dir = TempDir::new("fn-service");
    set_secret(&store(&dir), "PAY_SECRET", "of-the-owner");
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(with_a_program(&dir, 1, "server/pay.wasm", ROWS))));
    let mut service = Service::default();
    look(&mut service, &store, &shared, 1000);
    assert!(runner.take().is_empty());
    shared.set(with_a_program(&dir, 2, "_azl/server/functions.wasm", ROWS));
    let (again, lines) = look(&mut service, &store, &shared, 1001);
    let told: Vec<(u64, bool)> = runner.take().iter().map(|(_, call)| (call["version"].as_u64().unwrap(), call["live"] == true)).collect();
    assert_eq!(told, [(2, true)], "{lines:?}");
    assert!(again && lines.len() == 1 && lines[0].contains("version 1 waits: ") && lines[0].contains("everybody can download"), "{lines:?}");
    assert_eq!(ServiceState::load(&store.functions_state_file()).unwrap().word, Word::Ready);
}

#[test]
fn a_site_of_files_announces_the_functions_of_its_program_each_with_its_own_variables() {
    let dir = TempDir::new("fn-service");
    set_secret(&store(&dir), "PAY_SECRET", "of-the-owner");
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(with_a_program(&dir, 1, "_azl/server/functions.wasm", ROWS))));
    let mut service = Service::default();
    assert_eq!(look(&mut service, &store, &shared, 1000), (false, Vec::new()));
    let told = runner.take();
    assert_eq!(told.len(), 1, "{told:?}");
    let set = FunctionSet::from_json(&told[0].1.to_string()).unwrap();
    assert_eq!(set.runtime, Runtime::OfTheSite { module: "_azl/server/functions.wasm".to_string(), called: "server/pay.wasm".to_string() });
    // The function without `env` has none, and nothing is for all of them.
    let env: Vec<(&str, usize)> = set.functions.iter().map(|function| (function.name.as_str(), function.env.len())).collect();
    assert_eq!((env, set.env.len()), (vec![("cart.count", 0), ("pay.begin", 1)], 0));
    assert_eq!(set.secrets, [("PAY_SECRET".to_string(), "of-the-owner".to_string())]);
    assert!(shared.functions().unwrap().any());
}

#[test]
fn a_module_that_everybody_could_download_is_refused() {
    let dir = TempDir::new("fn-service");
    set_secret(&store(&dir), "PAY_SECRET", "of-the-owner");
    let (runner, store, shared) = (runner(&dir), store(&dir), Shared::new(Some(with_a_program(&dir, 1, "server/pay.wasm", ROWS))));
    let mut service = Service::default();
    let (_, lines) = look(&mut service, &store, &shared, 1000);
    assert!(lines.len() == 1 && lines[0].contains("server/pay.wasm") && lines[0].contains("everybody can download"), "{lines:?}");
    assert!(runner.take().iter().all(|(path, _)| path != "/v1/functions"), "nothing of it is started");
}

/// What the runner does with a call of the first function of the site when it asks for the database.
fn asks_for_the_database(dir: &TempDir, site: &Site) -> Result<(), doors::Word> {
    let socket = dir.path().join(format!("db-{}.sock", site.version));
    let _database = UnixListener::bind(&socket).unwrap();
    let relay = azrun::plan::RelayLink { socket, user: "app".to_string(), password: "pw".to_string(), database: "shop".to_string(), port: None, client: None };
    let set = set_of(site, HOST, true, Vec::new(), Some(relay), None).unwrap();
    let doors = doors::Open::of(&set);
    doors.for_function(&set.functions[0]).unwrap();
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let serving = thread::spawn(move || doors.serve(&ours, &|_| {}));
    let came = doors::ask(&theirs, doors::DATABASE_HOST, set::DATABASE_PORT).unwrap().map(drop);
    drop(theirs);
    serving.join().unwrap();
    came
}

#[test]
fn a_function_counts_as_one_that_uses_a_database_unless_the_runner_refuses_it_one() {
    let dir = TempDir::new("fn-need");
    let row = |more: &str| format!("\n[[site.web.server_functions]]\nname = \"cart.count\"\ncode = \"files/server/pay.wasm::cart_count\"\nwho = [\"anon\"]\n{more}");
    let module = "_azl/server/functions.wasm";
    let cases = [
        // The file says nothing about a database.
        (row(""), Need::Nothing, Err(doors::Word::Refused)),
        (row("env = { DB_HOST = \"\" }\n"), Need::NotSaid, Ok(())),
        // It gets no way to the database of the site, and nobody knows what is at the other host.
        (row("reach = [\"tcp://db.example.net:3306\"]\n"), Need::NotSaid, Err(doors::Word::Refused)),
    ];
    for (number, (text, need, at_run_time)) in (1..).zip(cases) {
        let site = with_a_program(&dir, number, module, &text);
        bridge::materialize_tree(site.dir(), env!("CARGO_PKG_VERSION"), None).unwrap();
        assert_eq!((Need::of(site.meta.as_ref().unwrap()), asks_for_the_database(&dir, &site)), (need, at_run_time), "{text}");
    }
    // The functions of PHP count as before.
    assert_eq!(Need::of(version(&dir, 9, true).meta.as_ref().unwrap()), Need::NotSaid);
}

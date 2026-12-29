//! The signed list of tools and modules: its text, its signature and its serial, the refusals of the guard, and the refresh from
//! a store that stands for the internet.

use std::cell::{Cell, RefCell};

use serde_json::{json, Value};

use super::*;
use crate::scratch::Scratch;
use crate::cache_trust::Signing;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tools-list-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn row(value: Value) -> Row {
    value.as_object().unwrap().clone()
}

fn tool_row(name: &str, digest: &str, env: Value) -> Row {
    row(json!({"name": name, "version": "1.2", "target": "wasm32-wasix", "digest": digest, "env": env}))
}

fn module_row(module: &str, cpu: &str, digest: &str) -> Row {
    row(json!({
        "module": module, "engine": "7.6.0", "patch_set": "", "compiler": "llvm-23.1.8", "settings": "opt=aggressive",
        "target": "x86_64-unknown-linux-gnu", "cpu": cpu, "digest": digest
    }))
}

const D1: &str = "sha384:aa11bb22cc33dd44";
const D2: &str = "sha384:bb22cc33dd44ee55";
const D3: &str = "sha384:cc33dd44ee55ff66";
const MODULE: &str = "sha384:0123456789abcdef";

fn list(serial: u64, issued_s: u64) -> List {
    build(
        &[tool_row("bash", D1, json!("[\"TOKEN\",\"HOST\"]")), tool_row("curl", D2, Value::Null)],
        &[module_row(MODULE, "x86-64-v3", D3), module_row(MODULE, "x86-64-v2", D1)],
        &BTreeSet::new(),
        serial,
        issued_s,
    )
    .unwrap()
}

fn signed(release: &Signing, text: &str) -> Vec<u8> {
    cache_trust::seal_pool_list(release.signing_keys(), text.as_bytes()).unwrap()
}

#[test]
fn a_list_is_written_in_order_and_read_back_line_for_line() {
    let made = list(7, 1_781_234_567);
    let text = made.text().unwrap();
    assert!(text.starts_with("azlin-tools-list 1\nnamespace azlin-tools\nserial 7\nissued 1781234567\ntool bash 1.2 wasm32-wasix sha384:aa11bb22cc33dd44 TOKEN,HOST\n"), "{text}");
    assert!(text.contains("tool curl 1.2 wasm32-wasix sha384:bb22cc33dd44ee55 -\n"), "{text}");
    assert!(text.contains("module sha384:0123456789abcdef 7.6.0 - llvm-23.1.8 opt=aggressive x86_64-unknown-linux-gnu x86-64-v3 sha384:cc33dd44ee55ff66\n"), "{text}");
    let back = parse(text.as_bytes(), 0).unwrap();
    assert_eq!((back.serial, back.issued_s), (7, 1_781_234_567));
    assert_eq!(back.tools, made.tools);
    assert_eq!(back.modules, made.modules);
    assert_eq!(back.text().unwrap(), text, "the text of a list read back is the same text");
    // the modules stand in the order of their fields: v2 before v3
    assert!(text.find("x86-64-v2").unwrap() < text.find("x86-64-v3").unwrap());
}

#[test]
fn a_field_beyond_what_a_line_carries_is_refused_when_the_list_is_made() {
    let spaced = build(&[tool_row("a b", D1, Value::Null)], &[], &BTreeSet::new(), 1, 1).unwrap_err();
    assert!(spaced.contains("tool a b 1.2 (wasm32-wasix)") && spaced.contains("character"), "{spaced}");
    let dash = build(&[tool_row("-", D1, Value::Null)], &[], &BTreeSet::new(), 1, 1).unwrap_err();
    assert!(dash.contains("single -"), "{dash}");
    assert!(build(&[], &[], &BTreeSet::new(), 0, 1).unwrap_err().contains("starts at 1"));
    let twice = build(&[tool_row("bash", D1, Value::Null), tool_row("bash", D1, Value::Null)], &[], &BTreeSet::new(), 1, 1).unwrap_err();
    assert!(twice.contains("stands twice"), "{twice}");
}

#[test]
fn a_text_that_is_damaged_is_named_where_it_is_damaged() {
    let text = list(7, 100).text().unwrap();
    let cut = |from: &str, to: &str| text.replacen(from, to, 1);
    assert!(parse(cut("serial 7", "serial x").as_bytes(), 0).unwrap_err().contains("`x` for serial"));
    assert!(parse(cut("namespace azlin-tools", "namespace other").as_bytes(), 0).unwrap_err().contains("another namespace"));
    assert!(parse(cut("tool bash", "tool  bash").as_bytes(), 0).unwrap_err().contains("odd field"));
    assert!(parse(cut("tool bash", "tool bash extra").as_bytes(), 0).unwrap_err().contains("where a tool or module line belongs"));
    assert!(parse(cut("TOKEN,HOST", "token,HOST").as_bytes(), 0).is_ok(), "a lower case word is a variable name too");
    assert!(parse(cut("TOKEN,HOST", "TO-KEN").as_bytes(), 0).unwrap_err().contains("names variables"));
    assert!(parse(text.trim_end().as_bytes(), 0).unwrap_err().contains("line end"));
    assert!(parse("azlin-tools-list 1\nnamespace azlin-tools\nserial 1\nissued 1\ntool \u{e9} 1 2 3 4\n".as_bytes(), 0).unwrap_err().contains("ASCII"));
    let long = format!("{text}tool {} 1 t d -\n", "x".repeat(MOST_FIELD + 1));
    assert!(parse(long.as_bytes(), 0).unwrap_err().contains("odd field"));
    let doubled = format!("{text}{}", text.lines().nth(4).map(|l| format!("{l}\n")).unwrap());
    assert!(parse(doubled.as_bytes(), 0).unwrap_err().contains("twice"));
    let big = vec![b'a'; MOST_LIST_BYTES + 1];
    assert!(parse(&big, 0).unwrap_err().contains("at most"));
}

#[test]
fn a_list_signed_by_the_release_key_is_read_and_a_changed_byte_is_refused() {
    let release = Signing::generate().unwrap();
    let text = list(7, 100).text().unwrap();
    let signature = signed(&release, &text);
    let read = verify(text.as_bytes(), &signature, &release.verify_keys(), 0).unwrap();
    assert_eq!(read.serial, 7);
    let mut flipped = text.clone().into_bytes();
    let at = flipped.iter().position(|b| *b == b'1').unwrap() + 40;
    flipped[at] ^= 1;
    let why = verify(&flipped, &signature, &release.verify_keys(), 0).unwrap_err();
    assert!(why.contains("signed by the release key"), "{why}");
    let other = Signing::generate().unwrap();
    let why = verify(text.as_bytes(), &signature, &other.verify_keys(), 0).unwrap_err();
    assert!(why.contains("signed by the release key"), "{why}");
    let why = verify(text.as_bytes(), b"damaged", &release.verify_keys(), 0).unwrap_err();
    assert!(why.contains("signature of the tools list is malformed"), "{why}");
}

#[test]
fn the_serial_goes_up_a_lower_one_is_refused_and_an_equal_one_is_read() {
    let release = Signing::generate().unwrap();
    let text = list(7, 100).text().unwrap();
    let signature = signed(&release, &text);
    assert!(verify(text.as_bytes(), &signature, &release.verify_keys(), 7).is_ok());
    assert!(verify(text.as_bytes(), &signature, &release.verify_keys(), 6).is_ok());
    let why = verify(text.as_bytes(), &signature, &release.verify_keys(), 8).unwrap_err();
    assert_eq!(why, "the tools list has serial 7, a lower one than the 8 seen");
}

#[test]
fn another_kind_of_text_is_refused_by_its_label_even_when_the_release_key_signed_it() {
    let release = Signing::generate().unwrap();
    let keys = release.verify_keys();
    // an install manifest of the release, as make-manifest.sh writes it
    let manifest = "azlin-install-manifest 2\nprogram azci\nversion 0.1.1\nserial 9\nnext azci --help\nfile x86_64-linux azci-x86_64-linux-x86-64-v2 ab 12 x86-64-v2\n";
    let why = verify(manifest.as_bytes(), &signed(&release, manifest), &keys, 0).unwrap_err();
    assert_eq!(why, "the first line of the tools list is `azlin-install-manifest 2`, and `azlin-tools-list 1` belongs there");
    // a pool list of the compile cache
    let (pool, pool_signature) = cache_trust::make_pool_list(release.signing_keys(), 3, 100, &[Signing::generate().unwrap().verify_keys()]).unwrap();
    let why = verify(pool.as_bytes(), &pool_signature, &keys, 0).unwrap_err();
    assert!(why.starts_with("the first line of the tools list is `azci-cache-pool-list 1 suite 3`"), "{why}");
    // and a tools list is read as a tools list only
    let text = list(7, 100).text().unwrap();
    let why = cache_trust::verify_pool_list(text.as_bytes(), &signed(&release, &text), &keys, 0).unwrap_err();
    assert!(why.contains("the first line of the pool list is `azlin-tools-list 1`"), "{why}");
    // an empty text and a text with a first line of odd bytes
    assert!(verify(b"", b"", &keys, 0).unwrap_err().contains("first line"));
    assert!(verify(b"\xff\xfe list\n", b"", &keys, 0).unwrap_err().contains("first line"));
}

fn kept_guard(name: &str, release: &Signing, made: &List, now_s: u64, days: u64) -> (PathBuf, Guard) {
    let held = folder(name);
    let cache = held.join("tools.sqlite.db");
    keep_signed(&cache, release, made).unwrap();
    let guard = Guard::kept(&cache, Ok(release.verify_keys()), now_s, days);
    (cache, guard)
}

#[test]
fn a_tool_is_taken_when_a_line_names_its_digest_and_refused_with_the_reason_else() {
    let release = Signing::generate().unwrap();
    let (_, guard) = kept_guard("tool", &release, &list(7, 100), 200, 30);
    assert!(guard.tool(&tool_row("bash", D1, Value::Null)).is_ok());
    let why = guard.tool(&tool_row("bash", D2, Value::Null)).unwrap_err();
    assert_eq!(why, "bash 1.2 (wasm32-wasix): the store row sha384:bb22cc33 differs from the signed list (serial 7): refused before the download");
    let why = guard.tool(&tool_row("sed", D2, Value::Null)).unwrap_err();
    assert_eq!(why, "sed 1.2 (wasm32-wasix): the signed list (serial 7) lacks this tool: refused before the download");
    // the variables are the ones of the line, whatever the row of the store says
    let greedy = tool_row("bash", D1, json!("[\"TOKEN\",\"HOST\",\"SECRET_KEY\"]"));
    assert_eq!(guard.variables(&greedy), Some(vec!["TOKEN".to_string(), "HOST".to_string()]));
    assert_eq!(guard.variables(&tool_row("curl", D2, json!("[\"X\"]"))), Some(Vec::new()));
}

const DAY: u64 = 86_400;

fn required(days: Option<u64>) -> Rules {
    Rules { list_days: 30, tool_days: days, require: true }
}

#[test]
fn a_machine_that_requires_a_list_takes_no_tool_without_one() {
    let release = Signing::generate().unwrap();
    // the cache folder has not kept a list yet
    let held = folder("require-absent");
    let cache = held.join("tools.sqlite.db");
    let row = tool_row("bash", D1, Value::Null);
    let loose = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, Rules { list_days: 30, tool_days: None, require: false });
    assert!(loose.tool(&row).is_ok(), "a machine that sets require_list = false takes the rows on their digests");
    let default = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, Rules::with_days(30));
    assert!(default.tool(&row).unwrap_err().contains("[tools] require_list is on and the signed list of the tool store is absent"));
    let strict = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, required(None));
    let why = strict.tool(&row).unwrap_err();
    assert_eq!(
        why,
        "bash 1.2 (wasm32-wasix): [tools] require_list is on and the signed list of the tool store is absent from this machine: refused before the download; require_list = false in ci.toml takes the rows on their own digests and gives them an empty list of variables"
    );
    // a list that another key signed fails to verify
    let held = folder("require-key");
    let cache = held.join("tools.sqlite.db");
    keep_signed(&cache, &release, &list(7, 100)).unwrap();
    let other = Signing::generate().unwrap();
    let why = Guard::kept_by(&cache, Ok(other.verify_keys()), 200, required(None)).tool(&row).unwrap_err();
    assert!(why.starts_with("bash 1.2 (wasm32-wasix): [tools] require_list is on and the kept list is refused"), "{why}");
    // the rows of signed texts still come, so that a newer list can be fetched
    let kept_sig = self::row(json!({"name": LIST_NAME, "version": "6", "target": "list.sig", "digest": D1}));
    assert!(strict.tool(&kept_sig).is_ok());
    // a store of the user's own is the user's choice
    assert!(Guard::off().tool(&row).is_ok());
}

#[test]
fn a_list_that_is_older_than_the_days_for_tools_is_no_reason_to_take_a_tool_on_a_machine_that_requires_one() {
    let release = Signing::generate().unwrap();
    let held = folder("require-old");
    let cache = held.join("tools.sqlite.db");
    keep_signed(&cache, &release, &list(7, 100)).unwrap();
    let keys = release.verify_keys();
    let listed = tool_row("bash", D1, Value::Null);
    let unlisted = tool_row("sed", D2, Value::Null);
    // the list is in date for 30 days: the tools on it pass, the others are refused as before
    let fresh = Guard::kept_by(&cache, Ok(keys.clone()), 100 + 29 * DAY, required(Some(30)));
    assert!(fresh.tool(&listed).is_ok());
    assert!(fresh.tool(&unlisted).unwrap_err().contains("lacks this tool"));
    // 31 days after the issue every tool is refused, the one on the list too
    let old = Guard::kept_by(&cache, Ok(keys.clone()), 100 + 31 * DAY, required(Some(30)));
    for row in [&listed, &unlisted] {
        let why = old.tool(row).unwrap_err();
        assert!(why.contains("[tools] require_list is on and the signed list (serial 7) was issued 31 days ago, and a list of 30 days is used for tools"), "{why}");
    }
    // with the setting off the same old list judges as before, and an empty day count lets a list of any age stand
    let loose = Guard::kept_by(&cache, Ok(keys.clone()), 100 + 31 * DAY, Rules { list_days: 30, tool_days: Some(30), require: false });
    assert!(loose.tool(&listed).is_ok());
    assert!(loose.tool(&unlisted).unwrap_err().contains("lacks this tool"));
    let unlimited = Guard::kept_by(&cache, Ok(keys), 100 + 400 * DAY, required(None));
    assert!(unlimited.tool(&listed).is_ok());
    // the modules follow their own days
    assert!(old.modules_off().is_some_and(|why| why.contains("a list of 30 days is used for modules")));
}

#[test]
fn the_rows_of_signed_texts_are_left_out_of_the_list_and_judged_by_their_own_signature() {
    let manifest = row(json!({"name": "azci-install", "version": "9", "target": "manifest", "digest": D1}));
    let manifest_sig = row(json!({"name": "azci-install", "version": "9", "target": "manifest.sig", "digest": D2}));
    let kept = row(json!({"name": LIST_NAME, "version": "6", "target": "list", "digest": D3}));
    let kept_sig = row(json!({"name": LIST_NAME, "version": "6", "target": "list.sig", "digest": D1}));
    let program = row(json!({"name": "azci", "version": "9", "target": "x86_64-linux", "digest": D2}));
    let released = row(json!({"name": "azproxy", "version": "9", "target": "server-x86_64-linux", "digest": D2}));
    let mail_server = row(json!({"name": "stalwart", "version": "9", "target": "source", "digest": D2}));
    let covered = BTreeSet::from([release_files::key(&released), release_files::key(&mail_server)]);
    let rows = [mail_server, manifest.clone(), manifest_sig, kept, kept_sig.clone(), program.clone(), released.clone(), tool_row("bash", D1, Value::Null)];
    let made = build(&rows, &[], &covered, 7, 100).unwrap();
    let names: Vec<&str> = made.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["azci", "bash"], "a file that the manifest of its release covers gets no line, the other program and the tool get one");
    let release = Signing::generate().unwrap();
    let (_, guard) = kept_guard("signed-text", &release, &made, 200, 30);
    assert!(guard.tool(&manifest).is_ok() && guard.tool(&kept_sig).is_ok());
    assert!(guard.tool(&program).is_ok());
    assert!(guard.tool(&released).is_err(), "azci takes files by the list, and azproxy has no line there");
    let odd = row(json!({"name": "azci-install", "version": "9", "target": "x86_64-linux", "digest": D2}));
    assert!(guard.tool(&odd).is_err(), "a row of a name with -install and another target is a tool like the others");
}

#[test]
fn a_module_is_placed_when_a_line_names_its_key_and_digest_and_refused_with_the_reason_else() {
    let release = Signing::generate().unwrap();
    let (_, guard) = kept_guard("module", &release, &list(7, 100), 200, 30);
    assert!(guard.module(&module_row(MODULE, "x86-64-v3", D3)).is_ok());
    let why = guard.module(&module_row(MODULE, "x86-64-v3", D2)).unwrap_err();
    assert_eq!(why, "the store row sha384:bb22cc33 is absent from the signed list (serial 7)");
    let why = guard.module(&module_row(MODULE, "x86-64-v4", D3)).unwrap_err();
    assert_eq!(why, "the signed list (serial 7) lacks a compiled module for x86_64-unknown-linux-gnu, cpu x86-64-v4");
    let other_module = module_row("sha384:feedfeed", "x86-64-v3", D3);
    assert!(guard.module(&other_module).unwrap_err().contains("lacks a compiled module"));
    assert!(guard.modules_off().is_none());
}

#[test]
fn a_list_past_the_days_of_the_setting_keeps_its_tools_and_leaves_its_modules_to_the_local_compile() {
    let release = Signing::generate().unwrap();
    let day = 86_400;
    let (_, guard) = kept_guard("stale", &release, &list(7, 1_000), 1_000 + 31 * day, 30);
    let why = guard.modules_off().unwrap();
    assert_eq!(why, "the signed list (serial 7) was issued 31 days ago, and a list of 30 days is used for modules");
    assert_eq!(guard.module(&module_row(MODULE, "x86-64-v3", D3)).unwrap_err(), why);
    assert!(guard.tool(&tool_row("bash", D1, Value::Null)).is_ok());
    let (_, fresh) = kept_guard("stale-fresh", &release, &list(7, 1_000), 1_000 + 30 * day, 30);
    assert!(fresh.modules_off().is_none());
}

#[test]
fn an_unverified_list_gives_every_module_a_local_compile_and_leaves_the_tools_to_the_opt_out() {
    let release = Signing::generate().unwrap();
    // an empty folder
    let held = folder("none");
    let cache = held.join("tools.sqlite.db");
    let guard = Guard::kept(&cache, Ok(release.verify_keys()), 200, 30);
    assert!(guard.list().is_none());
    assert_eq!(guard.modules_off().unwrap(), "the signed list of the tool store is absent from this machine");
    assert!(guard.tool(&tool_row("anything", D1, Value::Null)).is_err(), "the default needs a signed list for a tool of the store");
    let loose = || Rules { list_days: 30, tool_days: None, require: false };
    let opted_out = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, loose());
    assert!(opted_out.tool(&tool_row("anything", D1, Value::Null)).is_ok());
    // files of another key
    let other = Signing::generate().unwrap();
    keep_signed(&cache, &other, &list(7, 100)).unwrap();
    let guard = Guard::kept(&cache, Ok(release.verify_keys()), 200, 30);
    assert!(guard.modules_off().unwrap().starts_with("the kept list is refused: the tools list is"));
    assert!(Guard::kept_by(&cache, Ok(release.verify_keys()), 200, loose()).tool(&tool_row("anything", D1, Value::Null)).is_ok());
    // a build that holds another key
    let guard = Guard::kept(&cache, Err("this build holds another key".to_string()), 200, 30);
    assert!(guard.modules_off().unwrap().contains("this build holds another key"));
    // a serial file that is higher than the kept list: a replaced list of a lower serial is refused
    keep_signed(&cache, &release, &list(7, 100)).unwrap();
    fs::write(Kept::beside(&cache).serial, "9").unwrap();
    let guard = Guard::kept(&cache, Ok(release.verify_keys()), 200, 30);
    assert!(guard.modules_off().unwrap().contains("a lower one than the 9 seen"));
    assert!(Guard::off().modules_off().is_none());
}

/// What the master answers at the two addresses of the list, and how often it was asked.
struct Master {
    list: RefCell<Option<(Vec<u8>, Vec<u8>)>>,
    asked: RefCell<Vec<String>>,
    calls: Cell<u32>,
}

impl Master {
    fn with(text: &str, signature: Vec<u8>) -> Master {
        Master { list: RefCell::new(Some((text.as_bytes().to_vec(), signature))), asked: RefCell::new(Vec::new()), calls: Cell::new(0) }
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        self.calls.set(self.calls.get() + 1);
        self.asked.borrow_mut().push(url.to_string());
        match &*self.list.borrow() {
            Some((text, _)) if url.ends_with("/tools-list") => Ok(text.clone()),
            Some((_, signature)) if url.ends_with("/tools-list.sig") => Ok(signature.clone()),
            _ => Err("status 404".to_string()),
        }
    }
}

#[test]
fn the_refresh_keeps_a_list_that_verifies_and_looks_again_after_the_poll_time() {
    let release = Signing::generate().unwrap();
    let held = folder("refresh");
    let cache = held.join("tools.sqlite.db");
    let text = list(7, 100).text().unwrap();
    let master = Master::with(&text, signed(&release, &text));
    let keys = release.verify_keys();
    assert_eq!(refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, 1_000), None);
    assert_eq!(*master.asked.borrow(), ["https://tools.test/v1/tools-list", "https://tools.test/v1/tools-list.sig"]);
    let kept = Kept::beside(&cache);
    assert_eq!(fs::read_to_string(&kept.list).unwrap(), text);
    assert_eq!(fs::read_to_string(&kept.serial).unwrap(), "7");
    assert_eq!(Guard::kept(&cache, Ok(keys.clone()), 1_000, 30).list().unwrap().serial, 7);
    // inside the poll time the master is left alone
    assert_eq!(refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, 1_000 + POLL_S - 1), None);
    assert_eq!(master.calls.get(), 2);
    // after it the master is asked again, and a higher serial replaces the kept list
    let newer = list(8, 200).text().unwrap();
    *master.list.borrow_mut() = Some((newer.as_bytes().to_vec(), signed(&release, &newer)));
    assert_eq!(refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, 1_000 + POLL_S), None);
    assert_eq!(master.calls.get(), 4);
    assert_eq!(fs::read_to_string(&kept.list).unwrap(), newer);
    assert_eq!(fs::read_to_string(&kept.serial).unwrap(), "8");
}

#[test]
fn a_machine_without_a_list_asks_until_it_has_one_and_says_why_it_has_none() {
    let release = Signing::generate().unwrap();
    let held = folder("first-look");
    let cache = held.join("tools.sqlite.db");
    let text = list(7, 100).text().unwrap();
    let master = Master { list: RefCell::new(None), asked: RefCell::new(Vec::new()), calls: Cell::new(0) };
    let keys = release.verify_keys();
    let ask = |now: u64| refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, now);
    let said = ask(1_000).unwrap();
    assert!(said.starts_with("the signed list of the tools did not arrive from https://tools.test/v1: "), "{said}");
    // the store answers a second later: the list is taken at once, and not after the poll time
    *master.list.borrow_mut() = Some((text.as_bytes().to_vec(), signed(&release, &text)));
    assert_eq!(ask(1_001), None);
    assert_eq!(Guard::kept(&cache, Ok(keys.clone()), 1_001, 30).list().unwrap().serial, 7);
}

#[test]
fn an_azci_without_the_release_key_says_that_it_cannot_check_the_list() {
    let cache = folder("no-key").join("tools.sqlite.db");
    let why = Guard::kept(&cache, crate::cache_trust::release_key_from(None), 1_000, 30).modules_off().unwrap();
    assert_eq!(why, "this AzCI cannot check the signed list of the tool store (no release key in this build; the AzCI of a release has the key)");
}

#[test]
fn the_refresh_refuses_a_list_of_another_key_and_a_lower_serial_and_leaves_the_kept_files() {
    let release = Signing::generate().unwrap();
    let held = folder("refuse");
    let cache = held.join("tools.sqlite.db");
    let keys = release.verify_keys();
    let text = list(7, 100).text().unwrap();
    let good = Master::with(&text, signed(&release, &text));
    assert_eq!(refresh(&cache, "https://tools.test/v1", &|url| good.fetch(url), &keys, 1_000), None);
    let kept = Kept::beside(&cache);
    let before = fs::read(&kept.list).unwrap();
    // a list that another key signed
    let other = Signing::generate().unwrap();
    let forged = list(9, 100).text().unwrap();
    let master = Master::with(&forged, signed(&other, &forged));
    let said = refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, 1_000 + POLL_S).unwrap();
    assert!(said.starts_with("the tools list that the store sent is refused: the tools list is"), "{said}");
    assert_eq!(fs::read(&kept.list).unwrap(), before);
    assert_eq!(fs::read_to_string(&kept.serial).unwrap(), "7");
    // a list of a lower serial that the release key signed
    let lower = list(6, 100).text().unwrap();
    let master = Master::with(&lower, signed(&release, &lower));
    let said = refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, 1_000 + 2 * POLL_S).unwrap();
    assert!(said.contains("serial 6, a lower one than the 7 seen"), "{said}");
    assert_eq!(fs::read(&kept.list).unwrap(), before);
    // a master that answers 404 or fails leaves the kept files as they are and stays silent
    let empty = Master { list: RefCell::new(None), asked: RefCell::new(Vec::new()), calls: Cell::new(0) };
    assert_eq!(refresh(&cache, "https://tools.test/v1", &|url| empty.fetch(url), &keys, 1_000 + 3 * POLL_S), None);
    assert_eq!(fs::read(&kept.list).unwrap(), before);
}

#[test]
fn a_row_of_the_store_holds_no_variables_without_a_verified_list_and_a_store_of_the_user_keeps_them() {
    let release = Signing::generate().unwrap();
    let held = folder("require-variables");
    let cache = held.join("tools.sqlite.db");
    let row = tool_row("bash", D1, json!("[\"AWS_SECRET_ACCESS_KEY\"]"));
    let opted_out = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, Rules { list_days: 30, tool_days: None, require: false });
    assert!(opted_out.tool(&row).is_ok());
    assert_eq!(opted_out.variables(&row), None);
    assert!(opted_out.holds_back_row_variables(), "an unsigned row gives its tool an empty list of variables");
    assert!(!Guard::off().holds_back_row_variables(), "the store of the user is the user's choice");
    keep_signed(&cache, &release, &list(7, 100)).unwrap();
    let verified = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, required(None));
    // the signed line names the variables, the row of the store names others and the list wins
    assert_eq!(verified.variables(&row), Some(vec!["TOKEN".to_string(), "HOST".to_string()]));
}

#[test]
fn the_rules_of_a_node_require_a_list_unless_the_setting_says_false() {
    assert!(Rules::with_days(30).require);
    let mut chosen = crate::mesh::settings::Settings::default();
    assert!(Rules::of(&chosen).require);
    chosen.tools_require_list = Some(false);
    assert!(!Rules::of(&chosen).require);
    chosen.tools_require_list = Some(true);
    assert!(Rules::of(&chosen).require);
}

fn withdrawn_line(digest: &str) -> ToolLine {
    ToolLine { name: "go".to_string(), version: "1.25.8".to_string(), target: format!("{WITHDRAWN}wasm32-wasix/a-failing-test-ends-with-0"), digest: digest.to_string(), variables: Vec::new() }
}

#[test]
fn a_reader_from_before_takes_a_list_with_a_withdrawn_tool_and_refuses_a_line_of_another_kind() {
    let mut made = list(8, 100);
    made.tools.push(withdrawn_line(D3));
    let text = made.text().unwrap();
    assert!(text.contains("tool go 1.25.8 withdrawn/wasm32-wasix/a-failing-test-ends-with-0 sha384:cc33dd44ee55ff66 -\n"), "{text}");
    // the form of the lines is the one that every reader since the first list knows
    assert_eq!(parse(text.as_bytes(), 0).unwrap().tools.len(), 3);
    let own_kind = text.replace("tool go ", "withdrawn go ");
    assert!(parse(own_kind.as_bytes(), 0).unwrap_err().contains("where a tool or module line belongs"));
}

#[test]
fn a_withdrawn_tool_is_refused_with_its_reason_in_the_store_in_the_cache_and_from_another_machine() {
    let release = Signing::generate().unwrap();
    let mut made = list(8, 100);
    made.tools.push(withdrawn_line(D3));
    let (_, guard) = kept_guard("withdrawn", &release, &made, 200, 30);
    let go = row(json!({"name": "go", "version": "1.25.8", "target": "wasm32-wasix", "digest": D3}));
    assert_eq!(guard.tool(&go).unwrap_err(), "go 1.25.8 (wasm32-wasix): withdrawn by the signed list (serial 8): a failing test ends with 0");
    assert_eq!(guard.refusal(&go), guard.tool(&go).err());
    assert_eq!(guard.refusal(&tool_row("bash", D1, Value::Null)), None);
    assert_eq!(guard.handed("go", D3).unwrap_err(), "go (sha384:cc33dd44): withdrawn by the signed list (serial 8): a failing test ends with 0: this machine does not run it");
}

#[test]
fn a_tool_that_another_machine_hands_over_is_judged_by_the_list_of_this_one() {
    let release = Signing::generate().unwrap();
    // the folder stays for the guards that read the same list later
    let held = folder("handed");
    let cache = held.join("tools.sqlite.db");
    keep_signed(&cache, &release, &list(7, 100)).unwrap();
    let guard = Guard::kept(&cache, Ok(release.verify_keys()), 200, 30);
    assert!(guard.handed("bash", D1).is_ok());
    assert!(guard.handed("sed", D3).unwrap_err().contains("the signed list (serial 7) lacks this tool"));
    // the setting of the user, and a store of the user's own, take a tool on its digest
    let loose = Guard::kept_by(&cache, Ok(release.verify_keys()), 200, Rules { list_days: 30, tool_days: None, require: false });
    assert!(loose.handed("sed", D3).is_ok() && Guard::off().handed("sed", D3).is_ok());
    // no list, and a list that is too old for the setting, take none
    let empty = folder("handed-none");
    let none = Guard::kept(&empty.join("tools.sqlite.db"), Ok(release.verify_keys()), 200, 30);
    assert!(none.handed("bash", D1).unwrap_err().contains("require_list is on"));
    assert_eq!(none.refusal(&tool_row("sed", D3, Value::Null)), None, "a report without a list says what the store has");
    let old = Guard::kept_by(&cache, Ok(release.verify_keys()), 100 + 31 * DAY, required(Some(30)));
    assert!(old.handed("bash", D1).unwrap_err().contains("issued 31 days ago"));
}

#[test]
fn a_machine_without_a_fresh_look_for_seven_days_says_so() {
    let release = Signing::generate().unwrap();
    let held = folder("old-look");
    let cache = held.join("tools.sqlite.db");
    assert_eq!(old_look(&cache, 100 * DAY), None, "no list is another message");
    let text = list(7, DAY).text().unwrap();
    let master = Master::with(&text, signed(&release, &text));
    let keys = release.verify_keys();
    let ask = |now: u64| refresh(&cache, "https://tools.test/v1", &|url| master.fetch(url), &keys, now);
    assert_eq!(ask(100 * DAY), None);
    assert_eq!(old_look(&cache, 106 * DAY), None);
    // a look that brought nothing does not count as one
    *master.list.borrow_mut() = None;
    assert_eq!(ask(107 * DAY), None);
    let said = old_look(&cache, 107 * DAY).unwrap();
    assert!(said.contains("last fetched 7 days ago") && said.contains("tool_days"), "{said}");
    // a list from a version that did not write the look down counts from its issue
    fs::remove_file(Kept::beside(&cache).fresh).unwrap();
    assert!(old_look(&cache, 31 * DAY).unwrap().contains("30 days ago"));
}

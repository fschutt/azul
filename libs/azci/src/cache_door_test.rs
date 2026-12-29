//! What another machine offers, and what of it gets into the folder of this one. The machine `box` stands for one that somebody took over: its folder
//! is filled past the door, with whatever its new owner likes.

use std::fs;

use super::{super::*, *};
use crate::{
    cache_trust::{sign_entry, Pool, Signing},
    scratch::Scratch,
};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn key_of(text: &str) -> String {
    id_of(HashRole::Id, &[text.as_bytes()])
}

fn entry_of(crate_name: &str, data: &[u8]) -> Entry {
    Entry {
        key: key_of(crate_name),
        crate_name: crate_name.to_string(),
        version: "1.0.0".to_string(),
        target: "x86_64-unknown-linux-gnu".to_string(),
        toolchain: String::new(),
        meta: Meta::default(),
        signer: None,
        scope: POOL_SCOPE.to_string(),
        producer: Producer { azci: "test".to_string(), rustc: "rustc 1.100.1".to_string(), os: "linux".to_string(), arch: "x86_64".to_string(), node: String::new(), at_s: 7 },
        outputs: vec![Output { name: format!("lib{crate_name}.rlib"), blob: blob_id(data), size: data.len() as u64 }],
        stderr: String::new(),
        compile_ms: 1500,
        verified: 0,
        bad: false,
        ecosystem: RUST.to_string(),
        action: String::new(),
        lane: String::new(),
    }
}

/// The other machine: its folder, and the requests that ssh would carry.
struct Near {
    store: LocalStore,
    trust: Trust,
}

impl Transport for Near {
    fn name(&self) -> String {
        "node box".to_string()
    }

    fn call(&self, op: &str, args: &[String], input: &[u8]) -> Result<Vec<u8>, String> {
        serve(&self.store, &self.trust, op, args, input)
    }
}

fn open(dir: &Path) -> LocalStore {
    LocalStore::open(dir, 1 << 30).unwrap()
}

/// The folder of `box` with the given entries in it, each under the key beside it.
fn filled(dir: &Path, entries: &[(&str, &Entry)], data: &[u8]) {
    let store = open(dir);
    store.put_blob(&blob_id(data), data).unwrap();
    for (key, entry) in entries {
        store.put_entry(key, entry).unwrap();
    }
}

fn near(dir: &Path, trust: Trust) -> RemoteStore {
    RemoteStore::new(Box::new(Near { store: open(dir), trust }))
}

fn pool_of(signing: &Signing) -> Trust {
    Trust::new(1, None, Ok(Pool::new(1, 100, &[signing.verify_keys()])))
}

fn is_empty(store: &LocalStore) -> bool {
    store.keys().is_empty() && store.usage().blobs == 0
}

/// The three offers of a machine that was taken over, and the check that names each.
fn offers(ours: &Signing, theirs: &Signing, changed: &[u8]) -> Vec<(&'static str, String, Entry, &'static str)> {
    let entry = entry_of("serde", changed);
    let (serde, log) = (key_of("serde"), key_of("log"));
    vec![
        ("no signature", serde.clone(), entry.clone(), "check signature, key none"),
        ("a key that the pool list lacks", serde.clone(), sign_entry(theirs, &serde, &entry).unwrap(), "check signer"),
        // a good entry of `serde`, kept under the key of `log`
        ("the entry of another crate", log, sign_entry(ours, &serde, &entry).unwrap(), "check key"),
    ]
}

#[test]
fn a_sync_with_a_machine_that_was_taken_over_brings_none_of_its_changed_libraries() {
    let (ours, theirs) = (Signing::generate().unwrap(), Signing::generate().unwrap());
    let changed = b"a library with a line more";
    for (at, (what, key, entry, check)) in offers(&ours, &theirs, changed).into_iter().enumerate() {
        let (there, here) = (folder(&format!("sync-there-{at}")), folder(&format!("sync-here-{at}")));
        filled(&there, &[(&key, &entry)], changed);
        let node = near(&there, Trust::default());
        let keys = node.keys().unwrap();
        assert_eq!(keys, vec![key.clone()], "{what}: the machine offers it");
        let local = open(&here);
        let copied = pull_missing(&node, &keys, &local, &pool_of(&ours), POOL_SCOPE).unwrap();
        assert_eq!((copied.moved, copied.refused.len()), (0, 1), "{what}");
        let (refused, why) = &copied.refused[0];
        assert!(*refused == key && why.contains("entry refused") && why.contains(check), "{what}: {why}");
        assert!(is_empty(&local), "{what}: a file was written");
    }
}

#[test]
fn an_entry_that_a_machine_sends_here_passes_the_same_check() {
    let (ours, theirs) = (Signing::generate().unwrap(), Signing::generate().unwrap());
    let changed = b"a library with a line more";
    for (at, (what, key, entry, check)) in offers(&ours, &theirs, changed).into_iter().enumerate() {
        let here = folder(&format!("sent-here-{at}"));
        let (local, trust) = (open(&here), pool_of(&ours));
        serve(&local, &trust, "put-blob", &[blob_id(changed)], changed).unwrap();
        let answer = serve(&local, &trust, "put-entry", &[key.clone()], entry.to_json().as_bytes()).unwrap();
        let text = String::from_utf8(answer).unwrap();
        assert!(text.starts_with('R') && text.contains(check), "{what}: {text}");
        assert!(local.keys().is_empty(), "{what}: the entry was written");
    }
}

#[test]
fn a_push_says_what_the_other_machine_refused() {
    let (ours, theirs) = (Signing::generate().unwrap(), Signing::generate().unwrap());
    let (here, there) = (folder("push-here"), folder("push-there"));
    let data = b"made here";
    let (known, unknown) = (key_of("serde"), key_of("log"));
    let signed = sign_entry(&ours, &known, &entry_of("serde", data)).unwrap();
    let foreign = sign_entry(&theirs, &unknown, &entry_of("log", data)).unwrap();
    filled(&here, &[(&known, &signed), (&unknown, &foreign)], data);
    let local = open(&here);
    let copied = push_missing(&local, &local.keys(), &near(&there, pool_of(&ours)), POOL_SCOPE).unwrap();
    assert_eq!((copied.moved, copied.refused.len()), (1, 1));
    assert!(copied.refused[0].0 == unknown && copied.refused[0].1.contains("check signer"), "{:?}", copied.refused);
    assert_eq!(open(&there).keys(), vec![known]);
}

#[test]
fn an_entry_that_the_pool_list_vouches_for_is_copied_once() {
    let ours = Signing::generate().unwrap();
    let (there, here) = (folder("good-there"), folder("good-here"));
    let (key, data) = (key_of("serde"), b"the library");
    let entry = sign_entry(&ours, &key, &entry_of("serde", data)).unwrap();
    filled(&there, &[(&key, &entry)], data);
    let (node, local) = (near(&there, Trust::default()), open(&here));
    let copied = pull_missing(&node, &[key.clone()], &local, &pool_of(&ours), POOL_SCOPE).unwrap();
    assert_eq!(copied, Copied { moved: 1, refused: Vec::new() });
    assert_eq!(local.find(&key, POOL_SCOPE).unwrap().unwrap().blobs, vec![data.to_vec()]);
    assert_eq!(pull_missing(&node, &[key], &local, &pool_of(&ours), POOL_SCOPE).unwrap().moved, 0);
}

#[test]
fn without_a_pool_list_a_machine_counts_only_when_its_owner_says_so() {
    let (there, here) = (folder("owner-there"), folder("owner-here"));
    let (key, moved_key, data) = (key_of("serde"), key_of("log"), b"the library");
    let entry = entry_of("serde", data);
    // the second one is the entry of `serde` under the key of `log`
    filled(&there, &[(&key, &entry), (&moved_key, &entry)], data);
    let (node, local) = (near(&there, Trust::default()), open(&here));
    let keys = [key.clone(), moved_key.clone()];
    let why = pull_missing(&node, &keys, &local, &Trust::default(), POOL_SCOPE).unwrap_err();
    assert!(why.contains("node box") && why.contains("no pool list is set up"), "{why}");
    assert!(is_empty(&local));
    let copied = pull_missing(&node, &keys, &local, &Trust::default().with_peer_trust(true), POOL_SCOPE).unwrap();
    assert_eq!((copied.moved, copied.refused.len()), (1, 1));
    assert!(copied.refused[0].0 == moved_key && copied.refused[0].1.contains("check key"), "{:?}", copied.refused);
    assert_eq!(local.keys(), vec![key]);
}

#[test]
fn a_copy_stops_after_a_number_of_refused_entries() {
    let (there, here) = (folder("many-there"), folder("many-here"));
    let data = b"the library";
    let entries: Vec<Entry> = (0..MOST_REFUSED + 5).map(|n| entry_of(&format!("c{n}"), data)).collect();
    let named: Vec<(&str, &Entry)> = entries.iter().map(|entry| (entry.key.as_str(), entry)).collect();
    filled(&there, &named, data);
    let node = near(&there, Trust::default());
    let copied = pull_missing(&node, &node.keys().unwrap(), &open(&here), &pool_of(&Signing::generate().unwrap()), POOL_SCOPE).unwrap();
    assert_eq!((copied.moved, copied.refused.len()), (0, MOST_REFUSED));
}

#[test]
fn the_rule_follows_the_place_the_pool_list_and_the_word_of_the_owner() {
    let set = || pool_of(&Signing::generate().unwrap());
    let rules = |trust: &Trust| [Place::Here, Place::Machine, Place::Internet].map(|place| trust.rule_for(place));
    assert_eq!(rules(&Trust::default()), [Rule::Files, Rule::Pool, Rule::Pool]);
    assert_eq!(rules(&Trust::default().with_peer_trust(true)), [Rule::Files, Rule::Files, Rule::Pool]);
    assert_eq!(rules(&set().with_peer_trust(true)), [Rule::Files, Rule::Pool, Rule::Pool], "a pool list goes before the word of the owner");
}

#[test]
fn what_this_machine_made_has_to_be_what_its_entry_names() {
    let entry = entry_of("serde", b"the library");
    assert!(made_here(entry.clone(), &[b"the library".to_vec()]).is_ok());
    assert!(made_here(entry.clone(), &[b"another".to_vec()]).unwrap_err().contains("is not the blob"));
    assert!(made_here(entry.clone(), &[]).unwrap_err().contains("names 1 files and 0 are given"));
    assert!(made_here(Entry { key: "../x".to_string(), ..entry }, &[b"the library".to_vec()]).unwrap_err().contains("is not a key"));
}

#[test]
fn the_folders_that_an_earlier_azci_filled_without_a_check_are_removed() {
    let dir = folder("earlier");
    let old = dir.join(format!("v{FORMAT}"));
    for name in UNCHECKED {
        fs::create_dir_all(old.join(name).join("ab")).unwrap();
        fs::write(old.join(name).join("ab/file"), "from another machine").unwrap();
    }
    fs::create_dir_all(old.join("meta")).unwrap();
    let store = open(&dir);
    assert!(is_empty(&store));
    assert!(UNCHECKED.iter().all(|name| !old.join(name).exists()));
    assert!(old.join("meta").is_dir(), "the measurements stay");
}

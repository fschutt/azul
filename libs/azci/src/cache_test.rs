//! The store of the compile cache: ids, entries, the folder with its limit, the requests a peer
//! answers, and the chain of this machine and its peers (with a peer in the same process).

use std::{fs, path::PathBuf};

use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-cache-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn producer() -> Producer {
    Producer {
        azci: "test".to_string(),
        rustc: "rustc 1.80.0".to_string(),
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        node: "local".to_string(),
        at_s: 1,
    }
}

#[cfg(unix)]
#[test]
fn the_folders_and_files_of_the_local_cache_are_private_when_the_umask_is_002() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("private");
    let mode = |path: &str| fs::metadata(base.join(path)).unwrap().permissions().mode() & 0o7777;
    // SAFETY: umask sets the mask of this process; the old mask is put back below.
    let saved = unsafe { libc::umask(0o002) };
    let opened = LocalStore::open(&base.join("store"), 1 << 20);
    let wrote = write_whole(&base.join("up/down/file"), b"data");
    // SAFETY: as above.
    unsafe { libc::umask(saved) };
    opened.unwrap();
    wrote.unwrap();
    for path in [format!("store/v{FORMAT}"), format!("store/v{FORMAT}/{ENTRIES}"), format!("store/v{FORMAT}/{BLOBS}"), "up".to_string(), "up/down".to_string()] {
        assert_eq!(mode(&path), 0o700, "{path}");
    }
    assert_eq!(mode("up/down/file"), 0o600);
}

/// An entry with one file, and the bytes of the file.
fn entry_of(crate_name: &str, data: &[u8]) -> (Entry, Vec<Vec<u8>>) {
    let entry = Entry {
        key: key_of(crate_name),
        crate_name: crate_name.to_string(),
        version: "0.1.0".to_string(),
        target: "x86_64-unknown-linux-gnu".to_string(),
        toolchain: String::new(),
        meta: Meta::default(),
        signer: None,
        scope: "team".to_string(),
        producer: producer(),
        outputs: vec![Output { name: format!("lib{crate_name}.rlib"), blob: blob_id(data), size: data.len() as u64 }],
        stderr: "warning: unused\n".to_string(),
        compile_ms: 1200,
        verified: 0,
        bad: false,
        ecosystem: crate::cache::RUST.to_string(),
        action: String::new(),
        lane: String::new(),
    };
    (entry, vec![data.to_vec()])
}

fn key_of(text: &str) -> String {
    id_of(HashRole::Id, &[text.as_bytes()])
}

/// A peer in this process: a store and `serve`, as `__cache` is over ssh.
struct InProcess {
    store: LocalStore,
    label: &'static str,
    /// Flips a byte of every blob it sends.
    lies: bool,
    /// Answers every request with an error.
    down: bool,
}

impl Transport for InProcess {
    fn name(&self) -> String {
        self.label.to_string()
    }

    fn call(&self, op: &str, args: &[String], input: &[u8]) -> Result<Vec<u8>, String> {
        if self.down {
            return Err("connection refused".to_string());
        }
        let mut answer = serve(&self.store, &owner(), op, args, input)?;
        if self.lies && op == "get-blob" && answer.len() > 1 {
            answer[1] ^= 1;
        }
        Ok(answer)
    }
}

/// The rules of a machine whose owner believes his other machines, and has no pool list.
fn owner() -> Trust {
    Trust::default().with_peer_trust(true)
}

fn peer(dir: &Path, label: &'static str, lies: bool, down: bool) -> RemoteStore {
    RemoteStore::new(Box::new(InProcess { store: LocalStore::open(dir, 1 << 30).unwrap(), label, lies, down }))
}

#[test]
fn an_id_is_an_algorithm_number_and_hex_and_never_a_path() {
    let id = blob_id(b"hello");
    assert!(valid_id(&id), "{id}");
    let (alg, hex) = id.split_once('-').unwrap();
    assert!(alg.bytes().all(|b| b.is_ascii_digit()));
    assert!(hex.len() >= 64);
    assert_eq!(id, blob_id(b"hello"));
    assert_ne!(id, blob_id(b"hello!"));
    for bad in ["", "-", "3-", "3-xyz", "../../etc/passwd", "3-../../abcdef12", "3-ABCDEF12", "x-abcdef12", "3-abcdef12/ab"] {
        assert!(!valid_id(bad), "{bad:?}");
    }
    assert!(blob_matches(&id, b"hello"));
    assert!(!blob_matches(&id, b"hellO"));
}

#[test]
fn an_entry_goes_to_json_and_back() {
    let (entry, _) = entry_of("serde", b"rlib bytes");
    let again = Entry::parse(&entry.to_json()).unwrap();
    assert_eq!(entry, again);
}

#[test]
fn an_entry_from_a_peer_is_checked() {
    let (entry, _) = entry_of("serde", b"x");
    let good = entry.to_json();
    assert!(Entry::parse(&good).is_ok());
    assert!(Entry::parse("not json").is_err());
    // an entry of the format before this one is another entry
    assert!(Entry::parse(&good.replace("\"format\":2", "\"format\":1")).is_err());
    assert!(Entry::parse(&good.replace("\"format\":2", "\"format\":3")).is_err());
    // a name that leaves the folder
    let bad_name = good.replace("libserde.rlib", "../libserde.rlib");
    assert!(Entry::parse(&bad_name).unwrap_err().contains("not valid"));
    let dotted = good.replace("libserde.rlib", ".hidden");
    assert!(Entry::parse(&dotted).is_err());
    // a blob that is no id
    let bad_blob = good.replace(&entry.outputs[0].blob, "../../x");
    assert!(Entry::parse(&bad_blob).is_err());
    // no outputs
    let mut empty = entry.clone();
    empty.outputs.clear();
    assert!(Entry::parse(&empty.to_json()).unwrap_err().contains("0 outputs"));
    // too many outputs
    let mut many = entry.clone();
    many.outputs = (0..=MOST_OUTPUTS).map(|i| Output { name: format!("f{i}"), blob: entry.outputs[0].blob.clone(), size: 1 }).collect();
    assert!(Entry::parse(&many.to_json()).is_err());
    // too big
    let mut long = entry.clone();
    long.stderr = "x".repeat(MOST_ENTRY_BYTES + 1);
    assert!(Entry::parse(&long.to_json()).unwrap_err().contains("refused"));
}

#[test]
fn a_store_keeps_what_it_is_given_and_checks_blobs() {
    let dir = folder("local");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let (entry, blobs) = entry_of("log", b"the bytes of log");
    let key = key_of("log 1");
    assert_eq!(store.entry(&key).unwrap(), None);
    store.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    store.put_entry(&key, &entry).unwrap();
    assert_eq!(store.entry(&key).unwrap(), Some(entry.clone()));
    assert_eq!(store.blob(&entry.outputs[0].blob).unwrap(), Some(blobs[0].clone()));
    // a blob that is not what its id says is refused, not stored
    let other = blob_id(b"other");
    assert!(store.put_blob(&other, b"not other").is_err());
    assert_eq!(store.blob(&other).unwrap(), None);
    // ids that could leave the folder are errors, not lookups
    assert!(store.entry("../../x").is_err());
    assert!(store.blob("../x").is_err());
    assert!(store.put_entry("../x", &entry).is_err());
    assert_eq!(store.keys(), vec![key.clone()]);
    let usage = store.usage();
    assert_eq!((usage.entries, usage.blobs, usage.bad), (1, 1, 0));
}

#[test]
fn a_file_that_was_damaged_is_whole_again_after_the_next_compile_of_its_crate() {
    let dir = folder("mended");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let id = blob_id(b"library");
    store.put_blob(&id, b"library").unwrap();
    fs::write(store.blob_path(&id), b"libXXXy").unwrap();
    // nobody read it in between: the crate has three files, and the look ended at the first bad one
    store.put_blob(&id, b"library").unwrap();
    assert_eq!(store.blob(&id).unwrap().as_deref(), Some(&b"library"[..]));
}

#[test]
fn a_damaged_blob_is_no_answer_and_is_removed() {
    let dir = folder("damaged");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let data = b"fine at first";
    let id = blob_id(data);
    store.put_blob(&id, data).unwrap();
    fs::write(store.blob_path(&id), b"cut sho").unwrap();
    assert_eq!(store.blob(&id).unwrap(), None);
    assert!(!store.blob_path(&id).exists());
}

#[test]
fn many_small_writes_reach_the_count_of_the_folder_in_one_write() {
    let dir = folder("count-batch");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let mut total = 0;
    for i in 0..200u8 {
        let data = vec![i; 100 + usize::from(i)];
        let (entry, blobs) = entry_of(&format!("n{i}"), &data);
        store.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
        store.put_entry(&key_of(&format!("count {i}")), &entry).unwrap();
        total += blobs[0].len() as u64 + entry.to_json().len() as u64;
    }
    assert!(!store.written_path().exists(), "the count is written when the store ends, a put leaves the file alone");
    let written = store.written_path();
    drop(store);
    assert_eq!(fs::read_to_string(&written).unwrap().trim().parse::<u64>().unwrap(), total);
}

#[test]
fn a_store_adds_to_the_count_that_another_process_left() {
    let dir = folder("count-add");
    let first = LocalStore::open(&dir, 1 << 30).unwrap();
    fs::write(first.written_path(), "700").unwrap();
    let (entry, blobs) = entry_of("add", b"twelve bytes");
    first.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    let written = first.written_path();
    drop(first);
    assert_eq!(fs::read_to_string(&written).unwrap().trim(), "712");
    // a store that wrote zero bytes leaves the file as it is
    drop(LocalStore::open(&dir, 1 << 30).unwrap());
    assert_eq!(fs::read_to_string(&written).unwrap().trim(), "712");
}

#[test]
fn a_store_with_a_small_limit_counts_each_put_as_it_is_made() {
    let dir = folder("count-small");
    // a 200th of 100 KB is 500 bytes: a blob of 5 KB is counted at once
    let store = LocalStore::open(&dir, 100_000).unwrap();
    let (entry, blobs) = entry_of("small", &vec![7u8; 4_000]);
    store.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    assert_eq!(fs::read_to_string(store.written_path()).unwrap().trim(), "4000");
    let (more, more_blobs) = entry_of("more", &vec![8u8; 2_000]);
    store.put_blob(&more.outputs[0].blob, &more_blobs[0]).unwrap();
    // 6000 is over a 20th of the limit (5000): the folder was looked at again and the count starts over
    assert_eq!(fs::read_to_string(store.written_path()).unwrap().trim(), "0");
}

#[test]
fn the_oldest_entries_go_first_when_the_folder_is_over_its_limit() {
    let dir = folder("limit");
    // 100 KB limit, written in 5 KB blobs
    let store = LocalStore::open(&dir, 100_000).unwrap();
    let mut keys = Vec::new();
    for i in 0..30u8 {
        let data = vec![i; 5_000];
        let (entry, blobs) = entry_of(&format!("c{i}"), &data);
        let key = key_of(&format!("limit {i}"));
        store.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
        store.put_entry(&key, &entry).unwrap();
        // the order of use, as the clock would give it
        let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + u64::from(i));
        let file = fs::OpenOptions::new().write(true).open(store.entry_path(&key)).unwrap();
        file.set_modified(when).unwrap();
        keys.push(key);
    }
    store.enforce();
    let usage = store.usage();
    // the folder was cut back to 90 percent while it was written, and may have grown again since
    assert!(usage.bytes <= 100_000, "{} bytes", usage.bytes);
    assert!(usage.entries < 30, "{} entries of 30 are still here", usage.entries);
    let left = store.keys();
    assert!(!left.is_empty());
    // what is left is the newest
    let newest: Vec<String> = keys.iter().rev().take(left.len()).cloned().collect();
    for key in &left {
        assert!(newest.contains(key), "{key} is old but was kept");
    }
    assert!(left.contains(keys.last().unwrap()));
    assert!(!left.contains(&keys[0]));
    // and no blob is left that no entry names
    assert_eq!(usage.blobs, usage.entries);
}

#[test]
fn a_read_counts_as_a_use() {
    let dir = folder("touch");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let (entry, blobs) = entry_of("t", b"touched");
    let key = key_of("touch");
    store.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    store.put_entry(&key, &entry).unwrap();
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    fs::OpenOptions::new().write(true).open(store.entry_path(&key)).unwrap().set_modified(old).unwrap();
    assert_eq!(store.usage().newest_s, 1_000);
    store.entry(&key).unwrap();
    assert!(store.usage().newest_s > 1_000_000);
}

#[test]
fn purge_removes_what_the_cache_made_and_nothing_else() {
    let dir = folder("purge");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let (entry, blobs) = entry_of("p", b"purge me");
    let key = key_of("purge");
    store.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    store.put_entry(&key, &entry).unwrap();
    fs::write(dir.join("mine.txt"), "not the cache's").unwrap();
    assert_eq!(store.purge(), 2);
    assert_eq!(store.keys(), Vec::<String>::new());
    assert!(dir.join("mine.txt").exists());
}

#[test]
fn a_peer_takes_an_entry_only_after_its_blobs() {
    let dir = folder("serve");
    let store = LocalStore::open(&dir, 1 << 30).unwrap();
    let (entry, blobs) = entry_of("s", b"served");
    let key = entry.key.clone();
    let args = vec![key.clone()];
    assert_eq!(serve(&store, &owner(), "get-entry", &args, &[]).unwrap(), b"N");
    let refused = serve(&store, &owner(), "put-entry", &args, entry.to_json().as_bytes()).unwrap_err();
    assert!(refused.contains("send the blobs first"), "{refused}");
    assert_eq!(serve(&store, &owner(), "put-blob", &[entry.outputs[0].blob.clone()], &blobs[0]).unwrap(), b"Y");
    // the data of a blob is checked against the id the sender names
    assert!(serve(&store, &owner(), "put-blob", &[blob_id(b"x")], b"y").is_err());
    assert_eq!(serve(&store, &owner(), "put-entry", &args, entry.to_json().as_bytes()).unwrap(), b"Y");
    let got = serve(&store, &owner(), "get-entry", &args, &[]).unwrap();
    assert_eq!(got[0], b'Y');
    assert_eq!(Entry::parse(std::str::from_utf8(&got[1..]).unwrap()).unwrap(), entry);
    let listed = serve(&store, &owner(), "list", &[], &[]).unwrap();
    assert_eq!(&listed[1..], key.as_bytes());
    assert!(serve(&store, &owner(), "rm-rf", &args, &[]).is_err());
    assert!(serve(&store, &owner(), "get-entry", &[], &[]).is_err());
}

#[test]
fn an_entry_found_at_a_peer_is_kept_here() {
    let (here, there) = (folder("chain-here"), folder("chain-there"));
    let theirs = LocalStore::open(&there, 1 << 30).unwrap();
    let (entry, blobs) = entry_of("remote", b"made on another machine");
    let key = entry.key.clone();
    theirs.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    theirs.put_entry(&key, &entry).unwrap();
    let chain = ChainStore::new(LocalStore::open(&here, 1 << 30).unwrap(), vec![Box::new(peer(&there, "node b", false, false))], false).with_trust(owner());
    let found = chain.find(&key, "team").unwrap().unwrap();
    assert_eq!(found.from, "node b");
    assert_eq!(found.blobs, blobs);
    // the lookup names the parts its time went to, once
    let names: Vec<&str> = chain.take_times().iter().map(|(name, _)| *name).collect();
    for part in ["local_entries", "peer_entries", "peer_blobs", "peer_digest", "local_write"] {
        assert!(names.contains(&part), "{part} is among {names:?}");
    }
    assert!(chain.take_times().is_empty(), "the laps are taken with the call");
    // the second time it is here
    let again = chain.find(&key, "team").unwrap().unwrap();
    assert_eq!(again.from, "local");
    assert!(chain.find(&key_of("nothing"), "team").unwrap().is_none());
}

#[test]
fn an_entry_of_another_scope_is_not_a_hit() {
    let dir = folder("scope");
    let chain = ChainStore::new(LocalStore::open(&dir, 1 << 30).unwrap(), Vec::new(), false);
    let (mut entry, blobs) = entry_of("mine", b"mine alone");
    entry.scope = "run-17".to_string();
    let key = key_of("scope");
    chain.save(&key, &entry, &blobs).unwrap();
    assert!(chain.find(&key, "team").unwrap().is_none());
    assert!(chain.find(&key, "run-17").unwrap().is_some());
}

#[test]
fn a_peer_that_is_down_is_told_once_and_is_an_error_when_strict() {
    let dir = folder("down");
    let there = folder("down-there");
    let chain = ChainStore::new(LocalStore::open(&dir, 1 << 30).unwrap(), vec![Box::new(peer(&there, "node c", false, true))], false).with_trust(owner());
    let key = key_of("down");
    assert!(chain.find(&key, "team").unwrap().is_none());
    assert!(chain.find(&key, "team").unwrap().is_none());
    assert_eq!(chain.told.borrow().len(), 1);
    // saving works here and reports the peer once
    let (entry, blobs) = entry_of("down", b"still saved here");
    chain.save(&key, &entry, &blobs).unwrap();
    assert!(chain.find(&key, "team").unwrap().is_some());
    let strict_dir = folder("down-strict");
    let strict = ChainStore::new(LocalStore::open(&strict_dir, 1 << 30).unwrap(), vec![Box::new(peer(&there, "node c", false, true))], true).with_trust(owner());
    let why = strict.find(&key, "team").unwrap_err();
    assert!(why.contains("node c") && why.contains("connection refused"), "{why}");
    assert!(strict.save(&key, &entry, &blobs).is_err());
}

#[test]
fn a_blob_a_peer_changed_is_never_used() {
    let (here, there) = (folder("lies-here"), folder("lies-there"));
    let theirs = LocalStore::open(&there, 1 << 30).unwrap();
    let (entry, blobs) = entry_of("lie", b"the true bytes");
    let key = key_of("lie");
    theirs.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    theirs.put_entry(&key, &entry).unwrap();
    let chain = ChainStore::new(LocalStore::open(&here, 1 << 30).unwrap(), vec![Box::new(peer(&there, "node d", true, false))], false).with_trust(owner());
    assert!(chain.find(&key, "team").unwrap().is_none());
    assert_eq!(chain.local.keys(), Vec::<String>::new());
    let keep1 = folder("lies-strict");
    let strict = ChainStore::new(LocalStore::open(&keep1, 1 << 30).unwrap(), vec![Box::new(peer(&there, "node d", true, false))], true).with_trust(owner());
    assert!(strict.find(&key, "team").unwrap_err().contains("not what its id says"));
}

#[test]
fn save_writes_here_and_at_the_peer_and_both_stop_using_an_entry_that_is_marked() {
    let (here, there) = (folder("save-here"), folder("save-there"));
    let chain = ChainStore::new(LocalStore::open(&here, 1 << 30).unwrap(), vec![Box::new(peer(&there, "node e", false, false))], true).with_trust(owner());
    let (mut entry, blobs) = entry_of("saved", b"saved twice");
    let key = key_of("save");
    // save keeps an entry under the key it is saved with
    entry.key = key.clone();
    chain.save(&key, &entry, &blobs).unwrap();
    let theirs = LocalStore::open(&there, 1 << 30).unwrap();
    assert_eq!(theirs.entry(&key).unwrap(), Some(entry.clone()));
    assert_eq!(theirs.blob(&entry.outputs[0].blob).unwrap(), Some(blobs[0].clone()));
    // a second compile gave the same files, which this machine counts for itself
    chain.mark(&key, Mark::Same).unwrap();
    assert_eq!((chain.local.entry(&key).unwrap().unwrap().verified, theirs.entry(&key).unwrap().unwrap().verified), (1, 0));
    // a third one gave others: the entry goes out of use on both
    chain.mark(&key, Mark::Differs).unwrap();
    assert!(theirs.entry(&key).unwrap().unwrap().bad);
    assert_eq!(chain.local.usage().bad, 1);
    // a bad entry comes back without blobs: it is only a warning
    let found = chain.find(&key, "team").unwrap().unwrap();
    assert!(found.entry.bad && found.blobs.is_empty());
}

#[test]
fn sync_copies_what_is_missing_and_nothing_twice() {
    let (a, b) = (folder("sync-a"), folder("sync-b"));
    let from = LocalStore::open(&a, 1 << 30).unwrap();
    let to = LocalStore::open(&b, 1 << 30).unwrap();
    let mut keys = Vec::new();
    for i in 0..3 {
        let (entry, blobs) = entry_of(&format!("s{i}"), format!("bytes {i}").as_bytes());
        let key = entry.key.clone();
        from.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
        from.put_entry(&key, &entry).unwrap();
        keys.push(key);
    }
    assert_eq!(pull_missing(&from, &keys, &to, &owner(), "team").unwrap().moved, 3);
    assert_eq!(pull_missing(&from, &keys, &to, &owner(), "team").unwrap().moved, 0);
    assert_eq!(to.keys().len(), 3);
    assert_eq!(to.usage().blobs, 3);
    // an entry of another scope stays where it is
    let (mut entry, blobs) = entry_of("private", b"private");
    entry.scope = "run-9".to_string();
    let key = entry.key.clone();
    from.put_blob(&entry.outputs[0].blob, &blobs[0]).unwrap();
    from.put_entry(&key, &entry).unwrap();
    assert_eq!(pull_missing(&from, &[key], &to, &owner(), "team").unwrap(), Copied::default());
}

#[test]
fn the_limit_is_a_tenth_of_the_disk_unless_it_is_set() {
    let dir = folder("default-limit");
    let limit = default_limit(&dir);
    assert!(limit >= 1 << 20, "{limit}");
    // a tenth of any real disk is under a petabyte
    assert!(limit < 1 << 50, "{limit}");
}

fn transport_in(control: &str, port: u16) -> SshTransport {
    SshTransport {
        node: crate::node::Node { name: "a".to_string(), login: "runner@127.0.0.1".to_string(), port, key: PathBuf::from("/keys/id"), control: None, pins: None, kex: Default::default() },
        control: PathBuf::from(control),
    }
}

#[test]
fn the_control_socket_of_a_node_is_short_and_fits_where_the_folder_is_deep() {
    // the folder of a CI runner: ssh adds 17 letters and a Unix socket holds 103 bytes
    let deep = transport_in("/home/runner/work/_temp/azci-cachessh/cache-a/ssh", 2201);
    let path = deep.control_path().expect("it fits");
    assert!(path.as_os_str().len() + SSH_SOCKET_SUFFIX <= LONGEST_SOCKET_PATH, "{}", path.display());
    assert!(path.to_string_lossy().starts_with("/home/runner/work/_temp/azci-cachessh/cache-a/ssh/cm-"), "{}", path.display());
    // the same node gives the same path, another port another one
    assert_eq!(deep.control_path(), Some(path.clone()));
    assert_ne!(transport_in("/home/runner/work/_temp/azci-cachessh/cache-a/ssh", 2202).control_path(), Some(path));
    // a folder that is too deep for any name: no multiplexing, and no path that ssh would refuse
    let too_deep = transport_in(&format!("/{}/ssh", "x".repeat(100)), 22);
    assert_eq!(too_deep.control_path(), None);
}

#[cfg(unix)]
fn child_of(script: &str) -> std::process::Child {
    std::process::Command::new("sh").args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
}

#[cfg(unix)]
#[test]
fn an_answer_over_its_cap_is_refused_by_name_and_the_sender_is_ended() {
    let error = answer_of(child_of("head -c 67108864 /dev/zero"), "far", 1 << 20).unwrap_err();
    assert_eq!(error, "node far: an answer of more than 1048576 bytes is refused");
    let small = answer_of(child_of("printf 'a hundred'"), "far", 1 << 20).unwrap();
    assert_eq!(small, b"a hundred");
    let exact = answer_of(child_of("head -c 1048576 /dev/zero"), "far", 1 << 20).unwrap();
    assert_eq!(exact.len(), 1 << 20, "an answer of the cap itself is taken");
    let failed = answer_of(child_of("echo one >&2; echo 'boom' >&2; exit 3"), "far", 1 << 20).unwrap_err();
    assert_eq!(failed, "node far: boom");
    // a node that fills its error output as well is read to the end and the call ends
    let loud = answer_of(child_of("head -c 300000 /dev/zero >&2; exit 4"), "far", 1 << 20).unwrap_err();
    assert!(loud.starts_with("node far: "), "{loud}");
}

//! The step cache against a fixture project in a folder of the test run: two jobs, a changed file, the scopes, the trust rules,
//! the refusals of a save and the command.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use std::process::Command;

use leave_out::{leave_out, Needs};
use super::*;
use crate::scratch::Scratch;

/// A folder of this test run, empty.
fn folder(name: &str) -> Scratch {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hasher);
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/step-{:08x}-{}", hasher.finish() as u32, std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder.canonicalize().unwrap())
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| a.to_string()).collect()
}

fn put(root: &Path, path: &str, text: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, text).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

/// The checkout of the fixture: an API description, the sources of the generator and a file nobody reads.
fn checkout(name: &str) -> Scratch {
    let root = folder(name);
    put(&root, "api.json", "{\"version\":1}");
    put(&root, "doc/src/gen.rs", "fn generate() {}");
    put(&root, "doc/notes.md", "notes");
    put(&root, "other/readme.txt", "nobody reads this");
    root
}

/// What the long step writes: files below `gen`, one of them executable.
fn long_step(root: &Path) {
    let api = read(root, "api.json");
    put(root, "gen/api.txt", &format!("generated from {api}"));
    put(root, "gen/sub/deep.bin", "deep");
    put(root, "gen/tool.sh", "#!/bin/sh\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("gen/tool.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn codegen() -> StepSpec {
    StepSpec::parse(&args(&["codegen", "--deps", "api.json", "--deps", "doc", "--outputs", "gen"])).unwrap()
}

fn run_in(root: &Path, scope: Scope, now_s: u64) -> StepRun {
    StepRun { root: root.to_path_buf(), scope, repo: "acme/widgets".to_string(), of_ref: "side-1".to_string(), platform: "linux-x86_64-v3".to_string(), busted: Vec::new(), secrets: Vec::new(), now_s }
}

/// A node: its signer, and the trust that believes the key of the node only.
fn node() -> (NodeSigner, ListTrust) {
    let signing = Signing::generate().unwrap();
    let trust = ListTrust::new(Some(signing.verify_keys()), Err("no pool list".to_string()));
    (NodeSigner::new(signing), trust)
}

/// A job as the yml writes it: restore, the long step when there was no hit, save.
fn job(spec: &StepSpec, run: &StepRun, store: &dyn StepStore, trust: &dyn StepTrust, signer: &dyn StepSigner) -> (Restored, Option<SaveReport>) {
    let restored = restore(&Ok(Worker::locked()), spec, run, store, trust, &run.root);
    if restored.hit {
        return (restored, None);
    }
    long_step(&run.root);
    let report = save(&Ok(Worker::locked()), &restored.record, run, store, Some(signer)).unwrap();
    (restored, Some(report))
}

fn snapshot(root: &Path, below_folder: &str) -> Vec<(String, Vec<u8>)> {
    list_files(Worker::locked(), root)
        .unwrap()
        .into_iter()
        .filter(|p| below(below_folder, p))
        .map(|p| {
            let bytes = fs::read(root.join(&p)).unwrap();
            (p, bytes)
        })
        .collect()
}

fn entry_file(cache: &Path, scope: Scope, key: &str, name: &str) -> PathBuf {
    cache.join("step").join(scope.as_str()).join(key).join(name)
}

/// Bytes that stay as long after zstd as before: incompressible bytes.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

#[test]
fn the_save_line_gives_the_mb_stored_and_the_hit_line_the_mb_restored_as_the_help_says() {
    let (root, cache) = (checkout("sizes-root"), folder("sizes-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    let first = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    assert!(!first.hit);
    // 3 MiB of one letter pack to a few KB: the two numbers differ
    put(&root, "gen/zeros.txt", &"z".repeat(3 << 20));
    let saved = save(&Ok(Worker::locked()), &first.record, &run, &store, Some(&signer)).unwrap();
    assert!(saved.saved, "{}", saved.line);
    assert!(saved.bytes < 64 << 10, "{}", saved.bytes);
    assert!(saved.line.contains(&format!(", {} stored, ", crate::textfmt::size(saved.bytes))), "{}", saved.line);
    fs::remove_dir_all(root.join("gen")).unwrap();

    let second = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    assert!(second.hit, "{}", second.line);
    assert!(second.line.contains(", 3.0 MiB restored in "), "{}", second.line);
    let help = crate::cache_help::find("step").unwrap().sentence;
    assert!(help.contains("MiB stored (packed)") && help.contains("MiB restored (unpacked)"), "{help}");
}

#[test]
fn a_miss_is_followed_by_a_save_and_the_next_restore_puts_back_the_same_files() {
    let (root, cache) = (checkout("round-root"), folder("round-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    let (first, saved) = job(&spec, &run, &store, &trust, &signer);
    assert!(!first.hit);
    assert_eq!(first.reason, "no earlier entry for codegen with scope push");
    assert_eq!(first.line, "azci step-cache: codegen: miss: no earlier entry for codegen with scope push");
    let saved = saved.unwrap();
    assert!(saved.saved && saved.line.contains("saved (scope push") && saved.line.contains("3 files"), "{}", saved.line);
    let before = snapshot(&root, "gen");
    assert_eq!(before.len(), 3);
    fs::remove_dir_all(root.join("gen")).unwrap();

    let later = StepRun { now_s: 11_800, ..run.clone() };
    let second = restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root);
    assert!(second.hit, "{}", second.line);
    assert_eq!(second.key, first.key);
    assert_eq!(second.scope, Scope::Push);
    assert!(second.line.starts_with("azci step-cache: codegen: hit (scope push, ") && second.line.contains("saved 3 h ago"), "{}", second.line);
    assert_eq!(second.files, ["gen/api.txt", "gen/sub/deep.bin", "gen/tool.sh"]);
    assert_eq!(second.outputs(), ["gen"]);
    assert_eq!(snapshot(&root, "gen"), before, "the files are back, byte for byte");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(root.join("gen/tool.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    }
    assert!(!root.join(".azci-step-tmp-codegen").exists(), "the folder the files were unpacked in is gone");
    let (would, line) = would_restore(&Ok(Worker::locked()), &spec, &later, &store, &trust);
    assert!(would && line.contains("would restore (scope push"), "{line}");
}

#[test]
fn a_changed_dependency_is_a_miss_and_the_reason_names_the_file() {
    let (root, cache) = (checkout("change-root"), folder("change-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    assert!(job(&spec, &run, &store, &trust, &signer).1.unwrap().saved);
    let later = StepRun { now_s: 1_000 + 3 * 3600, ..run.clone() };

    put(&root, "doc/src/gen.rs", "fn generate() { changed(); }");
    let one = restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root);
    assert!(!one.hit);
    assert_eq!(one.reason, "doc/src/gen.rs changed since the entry saved 3 h ago");

    put(&root, "api.json", "{\"version\":2}");
    let two = restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root);
    assert_eq!(two.reason, "api.json changed since the entry saved 3 h ago (and 1 more files)");

    put(&root, "api.json", "{\"version\":1}");
    put(&root, "doc/src/gen.rs", "fn generate() {}");
    put(&root, "doc/more.md", "a new file under the folder");
    assert_eq!(restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root).reason, "doc/more.md was added since the entry saved 3 h ago");
    fs::remove_file(root.join("doc/more.md")).unwrap();
    fs::remove_file(root.join("doc/notes.md")).unwrap();
    assert_eq!(restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root).reason, "doc/notes.md was removed since the entry saved 3 h ago");

    // the bytes are the same, and a step that starts the file fails now
    put(&root, "doc/notes.md", "notes");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |bits: u32| fs::set_permissions(root.join("doc/src/gen.rs"), fs::Permissions::from_mode(bits)).unwrap();
        mode(0o755);
        assert_eq!(restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root).reason, "doc/src/gen.rs changed since the entry saved 3 h ago");
        mode(0o644);
    }

    // a file that no pattern names is no dependency
    put(&root, "other/readme.txt", "changed, and nobody reads it");
    assert!(restore(&Ok(Worker::locked()), &spec, &later, &store, &trust, &root).hit);
}

#[test]
fn a_pattern_that_names_no_file_is_a_miss_with_that_reason_and_save_says_the_step_ran_without_the_cache() {
    let (root, cache) = (checkout("typo-root"), folder("typo-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = StepSpec::parse(&args(&["codegen", "--deps", "missing/**", "--outputs", "gen"])).unwrap();
    let run = run_in(&root, Scope::Push, 1_000);
    let restored = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    assert!(!restored.hit && restored.key.is_empty());
    assert_eq!(restored.reason, "the pattern missing/** matches no file");
    long_step(&root);
    let report = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!report.saved && report.line.contains("made no key"), "{}", report.line);
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn files_under_an_output_path_are_left_out_of_the_dependencies_at_restore_and_at_save() {
    let (root, cache) = (checkout("inside-root"), folder("inside-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = StepSpec::parse(&args(&["codegen", "--deps", "doc/**", "--outputs", "doc/gen"])).unwrap();
    let run = run_in(&root, Scope::Push, 1_000);
    let restored = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    assert!(!restored.hit);
    // the step writes below doc/gen, inside the pattern doc/**
    put(&root, "doc/gen/out.txt", "written by the step");
    let saved = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(saved.saved, "{}", saved.line);
    let with_output = dep_hashes(&Ok(Worker::locked()), &root, &spec.deps, &spec.outputs).unwrap();
    assert_eq!(Some(&with_output), restored.record.deps.as_ref(), "the files of doc/gen are not in the key");
    assert!(with_output.iter().all(|(path, _)| !path.starts_with("doc/gen")));

    // a changed output file leaves the key as it was, and the restore puts the saved file back
    put(&root, "doc/gen/out.txt", "changed by hand");
    let again = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    assert!(again.hit, "{}", again.line);
    assert_eq!(read(&root, "doc/gen/out.txt"), "written by the step");
    // a changed file outside doc/gen is a miss
    put(&root, "doc/notes.md", "other notes");
    assert!(!restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root).hit);
}

#[test]
fn the_platform_names_the_engine_and_the_shell_beside_the_machine() {
    let here = platform_here();
    assert!(here.starts_with(&format!("{}-{}-", std::env::consts::OS, std::env::consts::ARCH)), "{here}");
    let guest = here.rsplit('-').next().unwrap_or_default();
    assert!(guest.len() == 12 && guest.chars().all(|c| c.is_ascii_hexdigit()), "{here}");
    assert!(!here.contains(char::is_whitespace), "{here}");
}

#[test]
fn the_key_depends_on_the_bust_text_the_scope_the_platform_and_the_outputs() {
    let (root, cache) = (checkout("keys-root"), folder("keys-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    assert!(job(&spec, &run, &store, &trust, &signer).1.unwrap().saved);
    let deps = dep_hashes(&Ok(Worker::locked()), &root, &spec.deps, &spec.outputs).unwrap();
    let base = key_for(&spec, &run, Scope::Push, &deps);
    assert_ne!(base, key_for(&spec, &run, Scope::Pr, &deps));
    let bust = StepSpec { bust: "v2".to_string(), ..spec.clone() };
    assert_ne!(base, key_for(&bust, &run, Scope::Push, &deps));
    let other = StepRun { platform: "linux-aarch64-neon".to_string(), ..run.clone() };
    assert_ne!(base, key_for(&spec, &other, Scope::Push, &deps));
    let outputs = StepSpec { outputs: vec!["gen".to_string(), "more".to_string()], ..spec.clone() };
    assert_ne!(base, key_for(&outputs, &run, Scope::Push, &deps));
    let repo = StepRun { repo: "acme/gadgets".to_string(), ..run.clone() };
    assert_ne!(base, key_for(&spec, &repo, Scope::Push, &deps));

    assert_eq!(restore(&Ok(Worker::locked()), &bust, &run, &store, &trust, &root).reason, "the bust text changed");
    assert_eq!(restore(&Ok(Worker::locked()), &spec, &other, &store, &trust, &root).reason, "platform changed (linux-x86_64-v3 to linux-aarch64-neon)");
    assert_eq!(restore(&Ok(Worker::locked()), &outputs, &run, &store, &trust, &root).reason, "the outputs changed");
}

#[test]
fn a_pr_entry_is_not_used_by_a_push_run_and_a_push_entry_is_used_by_a_pr_run_that_writes_pr_only() {
    let (root, cache) = (checkout("scope-root"), folder("scope-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let pr = run_in(&root, Scope::Pr, 1_000);
    let (miss, saved) = job(&spec, &pr, &store, &trust, &signer);
    assert!(!miss.hit && saved.unwrap().saved);
    assert_eq!(store.list().unwrap().iter().map(|e| e.scope).collect::<Vec<_>>(), [Scope::Pr]);
    fs::remove_dir_all(root.join("gen")).unwrap();

    let push = run_in(&root, Scope::Push, 1_100);
    let refused = restore(&Ok(Worker::locked()), &spec, &push, &store, &trust, &root);
    assert!(!refused.hit);
    assert_eq!(refused.reason, "an entry of scope pr is not used by a push run");
    // the pr run itself finds its entry
    assert!(restore(&Ok(Worker::locked()), &spec, &pr, &store, &trust, &root).hit);
    fs::remove_dir_all(root.join("gen")).unwrap();

    let (_, saved) = job(&spec, &push, &store, &trust, &signer);
    assert!(saved.unwrap().saved);
    assert_eq!(store.list().unwrap().len(), 2);
    // a pr run looks at its own scope first; with its entry removed it takes the push entry
    store.remove("acme/widgets", "codegen", Some(Scope::Pr)).unwrap();
    fs::remove_dir_all(root.join("gen")).unwrap();
    let used = restore(&Ok(Worker::locked()), &spec, &pr, &store, &trust, &root);
    assert!(used.hit && used.scope == Scope::Push, "{}", used.line);
    // the save of a pr run writes a pr entry and only a pr entry
    let busted = StepRun { busted: vec!["all".to_string()], ..pr.clone() };
    let (miss, saved) = job(&spec, &busted, &store, &trust, &signer);
    assert!(!miss.hit && miss.record.busted && saved.unwrap().saved);
    let scopes: Vec<Scope> = store.list().unwrap().iter().map(|e| e.scope).collect();
    assert_eq!(scopes.iter().filter(|s| **s == Scope::Pr).count(), 1);
    assert_eq!(scopes.iter().filter(|s| **s == Scope::Push).count(), 1);
}

#[test]
fn a_run_reads_what_the_main_branch_saved_and_nothing_of_another_ref() {
    let (root, cache) = (checkout("refs-root"), folder("refs-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    // the variables of each run say a push to main; the commits say something else
    let said = run_in(&root, Scope::Push, 1_000);
    let stranger = said.clone().kept_for(&KeptFor::Pull("refs/pull/7/merge".to_string()));
    assert_eq!(stranger.scope, Scope::Pr);
    let (_, saved) = job(&spec, &stranger, &store, &trust, &signer);
    assert!(saved.unwrap().saved);
    let others = [KeptFor::Main, KeptFor::Side("refs/heads/feature".to_string()), KeptFor::Pull("refs/pull/8/merge".to_string()), KeptFor::Unsaid];
    for kept_for in &others {
        fs::remove_dir_all(root.join("gen")).unwrap();
        let (miss, _) = job(&spec, &said.clone().kept_for(kept_for), &store, &trust, &signer);
        // the main branch has saved its own by the second turn, and that one everybody reads
        assert_eq!((miss.hit, miss.scope), if kept_for.is_main() { (false, Scope::Push) } else { (true, Scope::Push) }, "{kept_for:?}: {}", miss.line);
    }
    assert!(store.list().unwrap().len() <= 3);
    assert!(store.remove("acme/widgets", "codegen", None).unwrap() >= 2, "both scopes, whatever the ref");
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn an_entry_of_a_signer_outside_the_key_list_a_forged_text_and_a_changed_archive_are_refused() {
    let (root, cache) = (checkout("trust-root"), folder("trust-cache"));
    let (signer_a, trust_a) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    assert!(job(&spec, &run, &store, &trust_a, &signer_a).1.unwrap().saved);
    let entry = store.list().unwrap().remove(0);
    fs::remove_dir_all(root.join("gen")).unwrap();

    // node B holds the same store and believes its own key only
    let (_, trust_b) = node();
    let refused = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_b, &root);
    assert!(!refused.hit && refused.reason.contains("is not in the key list"), "{}", refused.reason);
    // with the key of A in the key list of B, the entry is used
    let signing_a = Signing::generate().unwrap();
    let list = Pool::new(1, 0, &[signing_a.verify_keys()]);
    let own_b = Signing::generate().unwrap();
    let wrong = ListTrust::new(Some(own_b.verify_keys()), Ok(list));
    assert!(!restore(&Ok(Worker::locked()), &spec, &run, &store, &wrong, &root).hit, "another key in the list does not vouch for this entry");

    // the text changed after it was signed
    let path = entry_file(&cache, Scope::Push, &entry.key, "entry.txt");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("saved_s 1000", "saved_s 1001")).unwrap();
    let forged = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_a, &root);
    assert!(!forged.hit && forged.reason.contains("is refused") && forged.reason.contains("does not verify"), "{}", forged.reason);
    // a signature that is no signature
    let broken: Vec<String> = text.lines().map(|l| if l.starts_with("sig ") { "sig 00".to_string() } else { l.to_string() }).collect();
    fs::write(&path, broken.join("\n") + "\n").unwrap();
    assert!(restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_a, &root).reason.contains("is refused"));
    fs::write(&path, &text).unwrap();
    assert!(restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_a, &root).hit);

    // one byte of the archive changed: the hash of the archive no longer matches, and the files stay where they were
    fs::remove_dir_all(root.join("gen")).unwrap();
    let archive = entry_file(&cache, Scope::Push, &entry.key, "outputs.azs");
    let mut bytes = fs::read(&archive).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x55;
    fs::write(&archive, &bytes).unwrap();
    let changed = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_a, &root);
    assert!(!changed.hit && changed.reason == "the archive does not match its hash", "{}", changed.reason);
    assert!(!root.join("gen").exists());
}

#[test]
fn a_pool_list_that_asks_for_two_hosts_vouches_for_no_step() {
    let (a, b) = (Signing::generate().unwrap().verify_keys(), Signing::generate().unwrap().verify_keys());
    let id = a.bundle_id().to_hex();
    let believes = |quorum: usize| {
        let trust = Trust::new(quorum, None, Ok(Pool::new(1, 0, &[a.clone(), b.clone()])));
        ListTrust::new(None, ListTrust::alone(&trust)).believes(&id)
    };
    assert!(believes(1), "one signer is enough for this list");
    assert!(!believes(2), "a step has one signature, and the list asks for two");
}

#[test]
fn a_key_list_that_holds_the_signer_makes_its_entry_usable_on_another_node() {
    let (root, cache) = (checkout("list-root"), folder("list-cache"));
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    let signing_a = Signing::generate().unwrap();
    let keys_a = signing_a.verify_keys();
    let list = Pool::new(1, 0, &[keys_a.clone()]);
    let signer_a = NodeSigner::new(signing_a);
    let trust_a = ListTrust::new(None, Err("no list".to_string()));
    let store = LocalStepStore::open(&cache);
    // node A saves: its own trust is empty, only its signature is made here
    let restored = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_a, &root);
    long_step(&root);
    assert!(save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer_a)).unwrap().saved);
    fs::remove_dir_all(root.join("gen")).unwrap();
    // node B has a key of its own and the list of the network
    let own_b = Signing::generate().unwrap();
    let trust_b = ListTrust::new(Some(own_b.verify_keys()), Ok(list));
    let used = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust_b, &root);
    assert!(used.hit, "{}", used.line);
    assert!(trust_b.believes(&signer_a.key_id()));
    // the keys of the members of the current list of the network do the same as the pool list
    fs::remove_dir_all(root.join("gen")).unwrap();
    let members = ListTrust::from_keys(Some(own_b.verify_keys()), vec![keys_a]);
    assert!(restore(&Ok(Worker::locked()), &spec, &run, &store, &members, &root).hit);
    let strangers = ListTrust::from_keys(Some(own_b.verify_keys()), Vec::new());
    assert!(!strangers.believes(&signer_a.key_id()) && strangers.believes(&ListTrust::new(Some(own_b.verify_keys()), Err(String::new())).own.as_ref().unwrap().0));
}

#[test]
fn a_save_is_refused_for_a_credential_file_a_secret_value_a_missing_output_and_an_entry_over_the_limit() {
    let (root, cache) = (checkout("refuse-root"), folder("refuse-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);

    let restored = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    let report = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!report.saved && report.line == "azci step-cache: codegen: not saved: the output gen is missing after the job", "{}", report.line);

    long_step(&root);
    put(&root, "gen/.env", "TOKEN=1");
    let report = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!report.saved && report.line.contains("gen/.env has the name of a key or credential file"), "{}", report.line);
    fs::remove_file(root.join("gen/.env")).unwrap();

    put(&root, "gen/log.txt", "the build said: s3cr3t-value-123456 and went on");
    let secret = StepRun { secrets: vec!["s3cr3t-value-123456".to_string()], ..run.clone() };
    let report = save(&Ok(Worker::locked()), &restored.record, &secret, &store, Some(&signer)).unwrap();
    assert!(!report.saved && report.line.contains("gen/log.txt holds the value of a secret variable"), "{}", report.line);
    fs::remove_file(root.join("gen/log.txt")).unwrap();

    fs::write(root.join("gen/big.bin"), noise(2 << 20, 7)).unwrap();
    let small = StepSpec::parse(&args(&["codegen", "--deps", "api.json", "--deps", "doc", "--outputs", "gen", "--max-mb", "1"])).unwrap();
    let restored = restore(&Ok(Worker::locked()), &small, &run, &store, &trust, &root);
    let report = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!report.saved && report.line.contains("as stored, the limit is 1.0 MiB") && report.line.contains("the biggest file is gen/big.bin"), "{}", report.line);
    assert!(store.list().unwrap().is_empty(), "no refused entry is kept");
    assert!(fs::read_dir(store.scratch()).map_or(true, |mut d| d.next().is_none()), "the archive that was too large is removed");

    let report = save(&Ok(Worker::locked()), &restored.record, &run, &store, None).unwrap();
    assert!(!report.saved && report.line.contains("no cache signing key"), "{}", report.line);
}

#[test]
fn a_dependency_that_changed_while_the_job_ran_is_not_saved() {
    let (root, cache) = (checkout("while-root"), folder("while-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    let restored = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    long_step(&root);
    put(&root, "doc/src/gen.rs", "fn generate() { edited_during_the_job(); }");
    let report = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!report.saved);
    assert_eq!(report.line, "azci step-cache: codegen: not saved: doc/src/gen.rs changed while the job ran");
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn a_repeat_run_is_verified_a_differing_file_marks_the_entry_and_a_bust_replaces_it() {
    let (root, cache) = (checkout("repeat-root"), folder("repeat-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = StepSpec::parse(&args(&["codegen", "--deps", "api.json", "--deps", "doc", "--outputs", "gen", "--volatile", "gen/stamp.txt"])).unwrap();
    let run = run_in(&root, Scope::Push, 1_000);
    let restored = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    long_step(&root);
    put(&root, "gen/stamp.txt", "built at 10:00");
    assert!(save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap().saved);

    // the same files again, and a volatile file with another text: verified
    put(&root, "gen/stamp.txt", "built at 10:05");
    let again = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!again.saved && again.line.contains("made the same files (verified 1)"), "{}", again.line);
    assert_eq!(store.list().unwrap()[0].verified, 1);

    // a file that is not volatile differs: the entry is marked and not used again
    put(&root, "gen/api.txt", "another text on a repeat run");
    let differing = save(&Ok(Worker::locked()), &restored.record, &run, &store, Some(&signer)).unwrap();
    assert!(!differing.saved && differing.line.contains("not reproducible: gen/api.txt differs on a repeat run"), "{}", differing.line);
    assert!(store.list().unwrap()[0].bad);
    fs::remove_dir_all(root.join("gen")).unwrap();
    assert_eq!(restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root).reason, "the entry is marked as not reproducible");

    // a run that was busted writes the entry again
    let busted = StepRun { busted: vec!["codegen".to_string()], ..run.clone() };
    let restored = restore(&Ok(Worker::locked()), &spec, &busted, &store, &trust, &root);
    assert_eq!(restored.reason, "busted by --bust-cache");
    long_step(&root);
    put(&root, "gen/stamp.txt", "built at 11:00");
    assert!(save(&Ok(Worker::locked()), &restored.record, &busted, &store, Some(&signer)).unwrap().saved);
    assert!(!store.list().unwrap()[0].bad);
    fs::remove_dir_all(root.join("gen")).unwrap();
    assert!(restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root).hit);
}

#[test]
fn bust_cache_names_one_step_or_all_and_another_name_has_no_effect() {
    let (root, cache) = (checkout("bust-root"), folder("bust-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    assert!(job(&spec, &run, &store, &trust, &signer).1.unwrap().saved);
    for (names, hit) in [(vec!["other"], true), (vec!["codegen"], false), (vec!["all"], false), (vec!["other", "codegen"], false)] {
        let busted = StepRun { busted: names.iter().map(|n| n.to_string()).collect(), ..run.clone() };
        assert_eq!(restore(&Ok(Worker::locked()), &spec, &busted, &store, &trust, &root).hit, hit, "{names:?}");
        assert_eq!(would_restore(&Ok(Worker::locked()), &spec, &busted, &store, &trust).0, hit, "{names:?}");
    }
}

#[test]
fn a_second_restore_step_hashes_with_the_files_the_first_one_put_in_place() {
    let (root, cache) = (checkout("two-root"), folder("two-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let first = StepSpec::parse(&args(&["first", "--deps", "api.json", "--outputs", "genA"])).unwrap();
    let second = StepSpec::parse(&args(&["second", "--deps", "genA", "--outputs", "genB"])).unwrap();
    let run = run_in(&root, Scope::Push, 1_000);

    // the first job: the second step reads files that the first step wrote, which are not there when the first restore runs
    let before = restore(&Ok(Worker::locked()), &second, &run, &store, &trust, &root);
    assert_eq!(before.reason, "the pattern genA matches no file");
    let one = restore(&Ok(Worker::locked()), &first, &run, &store, &trust, &root);
    put(&root, "genA/a.txt", "made from the api");
    assert!(save(&Ok(Worker::locked()), &one.record, &run, &store, Some(&signer)).unwrap().saved);
    let two = restore(&Ok(Worker::locked()), &second, &run, &store, &trust, &root);
    assert!(!two.hit && !two.key.is_empty());
    put(&root, "genB/b.txt", &format!("made from {}", read(&root, "genA/a.txt")));
    assert!(save(&Ok(Worker::locked()), &two.record, &run, &store, Some(&signer)).unwrap().saved);

    // the next job, a new checkout of the same files: the first restore puts genA in place, so the second finds its key
    let next = checkout("two-root-next");
    let run = StepRun { root: next.clone(), ..run };
    let one = restore(&Ok(Worker::locked()), &first, &run, &store, &trust, &next);
    assert!(one.hit, "{}", one.line);
    let two = restore(&Ok(Worker::locked()), &second, &run, &store, &trust, &next);
    assert!(two.hit, "{}", two.line);
    assert_eq!(read(&next, "genB/b.txt"), "made from made from the api");
}

#[test]
fn the_files_of_a_cargo_package_are_its_folder_the_packages_it_names_by_path_and_the_lock_and_toolchain_files() {
    let root = folder("cargo-root");
    put(&root, "Cargo.toml", "[workspace]\nmembers = [\"app\", \"lib\", \"helper\", \"other\"]\n[workspace.dependencies]\nlib = { path = \"lib\" }\n");
    put(&root, "Cargo.lock", "# lock");
    put(&root, "rust-toolchain.toml", "[toolchain]\nchannel = \"1.100.1\"\n");
    put(&root, "README.md", "readme");
    put(&root, "app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\nlib = { workspace = true }\nserde = \"1\"\n[build-dependencies]\nhelper = { path = \"../helper\" }\n");
    put(&root, "app/src/main.rs", "fn main() {}");
    put(&root, "app/build.rs", "fn main() {}");
    put(&root, "app/vendor/inner/Cargo.toml", "[package]\nname = \"inner\"\n");
    put(&root, "app/vendor/inner/src/lib.rs", "// a package inside app that app does not name");
    put(&root, "lib/Cargo.toml", "[package]\nname = \"lib\"\n");
    put(&root, "lib/src/lib.rs", "pub fn lib() {}");
    put(&root, "helper/Cargo.toml", "[package]\nname = \"helper\"\n");
    put(&root, "helper/src/lib.rs", "pub fn help() {}");
    put(&root, "other/Cargo.toml", "[package]\nname = \"other\"\n");
    put(&root, "other/src/lib.rs", "pub fn other() {}");

    let all = list_files(Worker::locked(), &root).unwrap();
    let files = cargo_files(Worker::locked(), &root, &all, "app").unwrap();
    let expected: BTreeSet<String> = [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "app/Cargo.toml",
        "app/src/main.rs",
        "app/build.rs",
        "lib/Cargo.toml",
        "lib/src/lib.rs",
        "helper/Cargo.toml",
        "helper/src/lib.rs",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(files, expected);
    assert_eq!(cargo_files(Worker::locked(), &root, &all, "lib").unwrap().len(), 5, "lib: its folder, the workspace manifest, the lock and the toolchain file");
    assert!(cargo_files(Worker::locked(), &root, &all, "nope").unwrap_err().contains("no package of that name"));

    // the key follows a source of a path dependency and leaves the other packages alone
    let deps = vec!["cargo:app".to_string()];
    let before = dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap();
    put(&root, "other/src/lib.rs", "pub fn other() { changed() }");
    put(&root, "app/vendor/inner/src/lib.rs", "// changed");
    assert_eq!(dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap(), before);
    put(&root, "lib/src/lib.rs", "pub fn lib() { changed() }");
    assert_ne!(dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap(), before);
    let before = dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap();
    put(&root, "Cargo.lock", "# another lock");
    assert_ne!(dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap(), before);
    let before = dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap();
    put(&root, "rust-toolchain.toml", "[toolchain]\nchannel = \"1.101.0\"\n");
    assert_ne!(dep_hashes(&Ok(Worker::locked()), &root, &deps, &[]).unwrap(), before);
    // the output folder of the step is left out also under a package
    let outputs = vec!["app/src".to_string()];
    let without = dep_hashes(&Ok(Worker::locked()), &root, &deps, &outputs).unwrap();
    assert!(without.iter().all(|(p, _)| !p.starts_with("app/src")));
}

#[test]
fn git_lists_the_tracked_and_the_untracked_files_and_leaves_out_the_ignored_and_the_deleted_ones() {
    let root = folder("git-root");
    let git = |args: &[&str]| {
        let status = Command::new("git").arg("-C").arg(&root).args(args).status().expect("git runs");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    put(&root, ".gitignore", "ignored/\n");
    put(&root, "a.txt", "tracked");
    put(&root, "gone.txt", "tracked, then deleted");
    put(&root, "sub/c.txt", "untracked");
    put(&root, "ignored/b.txt", "ignored");
    git(&["add", "a.txt", "gone.txt"]);
    fs::remove_file(root.join("gone.txt")).unwrap();
    assert_eq!(list_files(Worker::locked(), &root).unwrap(), [".gitignore", "a.txt", "sub/c.txt"]);
    let spec = StepSpec::parse(&args(&["list", "--deps", "sub", "--deps", "a.txt", "--outputs", "out"])).unwrap();
    let deps = dep_hashes(&Ok(Worker::locked()), &root, &spec.deps, &spec.outputs).unwrap();
    assert_eq!(deps.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["a.txt", "sub/c.txt"]);
}

/// Left out without a word, a change in such a file alone would bring back the result of before.
#[cfg(unix)]
#[test]
fn a_step_with_a_file_whose_name_cannot_be_written_down_has_no_kept_result() {
    let root = folder("odd-names");
    put(&root, "a.txt", "one");
    put(&root, "sub/line\nbreak.txt", "two");
    assert_eq!(dep_hashes(&Ok(Worker::locked()), &root, &["a.txt".to_string()], &[]).unwrap().len(), 1);
    let why = dep_hashes(&Ok(Worker::locked()), &root, &["a.txt".to_string(), "sub".to_string()], &[]).unwrap_err();
    assert!(why.contains("sub/line\\nbreak.txt"), "{why}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf_8_is_told_with_and_without_git() {
    let root = folder("odd-bytes");
    let odd = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"out/\xff.txt");
    put(&root, "a.txt", "one");
    put(&root, "out/b.txt", "two");
    fs::write(root.join(odd), "three").unwrap();
    for git in ["there is none", "there is one"] {
        let why = list_files(Worker::locked(), &root).unwrap_err();
        assert!(why.contains("\\xff.txt"), "{git}: {why}");
        assert!(Command::new("git").arg("-C").arg(&root).args(["init", "-q"]).status().unwrap().success());
    }
    let why = collect_outputs(Worker::locked(), &root, &["out".to_string()]).unwrap_err();
    assert!(why.contains("\\xff.txt"), "{why}");
}

#[test]
fn a_run_line_is_recognized_when_it_stands_alone_and_in_plain_words() {
    let restore_line = recognize("azci cache step restore codegen --deps api.json --deps 'doc/**' --outputs gen --bust \"v 2\"").unwrap().unwrap();
    let StepLine::Restore(spec) = restore_line else { panic!("a restore line") };
    assert_eq!((spec.name.as_str(), spec.deps.as_slice(), spec.outputs.as_slice(), spec.bust.as_str()), ("codegen", &["api.json".to_string(), "doc/**".to_string()][..], &["gen".to_string()][..], "v 2"));
    assert_eq!(recognize("azci cache step save codegen").unwrap().unwrap(), StepLine::Save("codegen".to_string()));
    assert_eq!(recognize("# the cache\n\n/usr/local/bin/azci cache step save codegen\n").unwrap().unwrap(), StepLine::Save("codegen".to_string()));
    assert!(recognize("cargo build --release").is_none());
    assert!(recognize("azci run job.yml").is_none());
    assert!(recognize("echo start\nazci cache step save codegen").unwrap().unwrap_err().contains("only command of its step"));
    for line in [
        "azci cache step restore codegen --deps $DIR --outputs gen",
        "azci cache step restore codegen --deps \"${{ x }}\" --outputs gen",
        "azci cache step restore codegen --deps api.json --outputs gen | tee log",
        "azci cache step restore codegen --deps api.json --outputs gen && make",
        "azci cache step restore codegen --deps api.json --outputs gen; make",
        "azci cache step restore codegen --deps 'api.json --outputs gen",
    ] {
        assert!(recognize(line).unwrap().is_err(), "{line}");
    }
    assert!(recognize("azci cache step list").unwrap().unwrap_err().contains("list and drop run in a terminal"));
    assert!(recognize("azci cache step save").unwrap().is_err());
    assert!(recognize("azci cache step save a b").unwrap().is_err());
    assert!(recognize("azci cache step restore codegen --deps api.json").unwrap().unwrap_err().contains("--outputs"));
}

#[test]
fn the_arguments_of_a_step_are_checked_for_names_paths_numbers_and_repeats() {
    let ok = StepSpec::parse(&args(&["codegen", "--deps", "./api.json", "--deps", "cargo:azul-doc", "--deps", "doc/", "--outputs", "gen/", "--outputs", "gen", "--outputs", "docs-out", "--volatile", "gen/*.log"])).unwrap();
    assert_eq!(ok.deps, ["api.json", "cargo:azul-doc", "doc"]);
    assert_eq!(ok.outputs, ["docs-out", "gen"], "sorted, and a path once");
    assert_eq!(ok.volatile, ["gen/*.log"]);
    assert_eq!(ok.max_bytes, DEFAULT_MAX_BYTES);
    let named = |list: &[&str]| StepSpec::parse(&args(list)).unwrap_err();
    assert!(named(&["--deps", "a", "--outputs", "b"]).contains("which step"));
    assert!(named(&["bad name", "--deps", "a", "--outputs", "b"]).contains("no step name"));
    assert!(named(&["a", "b", "--deps", "a", "--outputs", "b"]).contains("second word"));
    assert!(named(&["a", "--outputs", "b"]).contains("--deps"));
    assert!(named(&["a", "--deps", "x"]).contains("--outputs"));
    assert!(named(&["a", "--deps", "../x", "--outputs", "b"]).contains("leaves the checkout"));
    assert!(named(&["a", "--deps", "/etc", "--outputs", "b"]).contains("no path below the checkout"));
    assert!(named(&["a", "--deps", "x", "--outputs", "b/*"]).contains("no path below the checkout"));
    assert!(named(&["a", "--deps", "cargo:", "--outputs", "b"]).contains("package name"));
    assert!(named(&["a", "--deps", "x", "--outputs", "b", "--max-mb", "ten"]).contains("no number of mebibytes"));
    assert!(named(&["a", "--deps", "x", "--outputs", "b", "--bust"]).contains("needs a value"));
    assert!(named(&["a", "--deps", "x", "--outputs", "b", "--bust", "two\nlines"]).contains("one short line"));
    assert!(named(&["a", "--deps", "x", "--outputs", "b", "--mystery", "1"]).contains("not a flag"));
    let limits = |mb: &str| StepSpec::parse(&args(&["a", "--deps", "x", "--outputs", "b", "--max-mb", mb])).unwrap().max_bytes;
    assert_eq!((limits("5"), limits("0"), limits("99999")), (5 << 20, 1 << 20, 1 << 30));
    assert!(valid_name("a-b_c.1") && !valid_name("") && !valid_name("-a") && !valid_name("a/b") && !valid_name(&"a".repeat(65)));
}

#[test]
fn the_scope_of_a_run_comes_from_the_event_and_the_ref() {
    let protected = protected_from(None);
    for (event, git_ref, scope) in [
        ("push", "refs/heads/main", Scope::Push),
        ("push", "refs/heads/master", Scope::Push),
        ("push", "refs/tags/v1.2.0", Scope::Push),
        ("workflow_dispatch", "refs/heads/main", Scope::Push),
        ("push", "refs/heads/feature-x", Scope::Pr),
        ("pull_request", "refs/heads/main", Scope::Pr),
        ("pull_request", "refs/pull/7/merge", Scope::Pr),
        ("", "", Scope::Pr),
    ] {
        assert_eq!(scope_of(event, git_ref, &protected), scope, "{event} {git_ref}");
    }
    let own = protected_from(Some("refs/heads/release/*, refs/heads/main"));
    assert_eq!(own, ["refs/heads/release/*", "refs/heads/main"]);
    assert_eq!(scope_of("push", "refs/heads/release/1.0", &own), Scope::Push);
    assert_eq!(scope_of("push", "refs/heads/master", &own), Scope::Pr);
    assert_eq!(Scope::parse("push").unwrap(), Scope::Push);
    assert!(Scope::parse("fork").is_err());
}

#[test]
fn an_archive_holds_files_in_frames_of_one_megabyte_and_a_cut_archive_is_refused() {
    let (root, scratch) = (folder("archive-root"), folder("archive-scratch"));
    let big = noise((3 << 20) + 17, 11);
    fs::write(root.join("big.bin"), &big).unwrap();
    put(&root, "empty.txt", "");
    put(&root, "dir/b.txt", "text text text text text text text text");
    let info = |path: &str| {
        let full = root.join(path);
        FileInfo { path: path.to_string(), hash: cache::file_id(HashRole::Content, &full).unwrap(), size: fs::metadata(&full).unwrap().len(), mode: 0o644 }
    };
    let files = vec![info("big.bin"), info("dir/b.txt"), info("empty.txt")];
    let archive = scratch.join("a.azs");
    write_archive(&root, &files, fs::File::create(&archive).unwrap(), &mut |_| {}).unwrap();
    let entry = StepEntry {
        name: "codegen".to_string(),
        repo: "acme/widgets".to_string(),
        scope: Scope::Push,
        platform: "p".to_string(),
        bust: String::new(),
        key: "1-abcdef0123456789".to_string(),
        saved_s: 1,
        signer: "s".to_string(),
        outputs: vec!["big.bin".to_string()],
        archive: "1-abcdef0123456789".to_string(),
        archive_bytes: 0,
        deps: Vec::new(),
        files: files.clone(),
        verified: 0,
        bad: false,
        sig: "00".to_string(),
    };
    let out = folder("archive-out");
    unpack(&archive, &out, &entry, &mut |_| {}).unwrap();
    assert_eq!(fs::read(out.join("big.bin")).unwrap(), big);
    assert_eq!(read(&out, "dir/b.txt"), "text text text text text text text text");
    assert!(out.join("empty.txt").is_file());
    // a file that is not what the entry lists
    let mut wrong = entry.clone();
    wrong.files[1].hash = "1-0000000000000000".to_string();
    let keep1 = folder("archive-out2");
    assert!(unpack(&archive, &keep1, &wrong, &mut |_| {}).unwrap_err().contains("does not match its hash"));
    let mut other_name = entry.clone();
    other_name.files.swap(0, 1);
    let keep2 = folder("archive-out3");
    assert!(unpack(&archive, &keep2, &other_name, &mut |_| {}).unwrap_err().contains("where the entry lists"));
    // cut
    let length = fs::metadata(&archive).unwrap().len();
    fs::OpenOptions::new().write(true).open(&archive).unwrap().set_len(length - 10).unwrap();
    let keep3 = folder("archive-out4");
    assert!(unpack(&archive, &keep3, &entry, &mut |_| {}).is_err());
    // not an archive
    fs::write(&archive, b"ZIP!").unwrap();
    let keep4 = folder("archive-out5");
    assert!(unpack(&archive, &keep4, &entry, &mut |_| {}).unwrap_err().contains("another format"));
}

#[test]
fn an_entry_text_reads_back_as_it_was_written_and_a_forged_path_is_refused() {
    let (root, cache) = (checkout("text-root"), folder("text-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let run = run_in(&root, Scope::Push, 1_000);
    assert!(job(&codegen(), &run, &store, &trust, &signer).1.unwrap().saved);
    let entry = store.list().unwrap().remove(0);
    assert_eq!(StepEntry::parse(&entry.to_text()).unwrap(), entry);
    assert!(entry.to_text().starts_with("azci-step-entry 1\nname codegen\nrepo acme/widgets\nscope push\n"));
    // the counters are outside of the signed text
    let counted = StepEntry { verified: 4, bad: true, ..entry.clone() };
    assert_eq!(counted.signed_text(), entry.signed_text());
    let forged = entry.to_text().replace("gen/api.txt", "../api.txt");
    assert!(StepEntry::parse(&forged).unwrap_err().contains("no path below the checkout"));
    assert!(StepEntry::parse("azci-step-entry 2\n").is_err());
    let record = Record { deps: Some(vec![("api.json".to_string(), "h1".to_string())]), ..Record::new(&codegen()) };
    record.write(&cache, &root).unwrap();
    assert_eq!(Record::take(&cache, &root, "codegen").unwrap(), record);
    assert!(Record::take(&cache, &root, "codegen").unwrap_err().contains("no record of step codegen"), "a record is for one save");
}

#[test]
fn a_machine_keeps_the_newest_three_entries_of_a_step_and_drop_removes_the_rest() {
    let (root, cache) = (checkout("keep-root"), folder("keep-cache"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    for round in 0..5u64 {
        put(&root, "api.json", &format!("{{\"version\":{}}}", round + 10));
        let run = run_in(&root, Scope::Push, 1_000 + round);
        let _ = fs::remove_dir_all(root.join("gen"));
        assert!(job(&spec, &run, &store, &trust, &signer).1.unwrap().saved);
    }
    let kept = store.list().unwrap();
    assert_eq!(kept.iter().map(|e| e.saved_s).collect::<Vec<_>>(), [1004, 1003, 1002]);
    assert_eq!(store.newest("acme/widgets", "codegen", Scope::Push).unwrap().unwrap().saved_s, 1004);
    assert!(store.newest("acme/widgets", "codegen", Scope::Pr).unwrap().is_none());
    assert!(store.newest("acme/gadgets", "codegen", Scope::Push).unwrap().is_none());
    assert_eq!(store.remove("acme/widgets", "codegen", Some(Scope::Pr)).unwrap(), 0);
    assert_eq!(store.remove("acme/widgets", "codegen", None).unwrap(), 3);
    assert!(store.list().unwrap().is_empty());
    assert!(store.entry(Scope::Push, "../x").is_err(), "a key is checked before it becomes a path");
}

/// A store of a peer: it answers from a folder of its own, and counts what it was asked for.
struct Peer {
    inner: LocalStepStore,
}

impl StepStore for Peer {
    fn entry(&self, scope: Scope, key: &str) -> Result<Option<StepEntry>, String> {
        self.inner.entry(scope, key)
    }
    fn archive(&self, scope: Scope, key: &str, scratch: &Path) -> Result<PathBuf, String> {
        let from = self.inner.archive(scope, key, scratch)?;
        fs::create_dir_all(scratch).map_err(|e| e.to_string())?;
        let copy = scratch.join(format!("peer-{}.azs", short(key)));
        fs::copy(from, &copy).map_err(|e| e.to_string())?;
        Ok(copy)
    }
    fn put(&self, entry: &StepEntry, archive: &Path) -> Result<(), String> {
        self.inner.put(entry, archive)
    }
    fn newest(&self, repo: &str, name: &str, scope: Scope) -> Result<Option<StepEntry>, String> {
        self.inner.newest(repo, name, scope)
    }
    fn list(&self) -> Result<Vec<StepEntry>, String> {
        self.inner.list()
    }
    fn remove(&self, repo: &str, name: &str, scope: Option<Scope>) -> Result<usize, String> {
        self.inner.remove(repo, name, scope)
    }
    fn mark(&self, scope: Scope, key: &str, verified_add: u32, bad: bool) -> Result<(), String> {
        self.inner.mark(scope, key, verified_add, bad)
    }
    fn keeps(&self, scope: Scope, key: &str) -> bool {
        self.inner.keeps(scope, key)
    }
    fn scratch(&self) -> PathBuf {
        self.inner.scratch()
    }
}

#[test]
fn a_second_node_restores_from_a_peer_and_keeps_the_entry_on_its_own_machine() {
    let (root_a, cache_a) = (checkout("peer-root-a"), folder("peer-cache-a"));
    let (root_b, cache_b) = (checkout("peer-root-b"), folder("peer-cache-b"));
    let signing = Signing::generate().unwrap();
    let list = Pool::new(1, 0, &[signing.verify_keys()]);
    let signer = NodeSigner::new(signing);
    let trust_a = ListTrust::new(None, Err("no list".to_string()));
    let spec = codegen();
    let run_a = run_in(&root_a, Scope::Push, 1_000);
    let store_a = LocalStepStore::open(&cache_a);
    let restored = restore(&Ok(Worker::locked()), &spec, &run_a, &store_a, &trust_a, &root_a);
    long_step(&root_a);
    assert!(save(&Ok(Worker::locked()), &restored.record, &run_a, &store_a, Some(&signer)).unwrap().saved);

    let own_b = Signing::generate().unwrap();
    let trust_b = ListTrust::new(Some(own_b.verify_keys()), Ok(list));
    let chain = ChainStepStore::open(&cache_b, vec![Box::new(Peer { inner: LocalStepStore::open(&cache_a) })]);
    let run_b = run_in(&root_b, Scope::Push, 2_000);
    assert!(!chain.keeps(Scope::Push, &restored.key));
    let used = restore(&Ok(Worker::locked()), &spec, &run_b, &chain, &trust_b, &root_b);
    assert!(used.hit, "{}", used.line);
    assert_eq!(snapshot(&root_b, "gen"), snapshot(&root_a, "gen"));
    assert!(chain.keeps(Scope::Push, &restored.key), "the entry is on the machine of B after the restore");
    // the peer is gone: B still restores
    fs::remove_dir_all(root_b.join("gen")).unwrap();
    let alone = ChainStepStore::open(&cache_b, Vec::new());
    assert!(restore(&Ok(Worker::locked()), &spec, &run_b, &alone, &trust_b, &root_b).hit);
}

#[test]
fn the_command_restores_saves_lists_and_drops_for_a_terminal() {
    let (root, cache, home) = (checkout("command-root"), folder("command-cache"), folder("command-home"));
    cache_trust::create_sign_key(&home.join("sign").join("cache-sign.key")).unwrap();
    let env: Vec<(String, String)> = [
        ("GITHUB_REPOSITORY", "acme/widgets".to_string()),
        ("GITHUB_EVENT_NAME", "push".to_string()),
        ("GITHUB_REF", "refs/heads/main".to_string()),
        ("AZCI_MESH_HOME", home.display().to_string()),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.clone()))
    .collect();
    let root_text = root.display().to_string();
    let restore_args = args(&["restore", "codegen", "--deps", "api.json", "--deps", "doc", "--outputs", "gen", "--root", root_text.as_str()]);
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &restore_args).unwrap(), 0);
    long_step(&root);
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &args(&["save", "codegen", "--root", root_text.as_str()])).unwrap(), 0);
    let store = LocalStepStore::open(&cache);
    assert_eq!(store.list().unwrap().len(), 1);
    fs::remove_dir_all(root.join("gen")).unwrap();
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &restore_args).unwrap(), 0);
    assert_eq!(read(&root, "gen/sub/deep.bin"), "deep");
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &args(&["list"])).unwrap(), 0);
    assert!(command(&Ok(Worker::locked()), &cache, &env, &args(&["save", "unknown", "--root", root_text.as_str()])).unwrap_err().contains("no record of step unknown"));
    assert!(command(&Ok(Worker::locked()), &cache, &env, &args(&["mystery"])).is_err());
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &args(&["drop", "codegen", "--scope", "pr", "--root", root_text.as_str()])).unwrap(), 0);
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &args(&["drop", "codegen", "--root", root_text.as_str()])).unwrap(), 0);
    assert!(store.list().unwrap().is_empty());
    // a machine without a key file reads the cache and saves no entry
    let bare: Vec<(String, String)> = env.iter().filter(|(k, _)| k != "AZCI_MESH_HOME").cloned().collect();
    let empty_home = folder("command-empty-home");
    let bare = [bare, vec![("AZCI_MESH_HOME".to_string(), empty_home.display().to_string())]].concat();
    assert_eq!(command(&Ok(Worker::locked()), &cache, &bare, &restore_args).unwrap(), 0);
    long_step(&root);
    assert_eq!(command(&Ok(Worker::locked()), &cache, &bare, &args(&["save", "codegen", "--root", root_text.as_str()])).unwrap(), 0);
    assert!(store.list().unwrap().is_empty());
}

/// A pull request commits the link `.azci-step-codegen -> ../.zshrc`, and the person types the two commands in that checkout.
#[cfg(unix)]
#[test]
fn the_step_command_writes_no_note_through_a_link_of_the_checkout() {
    let (root, cache, home) = (checkout("note-root"), folder("note-cache"), folder("note-home"));
    let theirs = home.join("zshrc");
    fs::write(&theirs, "export A=1\n").unwrap();
    std::os::unix::fs::symlink(&theirs, root.join(".azci-step-codegen")).unwrap();
    let root_text = root.display().to_string();
    let restore_args = args(&["restore", "codegen", "--deps", "api.json", "--outputs", "gen", "--root", root_text.as_str()]);
    let _ = command(&Ok(Worker::locked()), &cache, &[], &restore_args);
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "export A=1\n");
}

/// The build between `restore` and `save` runs as the same user and can write the note anew: `save` signs an entry for the repository of its own run.
#[test]
fn a_changed_note_gives_no_entry_for_another_repository() {
    let (root, cache, home) = (checkout("forged-root"), folder("forged-cache"), folder("forged-home"));
    cache_trust::create_sign_key(&home.join("sign").join("cache-sign.key")).unwrap();
    let env: Vec<(String, String)> = [
        ("GITHUB_REPOSITORY", "acme/widgets".to_string()),
        ("GITHUB_EVENT_NAME", "pull_request".to_string()),
        ("GITHUB_REF", "refs/pull/7/merge".to_string()),
        ("AZCI_MESH_HOME", home.display().to_string()),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.clone()))
    .collect();
    let root_text = root.display().to_string();
    let save_args = args(&["save", "codegen", "--root", root_text.as_str()]);
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &args(&["restore", "codegen", "--deps", "api.json", "--outputs", "gen", "--root", root_text.as_str()])).unwrap(), 0);
    long_step(&root);
    let note = Record::file(&cache, &root, "codegen").unwrap();
    let text = fs::read_to_string(&note).unwrap();
    for (what, with) in [("{", "{\"repo\":\"other/project\","), ("{", "{\"scope\":\"push\","), ("\"bust\":\"\"", "\"bust\":\"x\\nscope push\""), ("\"gen\"", "\"../gen\"")] {
        let changed = text.replacen(what, with, 1);
        assert_ne!(changed, text, "{what}");
        fs::write(&note, &changed).unwrap();
        assert!(command(&Ok(Worker::locked()), &cache, &env, &save_args).is_err(), "{changed}");
    }
    let store = LocalStepStore::open(&cache);
    assert!(store.list().unwrap().is_empty());
    fs::write(&note, &text).unwrap();
    assert_eq!(command(&Ok(Worker::locked()), &cache, &env, &save_args).unwrap(), 0);
    let entries = store.list().unwrap();
    // the entry is for this pull request alone, another one finds nothing under its own name
    let of_this_one = format!("acme/widgets{OF_REF}{}", KeptFor::Pull("refs/pull/7/merge".to_string()).folder().display());
    assert_eq!(entries.iter().map(|e| (e.repo.as_str(), e.scope)).collect::<Vec<_>>(), [(of_this_one.as_str(), Scope::Pr)]);
}

#[test]
fn the_help_of_the_step_command_takes_the_flags_of_a_line_and_repeats_of_a_flag() {
    use crate::cache_help::{find, validate};
    let row = find("step").expect("the row of step");
    assert!(row.flag("--deps").is_some() && row.flag("--outputs").is_some() && row.flag("--bust").is_some() && row.flag("--max-mb").is_some());
    validate("step", &args(&["restore", "codegen", "--deps", "api.json", "--deps", "doc", "--outputs", "gen", "--bust", "v2"])).unwrap();
    validate("step", &args(&["save", "codegen"])).unwrap();
    validate("step", &args(&["list"])).unwrap();
    validate("step", &args(&["drop", "codegen", "--scope", "pr"])).unwrap();
    assert!(validate("step", &args(&["restore", "codegen", "--mystery", "1"])).is_err());
    assert!(validate("step", &args(&[])).is_err());
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_in_the_checkout_does_not_send_the_restore_outside_the_checkout() {
    let (root, cache, outside) = (checkout("link-root"), folder("link-cache"), folder("link-outside"));
    let (signer, trust) = node();
    let store = LocalStepStore::open(&cache);
    let spec = codegen();
    let run = run_in(&root, Scope::Push, 1_000);
    let (first, _) = job(&spec, &run, &store, &trust, &signer);
    assert!(!first.hit);
    // a pull request commits gen/sub as a link to a folder outside of the checkout
    fs::remove_dir_all(root.join("gen")).unwrap();
    fs::create_dir_all(root.join("gen")).unwrap();
    std::os::unix::fs::symlink(&*outside, root.join("gen/sub")).unwrap();
    let second = restore(&Ok(Worker::locked()), &spec, &run, &store, &trust, &root);
    assert!(!second.hit, "{}", second.line);
    assert!(second.reason.contains("symbolic link"), "{}", second.reason);
    assert!(fs::read_dir(&*outside).unwrap().next().is_none(), "the restore wrote below the link");
}

#[cfg(unix)]
#[test]
fn a_step_entry_is_signed_by_the_signer_process_and_believed_for_its_public_keys() {
    let base = folder("step-signer");
    let socket = base.join("run").join("signer.sock");
    if socket.as_os_str().len() > 100 {
        leave_out(Needs::ShortPath, &format!("{} is too long for a unix socket", socket.display()));
        return;
    }
    let signing = Signing::generate().unwrap();
    let id = signing.key_id().to_string();
    let served = socket.clone();
    std::thread::spawn(move || {
        let _ = crate::cache_signer::serve(&served, &signing, crate::cache_signer::Askers::SameUser);
    });
    for _ in 0..200 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let signer = NodeSigner::remote(crate::cache_signer::Remote::new(socket)).unwrap();
    assert_eq!(signer.key_id(), id);
    let keys = signer.verify_keys().unwrap();
    let sig = signer.sign(b"a step entry").unwrap();
    cache_trust::check_bytes(&keys, DOMAIN_STEP, b"a step entry", &sig).unwrap();
    // the key of the signer is the key this node vouches for
    let trust = ListTrust::new(Some(keys), Err("no pool list".to_string()));
    assert!(trust.keys(&id).is_ok());
}

#[cfg(unix)]
#[test]
fn an_output_or_a_manifest_behind_a_link_is_not_read() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-step-behind-{}", std::process::id())));
    let (work, outside) = (root.join("work"), root.join("outside"));
    fs::create_dir_all(work.join("x")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("Cargo.toml"), "//registry/:_authToken=hush-hush").unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), work.join("x/s")).unwrap();
    for path in ["x/s", "x/s/", "x/s/Cargo.toml"] {
        assert!(collect_outputs(Worker::locked(), &work, &[path.to_string()]).unwrap_err().contains("is a link"), "{path}");
    }
    let why = manifests_of(Worker::locked(), &work, &["x/s/Cargo.toml".to_string()]).unwrap_err();
    assert!(why.contains("through a link") && !why.contains("hush-hush"), "{why}");
    // a key that is made of a file of the person says what is in it
    let hash = |path: &str| Worker::locked().look(&work, &[path.to_string()], Digest::OfSource, 1 << 20);
    assert!(hash("x/s/Cargo.toml").unwrap_err().contains("is a link"));
    // the link itself is a dependency: it is what it names
    assert!(matches!(hash("x/s").unwrap()[..], [What::Link { .. }]));
}

#[test]
fn two_files_of_an_archive_that_are_one_on_this_disk_are_refused_with_both_names() {
    let bed = Scratch::for_test("step-two-names");
    let (from, out) = (bed.join("from"), bed.join("out"));
    fs::create_dir(&from).unwrap();
    let files: Vec<FileInfo> = ["Read.me", "read.me"]
        .into_iter()
        .map(|name| {
            fs::write(from.join(name), "the same text").unwrap();
            FileInfo { path: name.to_string(), hash: cache::file_id(HashRole::Content, &from.join(name)).unwrap(), size: 13, mode: 0o644 }
        })
        .collect();
    let archive = bed.join("a.azs");
    write_archive(&from, &files, fs::File::create(&archive).unwrap(), &mut |_| {}).unwrap();
    let entry = StepEntry::parse(&format!("{ENTRY_LABEL}\nname a\nkey 1-abcdef0123456789\narchive 1-abcdef0123456789 1\nsigner s\nsig 00\n")).unwrap();
    match unpack(&archive, &out, &StepEntry { files, ..entry }, &mut |_| {}) {
        Ok(()) => assert_eq!(fs::read_dir(&out).unwrap().count(), 2),
        Err(why) => assert!(why.contains("\"Read.me\" and \"read.me\""), "{why}"),
    }
}

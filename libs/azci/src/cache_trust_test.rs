//! Signed entries, the pool list, the quorum and the refusals, with a store that stands for the internet: it is not trusted,
//! so everything it answers is judged before a file is written here.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use serde_json::{json, Value};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::cache::{blob_id, id_of, CacheStore, ChainStore, LocalStore, Meta, Output, Place, Producer};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-trust-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn key_of(text: &str) -> String {
    id_of(HashRole::Id, &[text.as_bytes()])
}

fn unsigned(crate_name: &str, key: &str, data: &[u8]) -> Entry {
    Entry {
        key: key.to_string(),
        crate_name: crate_name.to_string(),
        version: "1.2.3".to_string(),
        target: "x86_64-unknown-linux-gnu".to_string(),
        toolchain: String::new(),
        meta: Meta::default(),
        signer: None,
        scope: POOL_SCOPE.to_string(),
        producer: Producer {
            azci: "test".to_string(),
            rustc: "rustc 1.100.1".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            node: "local".to_string(),
            at_s: 7,
        },
        outputs: vec![Output { name: format!("lib{crate_name}.rlib"), blob: blob_id(data), size: data.len() as u64 }],
        stderr: "warning: unused\n".to_string(),
        compile_ms: 1500,
        verified: 0,
        bad: false,
        ecosystem: crate::cache::RUST.to_string(),
        action: String::new(),
        lane: String::new(),
    }
}

/// What the internet answers: the entries it holds for any key, the files in a folder, and a flag that flips a byte of
/// every file it sends.
struct Internet {
    files: LocalStore,
    entries: Vec<Entry>,
    flip: bool,
    _folder: Scratch,
}

impl CacheStore for Internet {
    fn label(&self) -> String {
        "cache.test".to_string()
    }

    fn place(&self) -> Place {
        Place::Internet
    }

    fn entry(&self, _key: &str) -> Result<Option<Entry>, String> {
        Ok(self.entries.first().cloned())
    }

    fn entries(&self, _key: &str) -> Result<Vec<Entry>, String> {
        Ok(self.entries.clone())
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.files.blob(id)?.map(|mut data| {
            if self.flip {
                data[0] ^= 1;
            }
            data
        }))
    }
}

/// A node of the owner that answers over ssh.
struct OwnerNode(Internet);

impl CacheStore for OwnerNode {
    fn label(&self) -> String {
        "node.test".to_string()
    }

    fn place(&self) -> Place {
        Place::Machine
    }

    fn entry(&self, key: &str) -> Result<Option<Entry>, String> {
        self.0.entry(key)
    }

    fn entries(&self, key: &str) -> Result<Vec<Entry>, String> {
        self.0.entries(key)
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        self.0.blob(id)
    }
}

struct World {
    key: String,
    data: Vec<u8>,
    release: Signing,
    writers: Vec<Signing>,
}

fn world(name: &str, writers: usize) -> World {
    World {
        key: key_of(name),
        data: format!("the bytes of {name}").into_bytes(),
        release: Signing::generate().unwrap(),
        writers: (0..writers).map(|_| Signing::generate().unwrap()).collect(),
    }
}

impl World {
    fn pool(&self, of: &[&Signing]) -> Pool {
        Pool::new(1, 100, &of.iter().map(|s| s.verify_keys()).collect::<Vec<_>>())
    }

    fn signed_by(&self, who: &Signing) -> Entry {
        sign_entry(who, &self.key, &unsigned("dep", &self.key, &self.data)).unwrap()
    }

    fn internet(&self, name: &str, entries: Vec<Entry>, flip: bool) -> Internet {
        let keep1 = folder(&format!("{name}-files"));
        let files = LocalStore::open(&keep1, 1 << 30).unwrap();
        files.put_blob(&blob_id(&self.data), &self.data).unwrap();
        Internet { files, entries, flip, _folder: keep1 }
    }

    /// A chain that stops at a refusal (strict), over the internet.
    fn chain(&self, name: &str, internet: Internet, pool: Pool, quorum: usize) -> Held<ChainStore> {
        let keep2 = folder(&format!("{name}-here"));
        let local = LocalStore::open(&keep2, 1 << 30).unwrap();
        Held::new(ChainStore::new(local, vec![Box::new(internet)], true).with_trust(Trust::new(quorum, None, Ok(pool))), keep2)
    }
}

fn no_file_written(chain: &ChainStore) {
    assert_eq!(chain.local.keys(), Vec::<String>::new());
    assert_eq!(chain.local.usage().blobs, 0);
}

#[test]
fn a_signed_entry_is_used_and_kept_here_with_its_signature() {
    let w = world("signed", 1);
    let entry = w.signed_by(&w.writers[0]);
    let chain = w.chain("signed", w.internet("signed", vec![entry.clone()], false), w.pool(&[&w.writers[0]]), 1);
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.entry, entry);
    assert_eq!(found.blobs, vec![w.data.clone()]);
    assert_eq!(found.from, "cache.test");
    // the second time it is here, and what is kept is the signed entry
    let again = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(again.from, "local");
    assert_eq!(again.entry.signer, entry.signer);
}

#[test]
fn a_blob_changed_on_the_way_is_refused_with_the_key_id_and_no_file_is_written() {
    let w = world("tampered-blob", 1);
    let entry = w.signed_by(&w.writers[0]);
    let chain = w.chain("tampered-blob", w.internet("tampered-blob", vec![entry], true), w.pool(&[&w.writers[0]]), 1);
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check blob digest") && why.contains(w.writers[0].key_id()), "{why}");
    no_file_written(&chain);
}

#[test]
fn an_entry_changed_after_it_was_signed_is_refused_with_the_key_id() {
    let w = world("tampered-entry", 1);
    let mut entry = w.signed_by(&w.writers[0]);
    // the same file under another name, a shorter compile time: the signature covers both
    entry.compile_ms = 1;
    let chain = w.chain("tampered-entry", w.internet("tampered-entry", vec![entry], false), w.pool(&[&w.writers[0]]), 1);
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check signature") && why.contains(w.writers[0].key_id()), "{why}");
    no_file_written(&chain);
}

#[test]
fn a_key_outside_the_pool_list_is_refused_with_its_id() {
    let w = world("outside", 2);
    let entry = w.signed_by(&w.writers[1]);
    let chain = w.chain("outside", w.internet("outside", vec![entry], false), w.pool(&[&w.writers[0]]), 1);
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check signer") && why.contains(w.writers[1].key_id()), "{why}");
    assert!(!why.contains(w.writers[0].key_id()), "{why}");
    no_file_written(&chain);
}

#[test]
fn an_entry_without_a_signature_is_refused() {
    let w = world("unsigned", 1);
    let entry = unsigned("dep", &w.key, &w.data);
    let chain = w.chain("unsigned", w.internet("unsigned", vec![entry], false), w.pool(&[&w.writers[0]]), 1);
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check signature") && why.contains("no signature"), "{why}");
    no_file_written(&chain);
}

#[test]
fn with_no_pool_list_no_entry_from_the_internet_is_used() {
    let w = world("no-list", 1);
    let entry = w.signed_by(&w.writers[0]);
    let keep3 = folder("no-list-here");
    let local = LocalStore::open(&keep3, 1 << 30).unwrap();
    let chain = ChainStore::new(local, vec![Box::new(w.internet("no-list", vec![entry], false))], true);
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check pool list") && why.contains("no pool list"), "{why}");
    no_file_written(&chain);
}

#[test]
fn one_signer_is_not_enough_when_two_are_asked_for_and_two_that_agree_are() {
    let w = world("quorum", 2);
    let (a, b) = (w.signed_by(&w.writers[0]), w.signed_by(&w.writers[1]));
    let pool = Pool::with_hosts(1, 100, &[(w.writers[0].verify_keys(), Some("vps1")), (w.writers[1].verify_keys(), Some("vps2"))]);
    let single = w.chain("quorum-one", w.internet("quorum-one", vec![a.clone()], false), pool.clone(), 2);
    let why = single.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check quorum") && why.contains("1 of 2"), "{why}");
    no_file_written(&single);
    // the same signer twice counts once
    let twice = w.chain("quorum-twice", w.internet("quorum-twice", vec![a.clone(), a.clone()], false), pool.clone(), 2);
    assert!(twice.find(&w.key, POOL_SCOPE).unwrap_err().contains("check quorum"));
    // two signers that made the same files are enough
    let both = w.chain("quorum-both", w.internet("quorum-both", vec![a, b], false), pool.clone(), 2);
    let found = both.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert!(!found.entry.bad);
    assert_eq!(found.blobs, vec![w.data.clone()]);
    // a quorum of 1 takes the single signer
    let one = w.chain("quorum-solo", w.internet("quorum-solo", vec![w.signed_by(&w.writers[1])], false), pool, 1);
    assert!(one.find(&w.key, POOL_SCOPE).unwrap().is_some());
}

#[test]
fn two_signers_that_disagree_make_the_key_bad_and_neither_entry_is_used() {
    let w = world("disagree", 2);
    let a = w.signed_by(&w.writers[0]);
    // the second writer made other bytes for the same key
    let other = b"different bytes".to_vec();
    let b = sign_entry(&w.writers[1], &w.key, &unsigned("dep", &w.key, &other)).unwrap();
    let pool = w.pool(&[&w.writers[0], &w.writers[1]]);
    let internet = w.internet("disagree", vec![a, b], false);
    internet.files.put_blob(&blob_id(&other), &other).unwrap();
    let chain = w.chain("disagree", internet, pool, 2);
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert!(found.entry.bad && found.blobs.is_empty());
    // what is kept here says "bad": the compile runs, and no file of either signer is here
    assert_eq!(chain.local.usage().bad, 1);
    assert_eq!(chain.local.usage().blobs, 0);
    let line = match chain.trust.judge(
        &w.key,
        vec![w.signed_by(&w.writers[0]), sign_entry(&w.writers[1], &w.key, &unsigned("dep", &w.key, &other)).unwrap()],
    ) {
        Judgement::Disagree(_, line) => line,
        other => panic!("{other:?}"),
    };
    println!("{line}");
    assert!(line.contains("check agreement") && line.contains(w.writers[0].key_id()) && line.contains(w.writers[1].key_id()), "{line}");
}

#[test]
fn a_mark_that_an_edit_of_the_stored_text_put_on_a_signed_entry_is_not_taken() {
    let w = world("marks", 1);
    let pool = w.pool(&[&w.writers[0]]);
    // the stored document of a good entry, edited: bad and verified lie outside what the signature covers
    let mut edited = w.signed_by(&w.writers[0]);
    edited.bad = true;
    edited.verified = 9;
    let reader = Trust::new(1, None, Ok(pool.clone()));
    match reader.judge(&w.key, vec![edited.clone()]) {
        Judgement::Use(used) => {
            assert!(!used.bad, "the entry is still used");
            assert_eq!(used.verified, 0);
            assert_eq!(result_of(&used), result_of(&edited));
        }
        other => panic!("{other:?}"),
    }
    // through the chain: the compile is replayed from the entry, and the copy kept here has the start values
    let chain = w.chain("marks", w.internet("marks", vec![edited], false), pool, 1);
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert!(!found.entry.bad && found.entry.verified == 0);
    assert_eq!(found.blobs, vec![w.data.clone()]);
    assert_eq!(chain.local.usage().bad, 0);
}

#[test]
fn an_old_entry_replayed_under_a_new_key_is_refused() {
    let w = world("replay", 1);
    let entry = w.signed_by(&w.writers[0]);
    let pool = w.pool(&[&w.writers[0]]);
    let new_key = key_of("a newer key of the same crate");
    // the file as it is, asked for under another key: the entry names its own
    let chain = w.chain("replay-as-is", w.internet("replay-as-is", vec![entry.clone()], false), pool.clone(), 1);
    let why = chain.find(&new_key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check key") && why.contains(w.writers[0].key_id()), "{why}");
    // with the key field rewritten the signature no longer covers what the entry says
    let mut moved = entry;
    moved.key = new_key.clone();
    let chain = w.chain("replay-moved", w.internet("replay-moved", vec![moved], false), pool, 1);
    let why = chain.find(&new_key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("check signature") && why.contains(w.writers[0].key_id()), "{why}");
    no_file_written(&chain);
}

#[test]
fn an_entry_of_another_scope_than_the_pool_is_refused() {
    let w = world("scope", 1);
    let mut mine = unsigned("dep", &w.key, &w.data);
    mine.scope = "team".to_string();
    let entry = sign_entry(&w.writers[0], &w.key, &mine).unwrap();
    let chain = w.chain("scope", w.internet("scope", vec![entry], false), w.pool(&[&w.writers[0]]), 1);
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    assert!(why.contains("check scope"), "{why}");
}

#[test]
fn a_message_of_the_mesh_never_verifies_as_an_entry_and_an_entry_never_as_a_message() {
    let w = world("mesh", 1);
    let writer = &w.writers[0];
    let keys = writer.verify_keys();
    let entry = w.signed_by(writer);
    let signer = entry.signer.clone().unwrap();
    // the text of the entry signed in the domain of a mesh job: same key, same bytes, another domain
    let text = entry_text(&entry, &w.key, SUITE.0, writer.key_id());
    for domain in ["azci-mesh-job-v1", "azci-mesh-member-list-v1", "azci-mesh-release-v1"] {
        let set = sig::sign(&policy(), &writer.keys, domain, &text, &mut OsRng).unwrap();
        let mut forged = entry.clone();
        forged.signer = Some(Signer { sig: encode_hex(&set.to_bytes()), ..signer.clone() });
        assert!(check_signature(&forged, &w.key, &keys).is_err(), "{domain}");
    }
    // a mesh-style message (a job) signed by the same key: no entry text, so no entry verifies by it
    let job = b"azci-mesh-job-v1 {\"run\":\"ls\"}".to_vec();
    let set = sig::sign(&policy(), &writer.keys, "azci-mesh-job-v1", &job, &mut OsRng).unwrap();
    let mut forged = entry.clone();
    forged.signer = Some(Signer { sig: encode_hex(&set.to_bytes()), ..signer.clone() });
    assert!(check_signature(&forged, &w.key, &keys).is_err());
    // the signature of the entry is not a signature of a mesh job over the same text
    let set = SigSet::from_bytes(&decode_hex(&signer.sig).unwrap(), &policy().limits).unwrap();
    assert!(!sig::verify(&policy(), &keys, "azci-mesh-job-v1", &text, &set).is_verified());
    // and the text begins with the label and the suite
    assert!(text.starts_with(b"azci-cache-entry 1 suite 3\n"));
    assert!(sig::verify(&policy(), &keys, DOMAIN_ENTRY, &text, &set).is_verified());
}

#[test]
fn the_pool_list_is_a_text_file_the_release_key_signed_and_never_goes_back_in_serial() {
    let w = world("pool-list", 2);
    let keys: Vec<VerifyKeys> = w.writers.iter().map(Signing::verify_keys).collect();
    let (text, sig) = make_pool_list(&w.release.keys, 3, 500, &keys).unwrap();
    // the label is the first line, and the domain is the one of the release helper
    assert!(text.starts_with("azci-cache-pool-list 1 suite 3\nnamespace pool\nserial 3\nissued 500\nsigner "), "{text:.120}");
    assert_eq!(DOMAIN_POOL, "azlin-install-manifest v1");
    assert_eq!(text.lines().count(), 6);
    let release = w.release.verify_keys();
    let pool = verify_pool_list(text.as_bytes(), &sig, &release, 0).unwrap();
    assert_eq!((pool.epoch, pool.issued_s), (3, 500));
    assert_eq!(pool.ids().len(), 2);
    assert!(pool.key(w.writers[0].key_id()).is_some());
    // another key signed it
    let other = Signing::generate().unwrap();
    let why = verify_pool_list(text.as_bytes(), &sig, &other.verify_keys(), 0).unwrap_err();
    assert!(why.contains("not signed by the release key") && why.contains(other.key_id()), "{why}");
    // one changed byte of the text
    let changed = text.replacen("issued 500", "issued 501", 1);
    assert!(verify_pool_list(changed.as_bytes(), &sig, &release, 0).unwrap_err().contains("not signed by the release key"));
    // a signer who is not who the list says is refused, even when the release key signed it
    let id = w.writers[0].key_id();
    let forged = text.replacen(id, &"0".repeat(32), 1);
    let forged_sig = seal_pool_list(&w.release.keys, forged.as_bytes()).unwrap();
    let why = verify_pool_list(forged.as_bytes(), &forged_sig, &release, 0).unwrap_err();
    assert!(why.contains("is not a suite 3 key of that id"), "{why}");
    // a list under another label, and one with more lines than the format has
    for wrong in [text.replacen("azci-cache-pool-list 1", "azlin-install-manifest 1", 1), format!("{text}extra 1\n"), text.replacen("namespace pool", "namespace team", 1)] {
        let wrong_sig = seal_pool_list(&w.release.keys, wrong.as_bytes()).unwrap();
        assert!(verify_pool_list(wrong.as_bytes(), &wrong_sig, &release, 0).is_err(), "{wrong:.80}");
    }
    // an older serial than one seen
    let why = verify_pool_list(text.as_bytes(), &sig, &release, 4).unwrap_err();
    assert!(why.contains("serial 3"), "{why}");
    // too many signers, no signers, a signer twice
    let many: Vec<VerifyKeys> = (0..=MOST_POOL_SIGNERS).map(|_| w.writers[0].verify_keys()).collect();
    assert!(pool_list_text(1, 1, &many).unwrap_err().contains("more than a pool list holds"));
    assert!(pool_list_text(1, 1, &[]).is_err() && pool_list_text(0, 1, &keys).is_err());
    assert!(pool_list_text(1, 1, &[keys[0].clone(), keys[0].clone()]).unwrap_err().contains("named twice"));
}

/// The release key signs every kind of text under one domain, so a text is good only where its own kind is asked for.
#[test]
fn a_signed_text_is_refused_where_another_kind_belongs() {
    let release = Signing::generate().unwrap();
    for made in SignedText::ALL {
        for first in made.first_lines() {
            let text = format!("{first}\nserial 1\n");
            let signature = seal_pool_list(release.signing_keys(), text.as_bytes()).unwrap();
            for asked in SignedText::ALL {
                let got = verify_release_text(asked, text.as_bytes(), &signature, &release.verify_keys(), 1 << 10);
                assert_eq!(got.is_ok(), asked.first_lines().contains(&first), "{first} as {asked:?}: {got:?}");
            }
        }
    }
    let kinds: Vec<Vec<String>> = SignedText::ALL.map(SignedText::first_lines).to_vec();
    assert!(kinds.iter().flatten().all(|line| line.starts_with("az") && !line.contains('\n')), "{kinds:?}");
}

#[test]
fn the_pool_list_of_two_files_keeps_the_highest_serial_seen() {
    let w = world("pool-files", 1);
    let dir = folder("pool-files");
    let path = dir.join("pool-list");
    let epoch = dir.join("pool-epoch");
    let release = w.release.verify_keys();
    let keys = vec![w.writers[0].verify_keys()];
    let (text, sig) = make_pool_list(&w.release.keys, 5, 10, &keys).unwrap();
    // the text without its signature file
    fs::write(&path, &text).unwrap();
    let why = pool_from_files(&path, &epoch, &release).unwrap_err();
    assert!(why.contains("pool-list.sig"), "{why}");
    fs::write(signature_path(&path), &sig).unwrap();
    assert_eq!(pool_from_files(&path, &epoch, &release).unwrap().epoch, 5);
    assert_eq!(fs::read_to_string(&epoch).unwrap(), "5");
    // a validly signed older list is refused afterwards
    let (older, older_sig) = make_pool_list(&w.release.keys, 4, 10, &keys).unwrap();
    fs::write(&path, &older).unwrap();
    fs::write(signature_path(&path), &older_sig).unwrap();
    assert!(pool_from_files(&path, &epoch, &release).unwrap_err().contains("serial 4"));
    // a signature of another list does not carry over
    fs::write(&path, &text).unwrap();
    assert!(pool_from_files(&path, &epoch, &release).unwrap_err().contains("not signed by the release key"));
}

#[test]
fn a_machine_with_no_epoch_file_refuses_a_list_under_the_serial_of_its_build() {
    let w = world("pool-built-in", 1);
    let dir = folder("pool-built-in");
    let path = dir.join("pool-list");
    let epoch = dir.join("pool-epoch");
    let release = w.release.verify_keys();
    let keys = vec![w.writers[0].verify_keys()];
    // the list of serial 4 still names a signer who was removed in serial 5
    let (older, older_sig) = make_pool_list(&w.release.keys, 4, 10, &keys).unwrap();
    fs::write(&path, &older).unwrap();
    fs::write(signature_path(&path), &older_sig).unwrap();
    assert!(!epoch.exists());
    let why = pool_from_files_over(&path, &epoch, &release, 5).unwrap_err();
    assert!(why.contains("serial 4") && why.contains("this build requires"), "{why}");
    assert!(!epoch.exists(), "the epoch file belongs to a list that was taken");
    // the same list is taken by a build whose lowest serial is 4, and the serial is kept
    assert_eq!(pool_from_files_over(&path, &epoch, &release, 4).unwrap().epoch, 4);
    assert_eq!(fs::read_to_string(&epoch).unwrap(), "4");
    // the list of serial 5 is taken by a build of minimum 5
    let (current, current_sig) = make_pool_list(&w.release.keys, 5, 10, &keys).unwrap();
    fs::write(&path, &current).unwrap();
    fs::write(signature_path(&path), &current_sig).unwrap();
    assert_eq!(pool_from_files_over(&path, &epoch, &release, 5).unwrap().epoch, 5);
}

#[test]
fn a_serial_that_cannot_be_kept_is_an_error_and_not_a_list_that_is_taken() {
    let w = world("pool-keep", 1);
    let dir = folder("pool-keep");
    let path = dir.join("pool-list");
    let release = w.release.verify_keys();
    let keys = vec![w.writers[0].verify_keys()];
    let (text, sig) = make_pool_list(&w.release.keys, 5, 10, &keys).unwrap();
    fs::write(&path, &text).unwrap();
    fs::write(signature_path(&path), &sig).unwrap();
    // the folder of the epoch file is missing: it is made, and the serial is kept in it
    let epoch = dir.join("missing").join("pool-epoch");
    assert_eq!(pool_from_files_over(&path, &epoch, &release, 0).unwrap().epoch, 5);
    assert_eq!(fs::read_to_string(&epoch).unwrap(), "5");
    // the folder of the epoch file takes no new file: the serial fails to be kept, the list is refused and no epoch file is there
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let sealed = dir.join("sealed");
        fs::create_dir_all(&sealed).unwrap();
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o500)).unwrap();
        // a user who may write to a sealed folder anyway (root) has no folder of this kind
        let sealed_for_this_user = fs::write(sealed.join("probe"), b"").is_err();
        let epoch = sealed.join("pool-epoch");
        let result = pool_from_files_over(&path, &epoch, &release, 0);
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o700)).unwrap();
        if sealed_for_this_user {
            let why = result.unwrap_err();
            assert!(why.contains("writing the serial 5 of the pool list failed"), "{why}");
            assert!(!epoch.exists(), "no epoch file belongs to a list that was refused");
        }
    }
}

#[test]
fn the_lowest_serial_of_a_build_is_a_number_or_zero_and_a_damaged_text_gives_its_reason() {
    assert_eq!(least_serial_from(None), Ok(0));
    assert_eq!(least_serial_from(Some("")), Ok(0));
    assert_eq!(least_serial_from(Some("5")), Ok(5));
    assert_eq!(least_serial_from(Some(" 7\n")), Ok(7));
    for bad in ["x", "-1", "5 6", "1.5"] {
        let why = least_serial_from(Some(bad)).unwrap_err();
        assert!(why.contains(&format!("{bad:?}")) && why.contains("a count in digits"), "{why}");
    }
    // the floor is at least what this machine has seen
    assert_eq!(serial_floor(u64::MAX), u64::MAX);
    assert!(serial_floor(0) <= serial_floor(9));
}

#[test]
fn a_pool_list_that_is_older_than_thirty_days_says_its_age() {
    let day = 86_400;
    let pool = Pool::new(3, 1_000, &[]);
    assert_eq!(pool.age_note(1_000 + 30 * day), None);
    assert_eq!(pool.age_note(1_000 + 31 * day).as_deref(), Some("the list is 31 days old"));
    assert_eq!(pool.age_note(500), None);
    assert_eq!(Pool::new(3, 0, &[]).age_note(100 * day), None);
}

#[test]
fn a_damaged_file_of_the_highest_serial_is_an_error_that_names_it_and_a_folder_that_is_sealed_refuses_the_list() {
    let w = world("pool-epoch-damaged", 1);
    let dir = folder("pool-epoch-damaged");
    let path = dir.join("pool-list");
    let epoch = dir.join("pool-epoch");
    let release = w.release.verify_keys();
    let keys = vec![w.writers[0].verify_keys()];
    let (text, sig) = make_pool_list(&w.release.keys, 5, 10, &keys).unwrap();
    fs::write(&path, &text).unwrap();
    fs::write(signature_path(&path), &sig).unwrap();
    fs::write(&epoch, "abc").unwrap();
    let why = pool_from_files(&path, &epoch, &release).unwrap_err();
    assert!(why.contains("pool-epoch") && why.contains("damaged") && why.contains("abc"), "{why}");
    assert_eq!(fs::read_to_string(&epoch).unwrap(), "abc", "a damaged file is left as it is");
    // a missing file reads as the serial 0 and the file is made, with the file of the write gone
    fs::remove_file(&epoch).unwrap();
    assert_eq!(pool_from_files(&path, &epoch, &release).unwrap().epoch, 5);
    assert_eq!(fs::read_to_string(&epoch).unwrap(), "5");
    let names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
    // a folder where the file belongs is an error that names it
    let blocked = dir.join("blocked");
    fs::create_dir_all(blocked.join("pool-epoch")).unwrap();
    let why = pool_from_files(&path, &blocked.join("pool-epoch"), &release).unwrap_err();
    assert!(why.contains("pool-epoch"), "{why}");
    // a folder that is sealed against writes refuses the list with the file named
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let sealed = dir.join("sealed");
        fs::create_dir_all(&sealed).unwrap();
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o500)).unwrap();
        let sealed_for_us = fs::File::create(sealed.join("probe")).is_err();
        let outcome = pool_from_files(&path, &sealed.join("pool-epoch"), &release);
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o700)).unwrap();
        if sealed_for_us {
            let why = outcome.unwrap_err();
            assert!(why.contains("pool-epoch") && why.contains("writing the serial") && why.contains("refused"), "{why}");
        }
    }
}

#[test]
fn the_pool_list_of_a_file_is_read_with_the_release_key_and_a_build_without_one_says_so() {
    assert_eq!(release_key_from(None).unwrap_err(), "no release key in this build");
    assert_eq!(release_key_from(Some("  ")).unwrap_err(), "no release key in this build");
    assert!(release_key_from(Some("zz")).unwrap_err().contains("not hex"));
    assert!(release_key_from(Some("00ff")).unwrap_err().contains("not a suite 3 key"));
    let w = world("release-key", 1);
    let hex = encode_hex(&w.release.verify_keys().to_bytes());
    assert_eq!(hex.len(), 5248);
    let loaded = release_key_from(Some(&hex)).unwrap();
    assert_eq!(loaded.bundle_id().to_hex(), w.release.key_id());
    // the line `azci cache stats` prints names the id and never the key
    assert!(!release_key_line().contains(&hex));
}

#[test]
fn the_key_file_of_this_machine_signs_and_is_never_made_by_a_read() {
    let dir = folder("node-key");
    let path = dir.join("node.key");
    assert!(load_signing(&path).unwrap().is_none());
    let w = world("node-key", 0);
    let entry = unsigned("dep", &w.key, &w.data);
    // no key file: the entry stays as it is, and no file appears
    let trust = Trust::new(1, Some(path.clone()), Err("none".to_string()));
    assert_eq!(trust.sign(&w.key, &entry).unwrap().signer, None);
    assert!(!path.exists());
    // made on request, in the form the mesh reads, readable by its owner only
    let made = create_node_key(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("azci-node-key 1\nsuite=3\niroh="), "{}", &text[..40]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(create_node_key(&path).unwrap_err().contains("never overwritten"));
    let loaded = load_signing(&path).unwrap().unwrap();
    assert_eq!(loaded.key_id(), made.key_id());
    let signed = trust.sign(&w.key, &entry).unwrap();
    assert_eq!(signed.signer.as_ref().unwrap().key_id, made.key_id());
    check_signature(&signed, &w.key, &made.verify_keys()).unwrap();
    // a file that is no key is an error naming the file
    fs::write(&path, "azci-node-key 1\nsuite=3\nsign=zz\n").unwrap();
    assert!(load_signing(&path).unwrap_err().contains("node.key"));
}

#[test]
fn a_key_file_is_read_by_its_header_and_each_fault_is_named_with_the_name_of_the_file() {
    let key = Signing::generate().unwrap();
    let sign = encode_hex(&key.keys.to_bytes());
    let good = format!("{NODE_KEY_HEADER}\nsuite=3\niroh=ignored\nsign={sign}\n");
    assert_eq!(parse_key_file(&good, NODE_KEY_HEADER, "the key file").unwrap().to_bytes(), key.keys.to_bytes());
    assert_eq!(parse_node_key(&good).unwrap().key_id(), key.key_id());
    let read = |text: &str| parse_key_file(text, "azci-owner-key 1", "the owner key file").unwrap_err();
    assert_eq!(read(&good), "the owner key file is not of a version this AzCI reads (azci-owner-key 1)");
    assert_eq!(read("azci-owner-key 1\nsign=00\n"), "the owner key file has no suite");
    assert_eq!(read("azci-owner-key 1\nsuite=3\n"), "the owner key file has no signing key");
    assert_eq!(read(&format!("azci-owner-key 1\nsuite=3\nsign={}\n", "a".repeat(MOST_KEY_FILE_BYTES * 2 + 1))), "the signing key is longer than any key");
    assert_eq!(read("azci-owner-key 1\nsuite=3\nsign=zz\n"), "the signing key is not hex");
    assert!(read("azci-owner-key 1\nsuite=3\nsign=00\n").starts_with("the signing key is not one: "));
}

#[test]
fn save_signs_the_entry_with_the_key_of_the_machine_and_a_reader_in_the_pool_accepts_it() {
    let w = world("save", 0);
    let dir = folder("save");
    let path = dir.join("node.key");
    let writer = create_node_key(&path).unwrap();
    let keep4 = folder("save-here");
    let local = LocalStore::open(&keep4, 1 << 30).unwrap();
    let chain = ChainStore::new(local, Vec::new(), false).with_trust(Trust::new(1, Some(path), Err("none".to_string())));
    let entry = unsigned("dep", "0-not-the-key-00000000", &w.data);
    chain.save(&w.key, &entry, &[w.data.clone()]).unwrap();
    let kept = chain.local.entry(&w.key).unwrap().unwrap();
    assert_eq!(kept.key, w.key);
    assert_eq!(kept.signer.as_ref().unwrap().key_id, writer.key_id());
    // the entry round-trips as text, signature and all, and a reader of the pool believes it
    let again = Entry::parse(&kept.to_json()).unwrap();
    assert_eq!(again, kept);
    let reader = Trust::new(1, None, Ok(w.pool(&[&writer])));
    assert!(matches!(reader.judge(&w.key, vec![again]), Judgement::Use(_)));
    // a machine without a key file keeps the entry unsigned
    let keep5 = folder("save-bare");
    let bare = ChainStore::new(LocalStore::open(&keep5, 1 << 30).unwrap(), Vec::new(), false);
    bare.save(&w.key, &entry, &[w.data.clone()]).unwrap();
    assert_eq!(bare.local.entry(&w.key).unwrap().unwrap().signer, None);
}

#[test]
fn the_quorum_comes_from_the_environment_inside_its_limits() {
    assert_eq!(quorum_from(None), None);
    assert_eq!(quorum_from(Some("  ")), None);
    assert_eq!(quorum_from(Some("2")), Some(2));
    assert_eq!(quorum_from(Some("0")), Some(1));
    assert_eq!(quorum_from(Some("500")), Some(MOST_QUORUM));
    assert_eq!(quorum_from(Some("many")), None, "the pool list decides");
    let get = |name: &str| (name == "AZCI_POOL_QUORUM").then(|| "3".to_string());
    assert_eq!(Trust::from_get(&get, Path::new("/nowhere")).quorum(), 3);
}

#[test]
fn an_entry_that_holds_a_signer_that_is_not_hex_or_too_long_is_not_read() {
    let w = world("parse", 1);
    let mut text: Value = serde_json::from_str(&w.signed_by(&w.writers[0]).to_json()).unwrap();
    assert!(Entry::parse(&text.to_string()).is_ok());
    text["signer"]["sig"] = json!("zz");
    assert!(Entry::parse(&text.to_string()).is_err());
    text["signer"]["sig"] = json!("ab".repeat(cache::MOST_SIGNATURE_HEX));
    assert!(Entry::parse(&text.to_string()).is_err());
    let mut text: Value = serde_json::from_str(&w.signed_by(&w.writers[0]).to_json()).unwrap();
    text["version"] = json!("v".repeat(500));
    assert!(Entry::parse(&text.to_string()).unwrap_err().contains("version"));
    text["version"] = json!("1");
    text["key"] = json!("../../etc/passwd");
    assert!(Entry::parse(&text.to_string()).is_err());
}

#[test]
fn an_entry_of_an_ssh_peer_that_the_pool_left_unsigned_is_refused_when_the_pool_list_is_set() {
    let w = world("node-unsigned", 1);
    let node = OwnerNode(w.internet("node-unsigned", vec![unsigned("dep", &w.key, &w.data)], false));
    let keep6 = folder("node-unsigned-here");
    let local = LocalStore::open(&keep6, 1 << 30).unwrap();
    let chain = ChainStore::new(local, vec![Box::new(node)], true).with_trust(Trust::new(1, None, Ok(w.pool(&[&w.writers[0]]))));
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    println!("{why}");
    assert!(why.contains("node.test") && why.contains("check signature") && why.contains("the entry has no signature"), "{why}");
    no_file_written(&chain);
}

#[test]
fn an_entry_of_an_ssh_peer_that_a_signer_of_the_pool_made_is_used_and_kept_here() {
    let w = world("node-signed", 1);
    let entry = w.signed_by(&w.writers[0]);
    let node = OwnerNode(w.internet("node-signed", vec![entry.clone()], false));
    let keep7 = folder("node-signed-here");
    let local = LocalStore::open(&keep7, 1 << 30).unwrap();
    let chain = ChainStore::new(local, vec![Box::new(node)], true).with_trust(Trust::new(1, None, Ok(w.pool(&[&w.writers[0]]))));
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.entry, entry);
    assert_eq!(found.from, "node.test");
}

#[test]
fn an_ssh_peer_counts_without_a_signature_when_its_owner_says_so_and_no_pool_list_is_set() {
    let w = world("node-believed", 1);
    let node = OwnerNode(w.internet("node-believed", vec![unsigned("dep", &w.key, &w.data)], false));
    let keep8 = folder("node-believed-here");
    let local = LocalStore::open(&keep8, 1 << 30).unwrap();
    let chain = ChainStore::new(local, vec![Box::new(node)], true).with_trust(Trust::default().with_peer_trust(true));
    assert!(!chain.trust.pool_is_set());
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.from, "node.test");
    assert_eq!(found.blobs, vec![w.data.clone()]);
}

#[test]
fn a_pool_list_file_that_is_there_counts_as_set() {
    let dir = folder("pool-file");
    let get = |_: &str| None;
    let trust = Trust::from_get(&get, &dir);
    assert!(!trust.pool_is_set());
    fs::write(dir.join("pool-list"), "a pool list").unwrap();
    assert!(Trust::from_get(&get, &dir).pool_is_set());
    // a link to a file that is gone is a list that cannot be read, and its rules hold
    #[cfg(unix)]
    {
        fs::remove_file(dir.join("pool-list")).unwrap();
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("pool-list")).unwrap();
        assert!(Trust::from_get(&get, &dir).pool_is_set());
    }
}

#[test]
fn the_quorum_is_two_when_the_pool_list_names_signers_on_two_hosts_and_the_variable_wins() {
    let (a, b) = (Signing::generate().unwrap(), Signing::generate().unwrap());
    let none = |_: &str| None;
    let trust = Trust::from_get(&none, Path::new("/nowhere"));
    let alone = Pool::new(1, 100, &[a.verify_keys()]);
    let two = Pool::new(1, 100, &[a.verify_keys(), b.verify_keys()]);
    let one_host = Pool::with_hosts(1, 100, &[(a.verify_keys(), Some("vps1")), (b.verify_keys(), Some("vps1"))]);
    let two_hosts = Pool::with_hosts(1, 100, &[(a.verify_keys(), Some("vps1")), (b.verify_keys(), Some("vps2"))]);
    assert_eq!([&alone, &two, &one_host, &two_hosts].map(|p| trust.quorum_for(p)), [1, 2, 1, 2]);
    // a signer without a host may be on one of its own: two have to agree
    let mixed = Pool::with_hosts(1, 100, &[(a.verify_keys(), Some("vps1")), (b.verify_keys(), None)]);
    assert_eq!((mixed.groups(), trust.quorum_for(&mixed)), (2, 2));
    // only the signed line makes one enough
    let said = Pool { quorum: Some(1), ..two.clone() };
    assert_eq!(trust.quorum_for(&said), 1);
    let named = |name: &str| (name == "AZCI_POOL_QUORUM").then(|| "1".to_string());
    assert_eq!(Trust::from_get(&named, Path::new("/nowhere")).quorum_for(&two_hosts), 1);
}

#[test]
fn two_signers_of_one_host_count_once_and_signers_of_two_hosts_count_twice() {
    let w = world("quorum-hosts", 2);
    let (a, b) = (w.signed_by(&w.writers[0]), w.signed_by(&w.writers[1]));
    let keys = [w.writers[0].verify_keys(), w.writers[1].verify_keys()];
    let same = Pool::with_hosts(1, 100, &[(keys[0].clone(), Some("vps1")), (keys[1].clone(), Some("vps1"))]);
    let apart = Pool::with_hosts(1, 100, &[(keys[0].clone(), Some("vps1")), (keys[1].clone(), Some("vps2"))]);
    let one_host = w.chain("hosts-same", w.internet("hosts-same", vec![a.clone(), b.clone()], false), same, 2);
    let why = one_host.find(&w.key, POOL_SCOPE).unwrap_err();
    assert!(why.contains("check quorum") && why.contains("1 of 2"), "{why}");
    no_file_written(&one_host);
    let two_hosts = w.chain("hosts-apart", w.internet("hosts-apart", vec![a, b], false), apart, 2);
    assert!(two_hosts.find(&w.key, POOL_SCOPE).unwrap().is_some());
}

#[test]
fn a_signer_without_a_host_is_never_the_second_one() {
    let w = world("quorum-nameless", 2);
    let (a, b) = (w.signed_by(&w.writers[0]), w.signed_by(&w.writers[1]));
    let keys = [w.writers[0].verify_keys(), w.writers[1].verify_keys()];
    for (name, hosts) in [("one-named", [Some("vps1"), None]), ("none-named", [None, None])] {
        let pool = Pool::with_hosts(1, 100, &[(keys[0].clone(), hosts[0]), (keys[1].clone(), hosts[1])]);
        let chain = w.chain(name, w.internet(name, vec![a.clone(), b.clone()], false), pool, 2);
        let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
        assert!(why.contains("check quorum") && why.contains("1 of 2"), "{why}");
        no_file_written(&chain);
    }
    // two named hosts, and the second signature is of the key without one
    let w = world("quorum-third", 3);
    let keys: Vec<_> = w.writers.iter().map(Signing::verify_keys).collect();
    let pool = Pool::with_hosts(1, 100, &[(keys[0].clone(), Some("vps1")), (keys[1].clone(), Some("vps2")), (keys[2].clone(), None)]);
    let trust = Trust { quorum: None, ..Trust::new(1, None, Ok(pool)) };
    let judged = |of: [usize; 2]| trust.judge(&w.key, of.map(|at| w.signed_by(&w.writers[at])).to_vec());
    assert!(matches!(judged([0, 2]), Judgement::Refused(why) if why.contains("1 of 2")));
    assert!(matches!(judged([0, 1]), Judgement::Use(_)));
}

#[test]
fn a_signed_list_that_says_quorum_one_takes_one_signer_and_every_other_check_stays() {
    let w = world("quorum-said", 3);
    let hosts = [Some("vps1".to_string()), Some("vps2".to_string())];
    let listed: Vec<_> = w.writers.iter().zip(hosts).map(|(k, host)| (k.verify_keys(), host)).collect();
    let release = Signing::generate().unwrap();
    let read = |quorum: Option<usize>| {
        let text = pool_list_text_full(4, 100, &listed, false, quorum).unwrap();
        let sig = seal_pool_list(&release.keys, text.as_bytes()).unwrap();
        // the line counts only under the release key
        assert!(verify_pool_list(text.as_bytes(), &sig, &Signing::generate().unwrap().verify_keys(), 0).is_err());
        assert!(verify_pool_list(format!("{text}quorum 1\n").as_bytes(), &sig, &release.verify_keys(), 0).is_err());
        verify_pool_list(text.as_bytes(), &sig, &release.verify_keys(), 0).unwrap()
    };
    let judge = |pool: Pool, entries: Vec<Entry>| Trust { quorum: None, ..Trust::new(1, None, Ok(pool)) }.judge(&w.key, entries);
    let one = w.signed_by(&w.writers[0]);
    assert!(matches!(judge(read(Some(1)), vec![one.clone()]), Judgement::Use(_)));
    assert!(matches!(judge(read(None), vec![one.clone()]), Judgement::Refused(why) if why.contains("1 of 2")));
    assert!(matches!(judge(read(Some(2)), vec![one.clone()]), Judgement::Refused(why) if why.contains("1 of 2")));
    // a key that is not in the list, another key asked for, a changed signature
    assert!(matches!(judge(read(Some(1)), vec![w.signed_by(&w.writers[2])]), Judgement::Refused(why) if why.contains("check signer")));
    assert!(matches!(judge(read(Some(1)), vec![Entry { key: "another".to_string(), ..one.clone() }]), Judgement::Refused(why) if why.contains("check key")));
    let mut swapped = one.clone();
    swapped.signer.as_mut().unwrap().key_id = w.writers[1].verify_keys().bundle_id().to_hex();
    let mut changed = one.clone();
    let sig = &mut changed.signer.as_mut().unwrap().sig;
    let last = if sig.ends_with('0') { '1' } else { '0' };
    sig.pop();
    sig.push(last);
    // the digest of a file is under the signature
    let mut other_file = one.clone();
    other_file.stderr = "f".repeat(96);
    for (name, entry) in [("another signer", swapped), ("another signature", changed), ("another digest", other_file)] {
        assert!(matches!(judge(read(Some(1)), vec![entry]), Judgement::Refused(why) if why.contains("check signature")), "{name}");
    }
    let native = sign_entry(&w.writers[0], &w.key, &Entry { lane: "native".to_string(), ..one.clone() }).unwrap();
    assert!(matches!(judge(read(Some(1)), vec![native]), Judgement::Refused(why) if why.contains("check lane")));
    let differs = sign_entry(&w.writers[1], &w.key, &Entry { stderr: "f".repeat(96), ..one.clone() }).unwrap();
    assert!(matches!(judge(read(Some(1)), vec![one, differs]), Judgement::Disagree(..)));
}

#[test]
fn the_quorum_line_of_a_pool_list_is_a_number_in_its_limits_and_stands_once() {
    let keys = [(Signing::generate().unwrap().verify_keys(), None)];
    let text = pool_list_text_full(3, 5, &keys, true, Some(1)).unwrap();
    let pool = parse_pool_list_text(text.as_bytes(), 0).unwrap();
    assert_eq!((pool.quorum, pool.lane_required), (Some(1), true));
    for wrong in ["quorum 0", "quorum 17", "quorum one", "quorum 1\nquorum 1", "quorum 99999999999999999999", "quorum +1", "quorum 01"] {
        assert!(parse_pool_list_text(text.replace("quorum 1", wrong).as_bytes(), 0).unwrap_err().contains("quorum"), "{wrong}");
    }
    assert!(pool_list_text_full(3, 5, &keys, false, Some(2)).unwrap_err().contains("never agree"));
    assert!(pool_list_text_full(3, 5, &keys, false, Some(0)).is_err() && pool_list_text_full(3, 5, &keys, false, Some(MOST_QUORUM + 1)).is_err());
}

#[test]
fn a_pool_list_carries_the_host_of_a_signer_and_refuses_a_host_name_that_is_no_name() {
    let (a, b) = (Signing::generate().unwrap(), Signing::generate().unwrap());
    let text = pool_list_text_with_hosts(3, 5, &[(a.verify_keys(), Some("vps1".to_string())), (b.verify_keys(), None)]).unwrap();
    assert_eq!(text.lines().filter(|l| l.contains(" host vps1")).count(), 1);
    let pool = parse_pool_list_text(text.as_bytes(), 0).unwrap();
    assert_eq!(pool.hosts.get(a.key_id()).map(String::as_str), Some("vps1"));
    assert_eq!(pool.hosts.get(b.key_id()), None);
    assert_eq!((pool.groups(), pool.agreeing_hosts([a.key_id(), b.key_id()])), (2, 1));
    let plain = pool_list_text(3, 5, &[a.verify_keys()]).unwrap();
    assert!(!plain.contains(" host "));
    for bad in ["", "a b", "vps\u{e9}", &"x".repeat(MOST_HOST_BYTES + 1)] {
        let why = pool_list_text_with_hosts(3, 5, &[(a.verify_keys(), Some(bad.to_string()))]).unwrap_err();
        assert!(why.contains("host name"), "{why}");
    }
    // a line with a fifth field that is no host is refused
    let broken = text.replace(" host vps1", " rack vps1");
    assert!(parse_pool_list_text(broken.as_bytes(), 0).unwrap_err().contains("fields"));
}

#[test]
fn the_cache_signing_key_has_a_file_and_a_folder_of_its_own_apart_from_node_key() {
    let dir = folder("sign-key-split");
    let home = dir.display().to_string();
    let get = |name: &str| (name == "AZCI_MESH_HOME").then(|| home.clone());
    // the mesh home gives the folder `sign`, and node.key is never the file that signs
    let path = sign_key_path(&get).unwrap();
    assert_eq!(path, dir.join("sign").join(SIGN_KEY_NAME));
    assert_ne!(Some(path.clone()), node_key_path(&get));
    // the two variables win in their order
    let file = dir.join("elsewhere.key").display().to_string();
    let named = |name: &str| match name {
        "AZCI_CACHE_SIGN_KEY" => Some(file.clone()),
        "AZCI_CACHE_SIGN_HOME" => Some("/signer".to_string()),
        "AZCI_MESH_HOME" => Some(home.clone()),
        _ => None,
    };
    assert_eq!(sign_key_path(&named), Some(PathBuf::from(&file)));
    let folder_only = |name: &str| (name == "AZCI_CACHE_SIGN_HOME").then(|| "/signer".to_string());
    assert_eq!(sign_key_path(&folder_only), Some(PathBuf::from("/signer").join(SIGN_KEY_NAME)));
    // made on request: the file holds the signing key only, mode 0600 in a folder with mode 0700
    let made = create_sign_key(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("azci-node-key 1\nsuite=3\nsign="), "{}", &text[..30]);
    assert!(!text.contains("iroh"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }
    assert!(create_sign_key(&path).unwrap_err().contains("never overwritten"));
    assert_eq!(load_signing(&path).unwrap().unwrap().key_id(), made.key_id());
    // a node.key in the same home signs nothing: Trust from the environment looks at the sign key only
    create_node_key(&dir.join("node.key")).unwrap();
    let trust = Trust::from_get(&get, &dir);
    let w = world("sign-split", 0);
    let signed = trust.sign(&w.key, &unsigned("dep", &w.key, &w.data)).unwrap();
    assert_eq!(signed.signer.as_ref().unwrap().key_id, made.key_id());
}

#[cfg(unix)]
#[test]
fn a_trust_with_a_signer_process_gets_its_entries_signed_there_and_holds_no_key_file() {
    let base = folder("signer-trust");
    // the shortest name of the folder: the path of a socket has room for a hundred letters
    let socket = base.canonicalize().unwrap().join("run").join("signer.sock");
    if socket.as_os_str().len() > 100 {
        leave_out(Needs::ShortPath, &format!("{} is too long for a unix socket", socket.display()));
        return;
    }
    let signing = Signing::generate().unwrap();
    let keys = signing.verify_keys();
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
    let w = world("signer-trust", 0);
    let entry = unsigned("dep", &w.key, &w.data);
    // no key file anywhere: the entry is signed by the process behind the socket
    let trust = Trust::new(1, None, Err("none".to_string())).with_signer(crate::cache_signer::Remote::new(socket));
    let signed = trust.sign(&w.key, &entry).unwrap();
    check_signature(&signed, &w.key, &keys).unwrap();
}

fn laned(w: &World, who: usize, lane: &str) -> Entry {
    let mut entry = unsigned("dep", &w.key, &w.data);
    entry.lane = lane.to_string();
    sign_entry(&w.writers[who], &w.key, &entry).unwrap()
}

#[test]
fn the_lane_is_part_of_the_signed_text_and_a_changed_lane_breaks_the_signature() {
    let w = world("lane-signed", 1);
    let wasm = laned(&w, 0, "wasm");
    let keys = w.writers[0].verify_keys();
    check_signature(&wasm, &w.key, &keys).unwrap();
    let text = String::from_utf8(entry_text(&wasm, &w.key, SUITE.0, w.writers[0].key_id())).unwrap();
    assert!(text.starts_with("azci-cache-entry 3 suite 3\n") && text.contains("lane 4:wasm\n"), "{text}");
    let mut moved = wasm.clone();
    moved.lane = "native".to_string();
    assert!(check_signature(&moved, &w.key, &keys).is_err());
    // an entry that names no lane keeps its text of before
    let plain = w.signed_by(&w.writers[0]);
    let before = String::from_utf8(entry_text(&plain, &w.key, SUITE.0, w.writers[0].key_id())).unwrap();
    assert!(before.starts_with("azci-cache-entry 1 suite 3\n") && !before.contains("lane"), "{before}");
    // the document keeps the lane
    assert_eq!(Entry::parse(&wasm.to_json()).unwrap().lane, "wasm");
}

#[test]
fn a_lane_that_is_too_long_or_unknown_is_refused_in_a_document_with_one_line() {
    let w = world("lane-parse", 1);
    let mut value: Value = serde_json::from_str(&unsigned("dep", &w.key, &w.data).to_json()).unwrap();
    value["lane"] = Value::String("docker".to_string());
    let why = Entry::parse(&value.to_string()).unwrap_err();
    assert!(why.contains("wasm, native or pin") && !why.contains('\n'), "{why}");
    value["lane"] = Value::String("w".repeat(crate::cache::MOST_LANE_BYTES + 1));
    let why = Entry::parse(&value.to_string()).unwrap_err();
    assert!(why.contains("at most 16"), "{why}");
}

#[test]
fn a_native_entry_stays_out_of_the_pool_and_a_list_that_requires_wasm_refuses_the_rest() {
    let w = world("lane-pool", 1);
    let pool = w.pool(&[&w.writers[0]]);
    let native = w.chain("lane-native", w.internet("lane-native", vec![laned(&w, 0, "native")], false), pool.clone(), 1);
    let why = native.find(&w.key, POOL_SCOPE).unwrap_err();
    assert!(why.contains("check lane") && why.contains("native"), "{why}");
    // a list without the line takes an entry that names no lane and one that names wasm
    let unnamed = w.chain("lane-unnamed", w.internet("lane-unnamed", vec![w.signed_by(&w.writers[0])], false), pool.clone(), 1);
    assert!(unnamed.find(&w.key, POOL_SCOPE).unwrap().is_some());
    // the line `lane required` turns the entry that names no lane away
    let text = pool_list_text_lane(1, 100, &[w.writers[0].verify_keys()], true).unwrap();
    assert!(text.contains("\nlane required\n"));
    let strict = parse_pool_list_text(text.as_bytes(), 0).unwrap();
    assert!(strict.lane_required);
    let refused = w.chain("lane-strict", w.internet("lane-strict", vec![w.signed_by(&w.writers[0])], false), strict.clone(), 1);
    assert!(refused.find(&w.key, POOL_SCOPE).unwrap_err().contains("check lane"));
    let accepted = w.chain("lane-strict-ok", w.internet("lane-strict-ok", vec![laned(&w, 0, "wasm")], false), strict, 1);
    assert!(accepted.find(&w.key, POOL_SCOPE).unwrap().is_some());
    assert!(!parse_pool_list_text(pool_list_text(1, 100, &[w.writers[0].verify_keys()]).unwrap().as_bytes(), 0).unwrap().lane_required);
}

#[test]
fn a_pool_that_requires_a_lane_takes_a_pin_entry_and_refuses_a_native_one() {
    let w = world("lane-pin", 1);
    let text = pool_list_text_lane(1, 100, &[w.writers[0].verify_keys()], true).unwrap();
    let strict = parse_pool_list_text(text.as_bytes(), 0).unwrap();
    assert_eq!(Entry::parse(&laned(&w, 0, "pin").to_json()).unwrap().lane, "pin");
    let pin = w.chain("lane-pin-ok", w.internet("lane-pin-ok", vec![laned(&w, 0, "pin")], false), strict.clone(), 1);
    assert!(pin.find(&w.key, POOL_SCOPE).unwrap().is_some());
    let native = w.chain("lane-pin-native", w.internet("lane-pin-native", vec![laned(&w, 0, "native")], false), strict, 1);
    assert!(native.find(&w.key, POOL_SCOPE).unwrap_err().contains("check lane"));
}

#[test]
fn an_accepted_entry_adds_one_line_to_the_audit_file_and_peers_are_judged_unless_the_owner_says_so() {
    let w = world("lane-audit", 1);
    let dir = folder("lane-audit-dir");
    let file = dir.join("logs").join("cache-audit.log");
    let pool = w.pool(&[&w.writers[0]]);
    let keep = folder("lane-audit-store");
    let local = LocalStore::open(&keep, 1 << 30).unwrap();
    let internet = w.internet("lane-audit-net", vec![laned(&w, 0, "wasm")], false);
    let chain = ChainStore::new(local, vec![Box::new(internet)], true).with_trust(Trust::new(1, None, Ok(pool)).with_audit(file.clone()));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_some());
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains(&format!("accepted key {} signers {} lane wasm crate dep 1.2.3", w.key, w.writers[0].key_id())), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // peers: judged unless the file of the machine says owner
    assert!(!Trust::default().with_peer_trust(false).peers_trusted());
    assert!(Trust::default().with_peer_trust(true).peers_trusted());
}

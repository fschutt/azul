use std::cell::{Cell, RefCell};
use std::path::Path;

use crate::{
    catalog::{FileSpec, Format, ModelSpec, Role, KEV_0_6B},
    fetch::{Fetch, FetchError},
    store::{Consent, ModelStore, Progress, Status, StoreError},
    testdir::TestDir,
};

const ALPHA: &[u8] = b"alpha-bytes";

fn beta() -> Vec<u8> {
    b"beta".repeat(1000)
}

static SPEC: ModelSpec = ModelSpec {
    id: "test-model",
    name_key: "ai-model-test",
    role: Role::Classifier,
    format: Format::KevOnnx,
    version: "test@0123456789ab",
    params_millions: 1,
    licence: "test",
    repo: "test/test",
    commit: "0123456789abcdef0123456789abcdef01234567",
    superseded: &["fedcba9876543210fedcba9876543210fedcba98"],
    languages: &["en"],
    ram_mb: 1,
    files: &[
        FileSpec { name: "alpha.bin", url: "http://localhost/alpha.bin", bytes: 11, pin: "33:7228d9bfa0c92a51ee30c7b0bcde1f68ab933e95e3ef358da83b86125fb734ae6ea543977d170c8fda9951a9702b9c03", upstream_sha256: "22009a0f15c9377aa8d7be7100a8f9ae95d4f2c1ad3c8b161ec273c714baf6d9" },
        FileSpec { name: "dir/beta.bin", url: "http://localhost/beta.bin", bytes: 4000, pin: "33:d5ed1413340ff29ba2157ddda56299e758ccabff24c38e60a139760145402cf046a74c18965c52a1fdba7131b40789a5", upstream_sha256: "b984972f286a3d7038f670fb8fcb8a8ba13200bdd50795497d60e4022c44df53" },
    ],
};

/// A transport that writes the bytes it was given, resuming from the partial file, and records what it did.
struct Fake {
    corrupt: bool,
    stop_after: Cell<Option<u64>>,
    resumed_from: RefCell<Vec<u64>>,
    calls: Cell<usize>,
}

impl Fake {
    fn new() -> Self {
        Self { corrupt: false, stop_after: Cell::new(None), resumed_from: RefCell::new(Vec::new()), calls: Cell::new(0) }
    }
}

impl Fetch for Fake {
    fn fetch(&self, file: &FileSpec, partial: &Path, progress: &dyn Fn(u64), cancel: &dyn Fn() -> bool) -> Result<(), FetchError> {
        self.calls.set(self.calls.get() + 1);
        let mut data = if file.name == "alpha.bin" { ALPHA.to_vec() } else { beta() };
        if self.corrupt {
            data[0] ^= 1;
        }
        let have = std::fs::metadata(partial).map_or(0, |m| m.len());
        self.resumed_from.borrow_mut().push(have);
        let mut out = std::fs::OpenOptions::new().create(true).append(true).open(partial).map_err(|e| FetchError::Failed(e.to_string()))?;
        let mut at = have as usize;
        while at < data.len() {
            if cancel() {
                return Err(FetchError::Cancelled);
            }
            let end = (at + 1000).min(data.len());
            if let Some(limit) = self.stop_after.get() {
                if at as u64 >= limit {
                    return Err(FetchError::Failed("the connection broke".to_string()));
                }
            }
            std::io::Write::write_all(&mut out, &data[at..end]).map_err(|e| FetchError::Failed(e.to_string()))?;
            at = end;
            progress(at as u64);
        }
        Ok(())
    }
}

fn no_progress(_: Progress) {}

#[test]
fn a_download_with_consent_installs_every_file_and_the_status_says_so() {
    let dir = TestDir::new("install");
    let store = ModelStore::at(dir.path());
    assert_eq!(store.status(&SPEC), Status::Absent);
    let fake = Fake::new();
    store.download(&SPEC, &Consent::given_for(&SPEC), Some(1 << 30), &fake, &no_progress, &|| false).expect("download");
    assert_eq!(store.status(&SPEC), Status::Installed { bytes: 4011 });
    let files = store.files(&SPEC).expect("verified at load");
    assert_eq!(std::fs::read(files.path("alpha.bin")).expect("read"), ALPHA);
    assert_eq!(files.version, "test@0123456789ab");
}

#[test]
fn a_consent_for_another_model_is_refused_and_nothing_is_written() {
    let dir = TestDir::new("noconsent");
    let store = ModelStore::at(dir.path());
    let fake = Fake::new();
    let result = store.download(&SPEC, &Consent::given_for(&KEV_0_6B), None, &fake, &no_progress, &|| false);
    assert_eq!(result, Err(StoreError::NoConsent));
    assert_eq!(fake.calls.get(), 0);
    assert_eq!(store.disk_bytes(), 0);
}

#[test]
fn an_interrupted_download_keeps_its_bytes_and_the_next_one_resumes_from_them() {
    let dir = TestDir::new("resume");
    let store = ModelStore::at(dir.path());
    let mut fake = Fake::new();
    fake.stop_after.set(Some(2000));
    let first = store.download(&SPEC, &Consent::given_for(&SPEC), None, &fake, &no_progress, &|| false);
    assert!(matches!(first, Err(StoreError::Fetch(_))), "{first:?}");
    match store.status(&SPEC) {
        Status::Partial { bytes } => assert!(bytes > 11 && bytes < 4011, "kept {bytes}"),
        other => panic!("not partial: {other:?}"),
    }
    fake = Fake::new();
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &fake, &no_progress, &|| false).expect("resumed");
    // alpha.bin was complete and is not fetched again; beta.bin is resumed from the 2000 bytes kept.
    assert_eq!(fake.calls.get(), 1);
    assert_eq!(*fake.resumed_from.borrow(), vec![2000]);
    assert_eq!(store.status(&SPEC), Status::Installed { bytes: 4011 });
}

#[test]
fn a_file_with_the_wrong_hash_is_deleted_and_named() {
    let dir = TestDir::new("mismatch");
    let store = ModelStore::at(dir.path());
    let mut fake = Fake::new();
    fake.corrupt = true;
    let result = store.download(&SPEC, &Consent::given_for(&SPEC), None, &fake, &no_progress, &|| false);
    assert_eq!(result, Err(StoreError::Mismatch { file: "alpha.bin".to_string(), what: "the digest is not the one in the catalog" }));
    assert_eq!(store.status(&SPEC), Status::Absent);
    assert_eq!(StoreError::Mismatch { file: String::new(), what: "" }.key(), "ai-error-mismatch");
}

#[test]
fn a_disk_with_too_little_room_stops_before_any_byte_is_fetched() {
    let dir = TestDir::new("space");
    let store = ModelStore::at(dir.path());
    let fake = Fake::new();
    let result = store.download(&SPEC, &Consent::given_for(&SPEC), Some(100), &fake, &no_progress, &|| false);
    assert_eq!(result, Err(StoreError::NotEnoughSpace { needed: 4011, free: 100 }));
    assert_eq!(fake.calls.get(), 0);
}

#[test]
fn cancel_stops_the_download_and_keeps_the_partial_file() {
    let dir = TestDir::new("cancel");
    let store = ModelStore::at(dir.path());
    let fake = Fake::new();
    let asked = Cell::new(0);
    let result = store.download(&SPEC, &Consent::given_for(&SPEC), None, &fake, &no_progress, &|| {
        asked.set(asked.get() + 1);
        asked.get() > 3
    });
    assert_eq!(result, Err(StoreError::Cancelled));
    assert!(matches!(store.status(&SPEC), Status::Partial { .. }));
}

#[test]
fn progress_counts_the_bytes_of_the_whole_model() {
    let dir = TestDir::new("progress");
    let store = ModelStore::at(dir.path());
    let seen = RefCell::new(Vec::new());
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &Fake::new(), &|p| seen.borrow_mut().push(p), &|| false).expect("download");
    let seen = seen.borrow();
    assert!(seen.windows(2).all(|w| w[0].done <= w[1].done), "progress goes up");
    let last = seen.last().expect("progress");
    assert_eq!((last.done, last.total, last.files), (4011, 4011, 2));
}

#[test]
fn a_file_changed_after_the_install_is_found_when_the_model_is_opened() {
    let dir = TestDir::new("damage");
    let store = ModelStore::at(dir.path());
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &Fake::new(), &no_progress, &|| false).expect("download");
    let path = store.dir(&SPEC).join("dir/beta.bin");
    let mut bytes = std::fs::read(&path).expect("read");
    bytes[10] ^= 0xff; // same size, other content
    std::fs::write(&path, bytes).expect("write");
    // a coarse file system could give the new write the old time: set another one, as a changed file has
    let file = std::fs::OpenOptions::new().write(true).open(&path).expect("open");
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(5)).expect("set the time");
    drop(file);
    assert_eq!(store.files(&SPEC), Err(StoreError::Mismatch { file: "dir/beta.bin".to_string(), what: "the digest is not the one in the catalog" }));
    // a file cut short is found without hashing
    std::fs::write(&path, b"short").expect("write");
    assert_eq!(store.status(&SPEC), Status::Damaged { file: "dir/beta.bin".to_string() });
}

#[test]
fn delete_frees_the_bytes_and_the_model_is_absent_again() {
    let dir = TestDir::new("delete");
    let store = ModelStore::at(dir.path());
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &Fake::new(), &no_progress, &|| false).expect("download");
    assert!(store.disk_bytes() >= 4011);
    assert!(store.delete(&SPEC).expect("delete") >= 4011);
    assert_eq!(store.status(&SPEC), Status::Absent);
    assert_eq!(store.files(&SPEC), Err(StoreError::NotInstalled));
}

#[test]
fn an_older_commit_left_on_disk_is_counted_and_can_be_pruned() {
    let dir = TestDir::new("stale");
    let store = ModelStore::at(dir.path());
    let old = dir.path().join("test-model").join("fedcba987654");
    std::fs::create_dir_all(&old).expect("mkdir");
    std::fs::write(old.join("old.bin"), vec![0u8; 500]).expect("write");
    assert_eq!(store.stale_bytes(&SPEC), 500);
    assert_eq!(store.prune_stale(&SPEC).expect("prune"), 500);
    assert_eq!(store.stale_bytes(&SPEC), 0);
}

#[test]
fn an_update_takes_the_files_of_the_older_commit_away_and_a_failed_one_leaves_them() {
    let dir = TestDir::new("update");
    let store = ModelStore::at(dir.path());
    let old = dir.path().join("test-model").join("fedcba987654");
    std::fs::create_dir_all(&old).expect("mkdir");
    std::fs::write(old.join("old.bin"), vec![0u8; 500]).expect("write");
    let newer = dir.path().join("test-model").join("aaaaaaaaaaaa");
    std::fs::create_dir_all(&newer).expect("mkdir");
    std::fs::write(newer.join("weights.bin.partial"), b"half").expect("write");
    let stopped = store.download(&SPEC, &Consent::given_for(&SPEC), Some(1), &Fake::new(), &no_progress, &|| false);
    assert!(matches!(stopped, Err(StoreError::NotEnoughSpace { .. })), "{stopped:?}");
    assert!(old.join("old.bin").is_file(), "nothing new is there yet");
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &Fake::new(), &no_progress, &|| false).expect("download");
    assert!(!old.exists());
    assert!(newer.join("weights.bin.partial").is_file(), "a commit this version does not know is a newer app's");
    assert!(matches!(store.status(&SPEC), Status::Installed { .. }));
}

#[test]
fn the_catalog_is_well_formed() {
    for (spec, _) in ModelStore::at("/nonexistent").list() {
        assert_eq!(spec.commit.len(), 40, "{}", spec.id);
        assert!(spec.commit.bytes().all(|b| b.is_ascii_hexdigit()), "{}", spec.id);
        assert!(spec.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.'), "{}", spec.id);
        for f in spec.files {
            let pin = crate::digest::Digest::parse(f.pin).unwrap_or_else(|e| panic!("{} {}: the pin is malformed: {e:?}", spec.id, f.name));
            assert_eq!(pin.alg, crate::digest::HashAlg::DEFAULT, "{} {}: a new pin is made with the strong default", spec.id, f.name);
            assert_eq!(f.upstream_sha256.len(), 64, "{} {}", spec.id, f.name);
            assert!(f.upstream_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{} {}", spec.id, f.name);
            // The one file of our own: any host will do, the pin says what the bytes are.
            if spec.id == "kev-0.6b-gguf" && f.name.ends_with(".gguf") {
                assert!(f.url.starts_with("https://") && f.url.ends_with("kev-0.6b-q4k.gguf"), "{} {}", spec.id, f.name);
                continue;
            }
            assert!(f.url.starts_with("https://huggingface.co/"), "{} {}", spec.id, f.name);
            let after = f.url.split("/resolve/").nth(1).unwrap_or("");
            assert!(after.len() > 41 && after.as_bytes()[40] == b'/' && after[..40].bytes().all(|b| b.is_ascii_hexdigit()), "{} {}: the URL is not pinned to a commit", spec.id, f.name);
            assert!(f.bytes > 0);
        }
        assert!(spec.version.contains('@'), "{}", spec.id);
    }
    assert_eq!(KEV_0_6B.total_bytes(), 1_245_327 + 374_822_912 + 7_031_645 + 2_267);
}

#[test]
fn the_manifest_names_its_format_its_version_and_the_hash_it_pins_with() {
    let dir = TestDir::new("manifest-header");
    let store = ModelStore::at(dir.path());
    let fake = Fake::new();
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &fake, &no_progress, &|| false).expect("download");
    let text = std::fs::read_to_string(store.dir(&SPEC).join("MANIFEST.json")).expect("manifest");
    let value: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(value["format"], "azlocalai.model-manifest");
    assert_eq!(value["fmt_ver"], 1);
    assert_eq!(value["hash_alg"], 33);
    assert!(value["files"][0]["pin"].as_str().is_some_and(|p| p.starts_with("33:")));
}

#[test]
fn a_manifest_of_another_version_or_an_unknown_hash_is_refused() {
    let dir = TestDir::new("manifest-version");
    let store = ModelStore::at(dir.path());
    let fake = Fake::new();
    store.download(&SPEC, &Consent::given_for(&SPEC), None, &fake, &no_progress, &|| false).expect("download");
    let path = store.dir(&SPEC).join("MANIFEST.json");
    let good = std::fs::read_to_string(&path).expect("manifest");
    for (from, to) in [("\"fmt_ver\": 1", "\"fmt_ver\": 2"), ("\"hash_alg\": 33", "\"hash_alg\": 99")] {
        assert!(good.contains(from), "{from}");
        std::fs::write(&path, good.replace(from, to)).expect("write");
        assert!(matches!(store.files(&SPEC), Err(StoreError::Mismatch { .. })), "{to}");
    }
}

#[test]
fn a_pin_that_cannot_be_read_is_a_mistake_of_the_catalog_and_nothing_is_kept() {
    static BAD: ModelSpec = ModelSpec {
        files: &[FileSpec { name: "alpha.bin", url: "http://localhost/alpha.bin", bytes: 11, pin: "33:short", upstream_sha256: "" }],
        ..SPEC
    };
    let dir = TestDir::new("bad-pin");
    let store = ModelStore::at(dir.path());
    let fake = Fake::new();
    let result = store.download(&BAD, &Consent::given_for(&BAD), None, &fake, &no_progress, &|| false);
    assert_eq!(result, Err(StoreError::Catalog { file: "alpha.bin".to_string() }));
    assert_eq!(StoreError::Catalog { file: String::new() }.key(), "ai-error-catalog");
}

use std::{cell::RefCell, fs};

use crate::{
    catalog::{FileSpec, Format, ModelSpec, Role},
    fetch::{CopyFetch, Fetch, FetchError},
    store::{Consent, ModelStore, Progress, Status, StoreError},
    testdir::TestDir,
};

const ALPHA: &[u8] = b"alpha-bytes";

fn beta() -> Vec<u8> {
    b"beta".repeat(1000)
}

static SPEC: ModelSpec = ModelSpec {
    id: "copy-model",
    name_key: "ai-model-test",
    role: Role::Classifier,
    format: Format::KevOnnx,
    version: "copy@0123456789ab",
    params_millions: 1,
    licence: "test",
    repo: "test/test",
    commit: "0123456789abcdef0123456789abcdef01234567",
    superseded: &[],
    languages: &["en"],
    ram_mb: 1,
    files: &[
        FileSpec { name: "alpha.bin", url: "http://localhost/alpha.bin", bytes: 11, pin: "33:7228d9bfa0c92a51ee30c7b0bcde1f68ab933e95e3ef358da83b86125fb734ae6ea543977d170c8fda9951a9702b9c03", upstream_sha256: "22009a0f15c9377aa8d7be7100a8f9ae95d4f2c1ad3c8b161ec273c714baf6d9" },
        FileSpec { name: "dir/beta.bin", url: "http://localhost/beta.bin", bytes: 4000, pin: "33:d5ed1413340ff29ba2157ddda56299e758ccabff24c38e60a139760145402cf046a74c18965c52a1fdba7131b40789a5", upstream_sha256: "b984972f286a3d7038f670fb8fcb8a8ba13200bdd50795497d60e4022c44df53" },
    ],
};

fn source(dir: &TestDir) -> std::path::PathBuf {
    let src = dir.path().join("src");
    fs::create_dir_all(src.join("dir")).expect("folder");
    fs::write(src.join("alpha.bin"), ALPHA).expect("alpha");
    fs::write(src.join("dir/beta.bin"), beta()).expect("beta");
    src
}

fn no_progress(_: Progress) {}

#[test]
fn a_model_made_on_this_computer_is_installed_from_its_folder_and_checked_against_the_pin() {
    let dir = TestDir::new("copy-install");
    let src = source(&dir);
    let store = ModelStore::at(dir.path().join("models"));
    store.download(&SPEC, &Consent::given_for(&SPEC), Some(1 << 30), &CopyFetch { dir: &src }, &no_progress, &|| false).expect("install");
    assert_eq!(store.status(&SPEC), Status::Installed { bytes: 4011 });
    let files = store.files(&SPEC).expect("the pins match");
    assert_eq!(fs::read(files.path("dir/beta.bin")).expect("read"), beta());
}

#[test]
fn a_file_that_is_not_the_catalogs_is_refused_and_removed() {
    let dir = TestDir::new("copy-wrong");
    let src = source(&dir);
    let mut changed = ALPHA.to_vec();
    changed[0] ^= 1;
    fs::write(src.join("alpha.bin"), &changed).expect("write");
    let store = ModelStore::at(dir.path().join("models"));
    let result = store.download(&SPEC, &Consent::given_for(&SPEC), None, &CopyFetch { dir: &src }, &no_progress, &|| false);
    assert!(matches!(result, Err(StoreError::Mismatch { .. })), "{result:?}");
    assert_eq!(store.status(&SPEC), Status::Absent);
}

#[test]
fn a_file_of_another_size_or_a_missing_one_is_refused_before_a_byte_is_copied() {
    let dir = TestDir::new("copy-size");
    let src = source(&dir);
    fs::write(src.join("alpha.bin"), b"short").expect("write");
    let partial = dir.path().join("alpha.partial");
    let alpha = &SPEC.files[0];
    let short = CopyFetch { dir: &src }.fetch(alpha, &partial, &|_| {}, &|| false);
    assert!(matches!(short, Err(FetchError::Refused(ref why)) if why.contains("5 bytes")), "{short:?}");
    assert!(!partial.exists());
    fs::remove_file(src.join("alpha.bin")).expect("remove");
    let missing = CopyFetch { dir: &src }.fetch(alpha, &partial, &|_| {}, &|| false);
    assert!(matches!(missing, Err(FetchError::Refused(_))), "{missing:?}");
}

#[test]
fn a_stop_keeps_the_partial_file_and_the_next_copy_goes_on_from_its_length() {
    let dir = TestDir::new("copy-resume");
    let src = source(&dir);
    let partial = dir.path().join("beta.partial");
    // The partial file holds the first 1,500 bytes, as an earlier stopped copy left them.
    fs::write(&partial, &beta()[..1500]).expect("partial");
    let beta_spec = &SPEC.files[1];
    let seen = RefCell::new(Vec::new());
    CopyFetch { dir: &src }.fetch(beta_spec, &partial, &|done| seen.borrow_mut().push(done), &|| false).expect("goes on");
    assert_eq!(fs::read(&partial).expect("read"), beta());
    assert_eq!(seen.borrow().first().copied(), Some(4000), "one window covers the rest, and progress counts the bytes on disk");
    let stopped = CopyFetch { dir: &src }.fetch(beta_spec, &dir.path().join("other.partial"), &|_| {}, &|| true);
    assert_eq!(stopped, Err(FetchError::Cancelled));
}

#[test]
fn a_partial_file_longer_than_the_file_starts_again() {
    let dir = TestDir::new("copy-long");
    let src = source(&dir);
    let partial = dir.path().join("alpha.partial");
    fs::write(&partial, vec![7u8; 40]).expect("partial");
    CopyFetch { dir: &src }.fetch(&SPEC.files[0], &partial, &|_| {}, &|| false).expect("copies");
    assert_eq!(fs::read(&partial).expect("read"), ALPHA);
}

use super::*;
use crate::{
    testkit::{DE_AFF, DE_DIC, EN_AFF},
    Verdict,
};
use azul_storage::{testing::TempDir, HttpReply};
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
};

static PAPER: &[u8] = b"Do what you like.\n";

fn download(name: &str, bytes: &[u8]) -> Download {
    Download {
        url: Box::leak(format!("https://dictionaries.invalid/{name}").into_boxed_str()),
        bytes: bytes.len() as u64,
        pin: Box::leak(crate::build::digest_text(bytes).into_boxed_str()),
        sha256: "",
    }
}

/// `file` with another pin or size.
fn with(file: FileSpec, change: impl FnOnce(&mut Download)) -> FileSpec {
    let mut d = *file.download();
    change(&mut d);
    FileSpec { origin: Origin::File(d), ..file }
}

/// A catalog entry for the German fixture. A test leaks a few bytes for the pins.
fn spec() -> DictSpec {
    let file = |name: &'static str, bytes: &[u8]| FileSpec { name, origin: Origin::File(download(name, bytes)) };
    DictSpec {
        id: "de_DE",
        name_key: "spell-dictionary-de",
        version: "1",
        authors: "Somebody",
        licence: "MIT",
        licence_url: "https://dictionaries.invalid/LICENSE.txt",
        home: "https://dictionaries.invalid/",
        aff: file("de.aff", DE_AFF),
        dic: file("de.dic", DE_DIC),
        papers: Box::leak(Box::new([file("LICENSE.txt", PAPER)])),
    }
}

/// Gives the fixture's files and counts them.
#[derive(Default)]
struct Fake {
    asked: RefCell<Vec<&'static str>>,
    /// A file whose bytes are others.
    changed: Option<&'static str>,
    /// What `all.zip` is.
    archive: Vec<u8>,
}

impl Fetch for Fake {
    fn fetch(&self, what: &Download) -> Result<Vec<u8>, SpellError> {
        let name = what.url.rsplit('/').next().expect("a name");
        self.asked.borrow_mut().push(name);
        let mut bytes = match name {
            "all.zip" => return Ok(self.archive.clone()),
            "de.aff" => DE_AFF,
            "de.dic" => DE_DIC,
            _ => PAPER,
        }
        .to_vec();
        if self.changed == Some(name) {
            bytes[5] ^= 1;
        }
        Ok(bytes)
    }
}

fn store(dir: &TempDir) -> DictStore {
    DictStore::new(dir.path().join("dictionaries"), LockDir::new(dir.path().join("locks")))
}

#[test]
fn a_dictionary_is_installed_loaded_and_removed() {
    let dir = TempDir::new("spell-store");
    let (store, spec, fake) = (store(&dir), spec(), Fake::default());
    assert_eq!(store.status(&spec), Status::Absent);
    assert_eq!(store.open(&spec).expect_err("nothing there"), SpellError::NotInstalled);
    let done = Cell::new(0);
    let report = store.install(&spec, &fake, &|n| done.set(n), &|| false).expect("an install");
    assert!(report.words > 300);
    assert_eq!(done.get(), spec.total_bytes());
    assert_eq!(store.status(&spec), Status::Installed);
    let d = store.open(&spec).expect("the dictionary");
    assert_eq!(d.check("Haustürschlüssel"), Verdict::Right);
    // a second install has all it needs
    store.install(&spec, &fake, &|_| {}, &|| false).expect("an install");
    assert_eq!(*fake.asked.borrow(), ["de.aff", "de.dic", "LICENSE.txt"]);
    // what is not ours stays
    let folder = dir.path().join("dictionaries/de_DE");
    assert_eq!(std::fs::read_dir(folder.join(version_folder(&spec))).expect("the folder").count(), 5);
    std::fs::write(folder.join("mine.txt"), "x").expect("a file");
    store.remove(&spec).expect("a removal");
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 1);
    assert_eq!(store.status(&spec), Status::Absent, "a file of somebody else is no dictionary");
    std::fs::remove_file(folder.join("mine.txt")).expect("the file");
    store.remove(&spec).expect("a removal of nothing");
    assert_eq!(store.status(&spec), Status::Absent);
}

#[test]
fn a_file_that_is_another_is_never_written() {
    let dir = TempDir::new("spell-mismatch");
    let (store, spec) = (store(&dir), spec());
    let fake = Fake { changed: Some("de.dic"), ..Fake::default() };
    assert_eq!(store.install(&spec, &fake, &|_| {}, &|| false), Err(SpellError::Mismatch("de.dic".into())));
    assert!(store.path(&spec, "de.aff").exists() && !store.path(&spec, "de.dic").exists());
    assert_eq!(store.status(&spec), Status::Incomplete);
    assert!(store.open(&spec).is_err());
    // the next try fetches only what is missing
    let fake = Fake::default();
    store.install(&spec, &fake, &|_| {}, &|| false).expect("an install");
    assert_eq!(*fake.asked.borrow(), ["de.dic", "LICENSE.txt"]);
}

#[test]
fn a_damaged_compiled_file_is_made_again_from_the_sources() {
    let dir = TempDir::new("spell-damaged");
    let (store, spec) = (store(&dir), spec());
    store.install(&spec, &Fake::default(), &|_| {}, &|| false).expect("an install");
    let compiled = store.path(&spec, COMPILED);
    let good = std::fs::read(&compiled).expect("the compiled file");
    for bad in [&b"nothing"[..], &good[..good.len() / 2]] {
        std::fs::write(&compiled, bad).expect("a file");
        assert_eq!(store.open(&spec).expect("the dictionary").check("Haustür"), Verdict::Right);
        assert_eq!(std::fs::read(&compiled).expect("the compiled file"), good);
    }
    // a source somebody changed is not used
    std::fs::write(&compiled, b"nothing").expect("a file");
    let dic = store.path(&spec, "de.dic");
    let mut bytes = DE_DIC.to_vec();
    bytes[9] ^= 1;
    std::fs::write(&dic, bytes).expect("a file");
    assert_eq!(store.open(&spec).expect_err("a changed source"), SpellError::Mismatch("de.dic".into()));
}

#[test]
fn an_install_can_be_stopped() {
    let dir = TempDir::new("spell-cancel");
    let (store, spec, fake) = (store(&dir), spec(), Fake::default());
    let calls = Cell::new(0);
    let stop = || {
        calls.set(calls.get() + 1);
        calls.get() > 1
    };
    assert_eq!(store.install(&spec, &fake, &|_| {}, &stop), Err(SpellError::Cancelled));
    assert_eq!(fake.asked.borrow().len(), 1);
}

#[test]
fn an_entry_that_leaves_its_folder_or_has_a_weak_pin_is_refused() {
    let dir = TempDir::new("spell-entry");
    let (store, good) = (store(&dir), spec());
    for bad in [
        DictSpec { id: "../x", ..good },
        DictSpec { id: "", ..good },
        DictSpec { aff: FileSpec { name: "a/b", ..good.aff }, ..good },
        DictSpec { aff: FileSpec { name: COMPILED, ..good.aff }, ..good },
        DictSpec { aff: with(good.aff, |d| d.bytes = u64::MAX), ..good },
        DictSpec { aff: with(good.aff, |d| d.pin = "32:db4657bb2f14f073cb4d289260dfc50af31adc1260a04cb2fe17c4f03da0881a"), ..good },
        DictSpec { aff: with(good.aff, |d| d.pin = ""), ..good },
    ] {
        let answer = store.install(&bad, &Fake::default(), &|_| {}, &|| false);
        assert!(matches!(answer, Err(SpellError::Catalog(_))), "{bad:?}: {answer:?}");
    }
    assert!(!dir.path().join("dictionaries").exists());
}

#[test]
fn every_entry_of_the_catalog_can_be_used() {
    for spec in crate::catalog::CATALOG {
        sound(spec).expect("names and sizes");
        for file in spec.files() {
            assert_eq!(fits(file, b""), Ok(false), "{}: the pin cannot be read", file.name);
            assert_eq!(has_pin(file.name, file.download().pin, b""), Ok(false), "{}: the pin of its download cannot be read", file.name);
        }
    }
}

/// A zip archive of these files.
fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        out.start_file(*name, zip::write::SimpleFileOptions::default()).expect("a member");
        out.write_all(bytes).expect("a member");
    }
    out.finish().expect("an archive").into_inner()
}

/// The fixture, published as one archive.
fn zipped(archive: &[u8]) -> DictSpec {
    let archive: &'static Download = Box::leak(Box::new(download("all.zip", archive)));
    let member = |file: FileSpec| FileSpec {
        origin: Origin::Member { archive, path: file.name, bytes: file.bytes(), pin: file.pin() },
        ..file
    };
    let plain = spec();
    let papers: Vec<FileSpec> = plain.papers.iter().map(|f| member(*f)).collect();
    DictSpec { aff: member(plain.aff), dic: member(plain.dic), papers: Box::leak(papers.into_boxed_slice()), ..plain }
}

#[test]
fn an_archive_is_fetched_once_and_its_files_are_checked() {
    let dir = TempDir::new("spell-zip");
    let store = store(&dir);
    let archive = zip_of(&[("de.aff", DE_AFF), ("de.dic", DE_DIC), ("LICENSE.txt", PAPER), ("more.txt", b"x")]);
    let spec = zipped(&archive);
    assert_eq!(spec.total_bytes(), archive.len() as u64);
    assert_eq!(spec.downloads().len(), 1);
    let fake = Fake { archive, ..Fake::default() };
    let done = Cell::new(0);
    store.install(&spec, &fake, &|n| done.set(n), &|| false).expect("an install");
    assert_eq!(*fake.asked.borrow(), ["all.zip"]);
    assert_eq!(done.get(), spec.total_bytes());
    assert_eq!(store.open(&spec).expect("the dictionary").check("Haustürschlüssel"), Verdict::Right);
    assert_eq!(store.papers(&spec), [("LICENSE.txt", String::from_utf8_lossy(PAPER).into_owned())]);
}

#[test]
fn an_archive_with_another_or_a_larger_or_no_such_file_is_refused() {
    let large = vec![b'a'; 1_000_000];
    for files in [
        vec![("de.dic", DE_DIC), ("LICENSE.txt", PAPER)],
        vec![("de.aff", EN_AFF), ("de.dic", DE_DIC), ("LICENSE.txt", PAPER)],
        vec![("de.aff", large.as_slice()), ("de.dic", DE_DIC), ("LICENSE.txt", PAPER)],
    ] {
        let dir = TempDir::new("spell-zip-bad");
        let archive = zip_of(&files);
        let spec = zipped(&archive);
        let fake = Fake { archive, ..Fake::default() };
        assert_eq!(store(&dir).install(&spec, &fake, &|_| {}, &|| false), Err(SpellError::Mismatch("de.aff".into())));
        assert_eq!(store(&dir).status(&spec), Status::Absent);
    }
    // no archive at all, and one with other bytes than the pin
    let archive = b"no archive".to_vec();
    let spec = zipped(&archive);
    let dir = TempDir::new("spell-zip-none");
    let fake = Fake { archive, ..Fake::default() };
    assert!(store(&dir).install(&spec, &fake, &|_| {}, &|| false).is_err());
    let fake = Fake { archive: b"Xo archive".to_vec(), ..Fake::default() };
    assert_eq!(store(&dir).install(&spec, &fake, &|_| {}, &|| false), Err(SpellError::Mismatch("de.aff".into())));
}

#[test]
fn a_licence_text_in_latin_1_is_read_and_none_without_the_dictionary() {
    let dir = TempDir::new("spell-papers");
    let (store, spec) = (store(&dir), spec());
    assert!(store.papers(&spec).is_empty());
    store.install(&spec, &Fake::default(), &|_| {}, &|| false).expect("an install");
    std::fs::write(store.path(&spec, "LICENSE.txt"), b"W\xf6rterbuch").expect("a file");
    assert_eq!(store.papers(&spec), [("LICENSE.txt", "Wörterbuch".to_string())]);
    store.remove(&spec).expect("a removal");
    assert!(store.papers(&spec).is_empty());
}

struct Wire(Mutex<Vec<HttpCall>>, u16);

impl Transport for Wire {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.0.lock().expect("no panic before").push(call.clone());
        Ok(HttpReply { status: self.1, headers: Vec::new(), body: DE_AFF.to_vec() })
    }
}

#[test]
fn the_download_says_how_much_it_takes() {
    let spec = spec();
    let wire = Wire(Mutex::new(Vec::new()), 200);
    assert_eq!(TransportFetch(&wire).fetch(spec.aff.download()).expect("the file"), DE_AFF);
    let calls = wire.0.lock().expect("no panic before");
    assert_eq!(calls[0].url, spec.aff.download().url);
    assert_eq!(calls[0].budget().max_answer, spec.aff.bytes());
    let wire = Wire(Mutex::new(Vec::new()), 404);
    assert!(matches!(TransportFetch(&wire).fetch(spec.aff.download()), Err(SpellError::Fetch(_))));
}

#[test]
fn every_error_has_a_key_the_apps_know() {
    for e in [
        SpellError::Empty,
        SpellError::Damaged("x"),
        SpellError::NotInstalled,
        SpellError::Mismatch("x".into()),
        SpellError::Cancelled,
        SpellError::Fetch("x".into()),
        SpellError::Busy,
        SpellError::Word,
        SpellError::Disk("x".into()),
    ] {
        assert!(SpellError::KEYS.contains(&e.key()), "{e}");
    }
}

#[test]
fn an_older_version_serves_until_the_new_one_is_whole() {
    let dir = TempDir::new("spell-versions");
    let (store, old) = (store(&dir), spec());
    let new = DictSpec { version: "2", ..old };
    store.install(&old, &Fake::default(), &|_| {}, &|| false).expect("an install");
    // the app was updated, its catalog names version 2
    assert_eq!(store.status(&new), Status::Other);
    assert_eq!(store.open(&new).expect("the old one").meta().version, "1");
    // an install that fails takes nothing away
    let broken = Fake { changed: Some("de.dic"), ..Fake::default() };
    assert!(store.install(&new, &broken, &|_| {}, &|| false).is_err());
    assert_eq!(store.status(&new), Status::Other);
    assert_eq!(store.open(&new).expect("the old one").meta().version, "1");
    store.install(&new, &Fake::default(), &|_| {}, &|| false).expect("an install");
    assert_eq!(store.status(&new), Status::Installed);
    assert_eq!(store.open(&new).expect("the new one").meta().version, "2");
    // the app that was not updated yet goes on with the new one
    assert!(!store.path(&old, COMPILED).exists());
    assert_eq!(store.status(&old), Status::Other);
    assert_eq!(store.open(&old).expect("the new one").meta().version, "2");
    // removed by either, it is gone for both
    store.remove(&old).expect("a removal");
    assert_eq!((store.status(&old), store.status(&new)), (Status::Absent, Status::Absent));
}

#[test]
fn an_older_version_is_compiled_again_when_its_compiled_file_cannot_be_read() {
    let dir = TempDir::new("spell-layout");
    let (store, old) = (store(&dir), spec());
    let new = DictSpec { version: "2", ..old };
    store.install(&old, &Fake::default(), &|_| {}, &|| false).expect("an install");
    // the compiled file has the layout of an older program (byte 8 is its version)
    let compiled = store.path(&old, COMPILED);
    let good = std::fs::read(&compiled).expect("the compiled file");
    let mut layout = good.clone();
    layout[8] = 0;
    std::fs::write(&compiled, &layout).expect("a file");
    assert_eq!(store.status(&new), Status::Other);
    assert_eq!(store.open(&new).expect("the old one").meta().version, "1");
    assert_eq!(std::fs::read(&compiled).expect("the compiled file"), good);
    // an entry that does not belong to its folder is not believed
    std::fs::write(&compiled, &layout).expect("a file");
    let entry = store.path(&old, ENTRY);
    let text = std::fs::read_to_string(&entry).expect("the entry");
    for bad in [text.replacen('1', "7", 1), text.replace("de.aff", "../de.aff"), String::new()] {
        assert_ne!(bad, text);
        std::fs::write(&entry, bad).expect("a file");
        assert_eq!(store.open(&new).expect_err("no entry"), SpellError::NotInstalled);
        assert_eq!(store.status(&new), Status::Absent);
    }
}

#[test]
fn a_foreign_folder_does_not_keep_a_dictionary_installed() {
    let dir = TempDir::new("spell-foreign");
    let (store, old) = (store(&dir), spec());
    let new = DictSpec { version: "2", ..old };
    store.install(&old, &Fake::default(), &|_| {}, &|| false).expect("an install");
    let foreign = store.path(&old, "mine");
    std::fs::create_dir(&foreign).expect("a folder");
    std::fs::write(foreign.join("x.txt"), "x").expect("a file");
    store.install(&new, &Fake::default(), &|_| {}, &|| false).expect("an install");
    store.remove(&new).expect("a removal");
    assert!(foreign.join("x.txt").exists());
    assert_eq!((store.status(&old), store.status(&new)), (Status::Absent, Status::Absent));
    assert!(!store.path(&new, "de.dic").exists() && !store.path(&old, "de.dic").exists());
}

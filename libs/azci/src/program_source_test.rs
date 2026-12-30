use super::*;
use crate::{cache_trust::Signing, scratch::Scratch, update::{Reported, Seen}};

/// The time of a test: the check of a program that is sent reads the clock too.
fn now() -> u64 {
    crate::clock::now_ms() / 1000
}

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-program-source-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// A program of Linux for x86-64 with `tail` behind its header.
fn elf(tail: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
    bytes[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
    bytes.extend_from_slice(tail.as_bytes());
    bytes
}

/// Puts a release into the source folder `base`, signed by `signer`.
fn publish(base: &Path, signer: &Signing, version: &str, serial: u32, issued: u64, files: &[(&str, &str, &[u8])]) {
    let dir = base.join("azci");
    fs::create_dir_all(&dir).unwrap();
    let mut text = format!("azlin-install-manifest 2\nprogram azci\nversion {version}\nserial {serial}\nissued {issued}\nnext azci --version\n");
    for (platform, level, bytes) in files {
        let name = format!("azci-{platform}{}{level}", if level.is_empty() { "" } else { "-" });
        fs::write(dir.join(&name), bytes).unwrap();
        let sha256 = runtime::sha256(&dir.join(&name)).unwrap();
        text.push_str(&format!("file {platform} {name} {sha256} {}{}{level}\n", bytes.len(), if level.is_empty() { "" } else { " " }));
    }
    fs::write(dir.join("manifest"), &text).unwrap();
    fs::write(dir.join("manifest.sig"), cache_trust::seal_pool_list(signer.signing_keys(), text.as_bytes()).unwrap()).unwrap();
}

fn source<'a>(base: &Path, store: &'a Path, signer: &Signing) -> Source<'a> {
    Source { base: base.display().to_string(), store_root: store, release: Ok(signer.verify_keys()), now_s: now() }
}

fn seen(azci: &str, sha384: &str) -> Seen {
    Seen { reported: Reported { azci: azci.to_string(), target: "x86_64-unknown-linux-musl".to_string(), sha384: sha384.to_string(), ..Reported::default() }, ..Seen::default() }
}

#[test]
fn the_program_of_the_newest_release_is_fetched_once_and_may_go_to_a_node() {
    let dir = folder("fetch");
    let (base, store, signer) = (dir.join("source"), dir.join("store"), Signing::generate().unwrap());
    let (low, high) = (elf("low"), elf("high"));
    publish(&base, &signer, "0.2.0+g0123456789ab", 2, now() - 60, &[("x86_64-linux", "x86-64-v3", &high), ("x86_64-linux", "x86-64-v2", &low), ("aarch64-macos", "", &low)]);
    let from = source(&base, &store, &signer);
    let program = program(&from, None, "linux", "x86_64").unwrap();
    assert_eq!(fs::read(&program.file).unwrap(), low, "the file that runs on every level");
    assert!(program.file.starts_with(store.join("binaries/release")));
    // the source is gone: the kept one is still good, and the check of a node install takes it without a record of its own
    fs::remove_dir_all(base.join("azci")).unwrap();
    assert_eq!(super::program(&from, None, "linux", "x86_64").unwrap(), program);
    assert_eq!(update_record::check_with(&program, Ok(Signing::generate().unwrap().verify_keys())).is_err(), true, "another release key takes nothing");
    assert!(super::program(&from, None, "linux", "aarch64").unwrap_err().contains("manifest"), "nothing for this one was kept");
}

#[test]
fn a_program_that_is_not_the_signed_one_is_refused_and_not_kept() {
    let dir = folder("wrong");
    let (base, store, signer) = (dir.join("source"), dir.join("store"), Signing::generate().unwrap());
    publish(&base, &signer, "0.2.0", 2, now(), &[("x86_64-linux", "", &elf("good"))]);
    fs::write(base.join("azci/azci-x86_64-linux"), elf("evil")).unwrap();
    let from = source(&base, &store, &signer);
    let why = program(&from, None, "linux", "x86_64").unwrap_err();
    assert!(why.contains("is not the file that the release 0.2.0 names"), "{why}");
    let left: Vec<_> = fs::read_dir(store.join("binaries/release")).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().contains("azci-")).collect();
    assert!(left.is_empty(), "{left:?}");
    // a manifest of another key, and one that was changed after it was signed
    publish(&base, &Signing::generate().unwrap(), "0.3.0", 3, now(), &[("x86_64-linux", "", &elf("evil"))]);
    assert!(look(&from).unwrap_err().contains("not signed by the release key"));
    publish(&base, &signer, "0.3.0", 3, now(), &[("x86_64-linux", "", &elf("good"))]);
    let text = fs::read_to_string(base.join("azci/manifest")).unwrap().replace("0.3.0", "9.9.9");
    fs::write(base.join("azci/manifest"), text).unwrap();
    assert!(look(&from).is_err());
}

/// A copy of a program lies in another folder than the signed files, or no signed file lies beside the program at all.
#[test]
fn a_copy_is_named_by_the_files_beside_its_original_or_by_the_newest_release() {
    let dir = folder("copy");
    let (base, store, signer) = (dir.join("source"), dir.join("store"), Signing::generate().unwrap());
    publish(&base, &signer, "0.2.0", 2, now(), &[("x86_64-linux", "", &elf("good"))]);
    let copied = |name: &str, tail: &str| {
        let file = dir.join(name);
        fs::write(&file, elf(tail)).unwrap();
        checked(&file, "linux", "x86_64").unwrap()
    };
    let (good, evil, from) = (copied("good", "good"), copied("evil", "evil"), source(&base, &store, &signer));
    assert_eq!(newest_names(&from, &good), Ok(()));
    assert_eq!(newest_names(&from, &evil).unwrap_err(), "the newest release, azci 0.2.0, has no such file");
    assert!(newest_names(&source(&base, &store, &Signing::generate().unwrap()), &good).unwrap_err().contains("not signed by the release key"));
    assert!(!store.exists(), "nothing is kept");
    let original = base.join("azci/azci-x86_64-linux");
    assert_eq!(update_record::check_beside(&original, &good, &signer.verify_keys()), Ok(()));
    assert!(update_record::check_beside(&original, &evil, &signer.verify_keys()).is_err());
    assert!(update_record::check_beside(&good.file, &good, &signer.verify_keys()).is_err(), "no signed file lies beside this one");
}

#[test]
fn an_older_release_than_the_one_seen_is_refused() {
    let dir = folder("older");
    let (base, store, signer) = (dir.join("source"), dir.join("store"), Signing::generate().unwrap());
    let from = source(&base, &store, &signer);
    publish(&base, &signer, "0.3.0", 7, now(), &[("x86_64-linux", "", &elf("three"))]);
    assert_eq!(look(&from).unwrap().serial, 7);
    publish(&base, &signer, "0.2.0", 6, now(), &[("x86_64-linux", "", &elf("two"))]);
    assert!(look(&from).unwrap_err().contains("serial 6, and 7 was seen"));
    assert_eq!(kept(&store, &signer.verify_keys(), now()).unwrap().version, "0.3.0");
    publish(&base, &signer, "0.4.0", 8, now(), &[("x86_64-linux", "", &elf("four"))]);
    assert_eq!(look(&from).unwrap().version, "0.4.0");
}

#[test]
fn a_manifest_that_is_old_early_or_damaged_is_none() {
    let now = now();
    let good = format!("azlin-install-manifest 1\nprogram azci\nversion 0.2.0\nserial 2\nissued {now}\nfile x86_64-linux azci-x86_64-linux {} 5\n", "a".repeat(64));
    assert_eq!(parse(good.as_bytes(), now).unwrap().files.len(), 1);
    for (from, to, why) in [
        ("program azci", "program azproxy", "not the one of azci"),
        ("azlin-install-manifest 1", "azlin-install-manifest 9", "does not start"),
        ("version 0.2.0", "version ../x", "no version"),
        ("serial 2", "serial two", "no serial"),
        ("issued", "was", "when it was made"),
        (" 5\n", " 0\n", "is damaged"),
        (" 5\n", " 5 v2 v3\n", "words"),
        ("azci-x86_64-linux ", "../azci ", "is damaged"),
        (&"a".repeat(64), "abc", "is damaged"),
    ] {
        let error = parse(good.replace(from, to).as_bytes(), now).unwrap_err();
        assert!(error.contains(why), "{to}: {error}");
    }
    let twice = format!("{good}{}", good.lines().last().unwrap());
    assert!(parse(twice.as_bytes(), now).unwrap_err().contains("twice"));
    assert!(parse(good.as_bytes(), now + 401 * 86_400).unwrap_err().contains("401 days ago"));
    assert!(parse(good.as_bytes(), now - 3 * 86_400).unwrap_err().contains("from the future"));
    assert!(parse(b"\xff\xfe", now).is_err());
    // a platform that no node has is left out, not an error
    assert_eq!(parse(good.replace("x86_64-linux azci", "riscv64-linux azci").as_bytes(), now).unwrap().files, Vec::new());
    let of_windows = parse(good.replace("x86_64-linux azci", "x86_64-windows azci").as_bytes(), now).unwrap();
    assert!(of_windows.file("windows", "x86_64").is_some() && of_windows.file("linux", "x86_64").is_none());
}

#[test]
fn an_update_is_there_when_the_newest_release_is_newer_whatever_built_this_program() {
    let dir = folder("state");
    let (base, store, signer) = (dir.join("source"), dir.join("store"), Signing::generate().unwrap());
    let keys = signer.verify_keys();
    let state = |have: &str, newest: Option<&Newest>| state_of(&seen(have, "cd"), "linux", "x86_64", &store, None, Some(&keys), newest);
    assert_eq!(state("0.1.0+gaaaaaaaaaaaa", None), MachineUpdate::Unknown, "no release was seen here");
    publish(&base, &signer, "0.2.0+gbbbbbbbbbbbb", 2, now(), &[("x86_64-linux", "x86-64-v2", &elf("two"))]);
    let newest = look(&source(&base, &store, &signer)).unwrap();
    assert_eq!(state("0.2.0+gbbbbbbbbbbbb", Some(&newest)), MachineUpdate::Current);
    assert_eq!(state("0.1.9+gaaaaaaaaaaaa", Some(&newest)), MachineUpdate::Available("0.2.0+gbbbbbbbbbbbb".to_string()));
    assert_eq!(state("0.2.1-night+gaaaaaaaaaaaa", Some(&newest)), MachineUpdate::Current, "a newer one is not taken back");
    assert_eq!(state("0.2.0+gcccccccccccc", Some(&newest)), MachineUpdate::Other("0.2.0+gbbbbbbbbbbbb".to_string()), "nothing says which of the two is newer");
    assert_eq!(state("", Some(&newest)), MachineUpdate::Unknown);
    assert_eq!(state_of(&seen("0.1.0", ""), "linux", "aarch64", &store, None, Some(&keys), Some(&newest)), MachineUpdate::Unknown, "no program for it");
}

#[test]
fn a_program_that_a_person_put_here_goes_before_the_release() {
    let dir = folder("here");
    let (beside, store, signer) = (dir.join("bin"), dir.join("store"), Signing::generate().unwrap());
    fs::create_dir_all(&beside).unwrap();
    let file = beside.join("azci-x86_64-unknown-linux-musl");
    fs::write(&file, elf("own")).unwrap();
    let from = Source { base: "relative".to_string(), ..source(&dir, &store, &signer) };
    assert!(program(&from, Some(&beside), "linux", "x86_64").unwrap_err().contains("signed record of this program is missing"));
    let own = checked(&file, "linux", "x86_64").unwrap();
    let text = update_record::text_of(&own);
    let (record, signature) = update_record::files_of(&file);
    fs::write(record, &text).unwrap();
    fs::write(signature, cache_trust::seal_pool_list(signer.signing_keys(), text.as_bytes()).unwrap()).unwrap();
    assert_eq!(program(&from, Some(&beside), "linux", "x86_64").unwrap(), own);
    let keys = signer.verify_keys();
    let state = |sha384: &str| state_of(&seen("0.1.0", sha384), "linux", "x86_64", &store, Some(&beside), Some(&keys), None);
    assert_eq!(state(&own.sha384), MachineUpdate::Current);
    assert_eq!(state("cd"), MachineUpdate::Available(own.sha384[..12].to_string()));
    assert!(checked(&file, "linux", "aarch64").unwrap_err().contains("the node is linux aarch64"));
    assert!(program(&from, None, "linux", "x86_64").unwrap_err().contains("neither an https address"));
}

#[test]
fn a_release_replaces_only_what_is_older_and_a_file_of_a_person_always_goes() {
    let dir = folder("stays");
    let (base, store, signer) = (dir.join("source"), dir.join("store"), Signing::generate().unwrap());
    publish(&base, &signer, "0.2.0+gbbbbbbbbbbbb", 2, now(), &[("x86_64-linux", "", &elf("two"))]);
    let fetched = program(&source(&base, &store, &signer), None, "linux", "x86_64").unwrap().file;
    assert_eq!(release_of_program(&fetched).as_deref(), Some("0.2.0+gbbbbbbbbbbbb"));
    for older in ["", "0.1.9+gaaaaaaaaaaaa", "0.2.0-night+gaaaaaaaaaaaa", "0.2.0+gbbbbbbbbbbbb"] {
        assert_eq!(stays(older, &fetched), None, "{older}");
    }
    for keeps in ["0.2.1+gaaaaaaaaaaaa", "0.2.0+gaaaaaaaaaaaa"] {
        assert!(stays(keeps, &fetched).unwrap().contains(keeps));
    }
    let own = store.join("binaries/azci-x86_64-unknown-linux-musl");
    fs::write(&own, elf("own")).unwrap();
    assert_eq!((release_of_program(&own), stays("9.9.9", &own)), (None, None));
}

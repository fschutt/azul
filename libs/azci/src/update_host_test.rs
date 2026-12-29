use std::{fs, path::Path};

use azlin_update_flow::flow::End;

use super::*;
use crate::{machine_update::tests::Made, cache_trust, cache_trust::Signing, scratch::Scratch};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-update-host-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// A program that says `azci <version>`; `tail` makes two of one version different files.
fn says(version: &str, tail: &str) -> String {
    format!("#!/bin/sh\necho \"azci {version}\"\n# {tail}\n")
}

/// The program of this test's computer: `bin/azci`, which says `version`.
fn here(dir: &Path, version: &str) -> Here {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    crate::scratch::write_exe(&bin.join("azci"), &says(version, "installed")).unwrap();
    Here { program: bin.join("azci"), azci: version.to_string(), os: "linux", arch: "x86_64", levels: vec!["x86-64-v3", "x86-64-v2"] }
}

/// Puts a release into `dir/host`, signed by `signer`: for each file its platform, its level and its text.
fn publish(dir: &Path, signer: &Signing, version: &str, serial: u32, files: &[(&str, &str, &str)]) {
    let azci = dir.join("host/azci");
    fs::create_dir_all(&azci).unwrap();
    let mut text = format!("azlin-install-manifest 2\nprogram azci\nversion {version}\nserial {serial}\nissued {}\n", crate::clock::now_s());
    for (platform, level, program) in files {
        let name = format!("azci-{platform}-{level}");
        fs::write(azci.join(&name), program).unwrap();
        let sha256 = runtime::sha256(&azci.join(&name)).unwrap();
        text.push_str(format!("file {platform} {name} {sha256} {} {level}", program.len()).trim_end());
        text.push('\n');
    }
    fs::write(azci.join("manifest"), &text).unwrap();
    fs::write(azci.join("manifest.sig"), cache_trust::seal_pool_list(signer.signing_keys(), text.as_bytes()).unwrap()).unwrap();
}

fn source<'a>(dir: &Path, store: &'a Path, signer: &Signing) -> Source<'a> {
    Source { base: dir.join("host").display().to_string(), store_root: store, release: Ok(signer.verify_keys()), now_s: crate::clock::now_s() }
}

fn apply(source: &Source, here: &Here) -> Result<Applied, Trouble> {
    super::apply(source, here, &mut Made::default(), &mut |_| {})
}

/// Whether the new program runs.
fn is_done(applied: &Result<Applied, Trouble>) -> bool {
    matches!(applied, Ok(Applied::Ran(Report { end: End::Done { .. }, .. })))
}

fn text_of(file: &Path) -> String {
    fs::read_to_string(file).unwrap()
}

/// That nothing beside the program was changed, and that it is the one of the start.
fn untouched(here: &Here) {
    assert!(text_of(&here.program).contains("installed"));
    for name in ["azci.next", "azci.prev"] {
        assert!(!here.program.with_file_name(name).exists(), "{name}");
    }
}

#[test]
fn a_newer_release_takes_the_place_with_the_best_level_and_leaves_its_serial() {
    let dir = folder("newer");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0+gaaaaaaaaaaaa"));
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "low")), ("x86_64-linux", "x86-64-v3", &says("0.2.0", "good")), ("x86_64-linux", "x86-64-v4", &says("0.2.0", "high"))]);
    let from = source(&dir, &store, &signer);
    assert_eq!(standing(&here, &program_source::look(&from).unwrap()).unwrap(), Standing::Behind);
    let done = apply(&from, &here);
    assert!(is_done(&done), "{done:?}");
    let previous = Files::of(&here.program).prev;
    assert!(text_of(&here.program).contains("good"));
    assert!(text_of(&previous).contains("installed"));
    assert_eq!(text_of(&here.serial_file()), "4\n");
    let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(here.serial_file()).unwrap().permissions()) & 0o777;
    assert_eq!(mode, 0o644, "another user than root asks for the next one");
    assert!(!store.join("binaries/release/azci-x86_64-linux-x86-64-v3").exists(), "no second copy stays");
    // the same release again: it is the file of the release, whatever this process says about itself
    let Applied::Stayed { standing, newest } = apply(&from, &here).unwrap() else { panic!("it was replaced again") };
    assert_eq!(standing, Standing::Current);
    assert!(standing.sentence(&here, &newest).starts_with("azci 0.2.0 is the newest release, of 20"));
    // the serial of an update that was ended before its last step is written now
    for before in [None, Some("3\n")] {
        fs::remove_file(here.serial_file()).unwrap();
        if let Some(before) = before {
            fs::write(here.serial_file(), before).unwrap();
        }
        assert!(matches!(apply(&from, &here), Ok(Applied::Stayed { standing: Standing::Current, .. })));
        assert_eq!(text_of(&here.serial_file()), "4\n", "{before:?}");
    }
}

#[test]
fn who_may_not_write_there_is_told_so_and_only_when_there_is_something_to_do() {
    let dir = folder("closed");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0"));
    let bin = here.program.parent().unwrap().to_path_buf();
    let mode = |mode: u32| fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    let from = source(&dir, &store, &signer);
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "good"))]);
    mode(0o555);
    // root may write everywhere
    let is_closed = fs::write(bin.join("probe"), "").is_err();
    let done = apply(&from, &here);
    mode(0o755);
    if !is_closed {
        return;
    }
    assert_eq!(done, Err(Trouble::NotYours(bin.clone())));
    untouched(&here);
    // the program is the one of the release already
    publish(&dir, &signer, "0.1.0", 5, &[("x86_64-linux", "x86-64-v2", &text_of(&here.program))]);
    mode(0o555);
    let done = apply(&from, &here);
    mode(0o755);
    assert!(matches!(done, Ok(Applied::Stayed { standing: Standing::Current, .. })), "{done:?}");
}

#[test]
fn a_level_that_the_processor_does_not_run_is_left_for_the_next_one() {
    let dir = folder("level");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0"));
    let ill = "#!/bin/sh\nkill -ILL $$\n";
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "low")), ("x86_64-linux", "x86-64-v3", ill)]);
    assert!(is_done(&apply(&source(&dir, &store, &signer), &here)));
    assert!(text_of(&here.program).contains("low"));

    let dir = folder("no-level");
    let (store, here) = (dir.join("store"), super::tests::here(&dir, "0.1.0"));
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", ill), ("x86_64-linux", "x86-64-v3", ill)]);
    assert_eq!(apply(&source(&dir, &store, &signer), &here), Err(Trouble::NoLevelRuns { version: "0.2.0".into(), tried: vec!["x86-64-v3".into(), "x86-64-v2".into()] }));
    untouched(&here);
}

#[test]
fn an_older_release_a_wrong_key_and_a_damaged_file_change_nothing() {
    let dir = folder("refused");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0"));
    let from = source(&dir, &store, &signer);
    let good = says("0.2.0", "good");
    // the program came from release 9; the host gives release 8, whose version is higher
    fs::write(here.serial_file(), "9\n").unwrap();
    publish(&dir, &signer, "0.2.0", 8, &[("x86_64-linux", "x86-64-v2", &good)]);
    assert_eq!(apply(&from, &here), Err(Trouble::Older { release: 8, installed: 9 }));
    untouched(&here);
    // another key signed it
    publish(&dir, &Signing::generate().unwrap(), "0.2.0", 10, &[("x86_64-linux", "x86-64-v2", &good)]);
    assert!(matches!(apply(&from, &here), Err(Trouble::Host(_))));
    untouched(&here);
    // the file is not the one of the manifest: another of the same length, and a part of it
    for wrong in [good.replace("good", "evil"), good[..20].to_string()] {
        publish(&dir, &signer, "0.2.0", 10, &[("x86_64-linux", "x86-64-v2", &good)]);
        fs::write(dir.join("host/azci/azci-x86_64-linux-x86-64-v2"), wrong).unwrap();
        assert!(matches!(apply(&from, &here), Err(Trouble::Host(_))));
        untouched(&here);
    }
    // it says another version than the manifest
    publish(&dir, &signer, "0.2.0", 10, &[("x86_64-linux", "x86-64-v2", &says("0.3.0", "other"))]);
    assert!(matches!(apply(&from, &here), Err(Trouble::NotReplaced(NotReplaced::DoesNotFit(_)))));
    untouched(&here);
    // no host
    fs::remove_dir_all(dir.join("host")).unwrap();
    assert!(matches!(apply(&from, &here), Err(Trouble::Host(_))));
    untouched(&here);
    assert_eq!(text_of(&here.serial_file()), "9\n");
}

#[test]
fn the_serial_says_which_release_is_later_and_without_one_the_version_does() {
    let dir = folder("standing");
    let (store, signer) = (dir.join("store"), Signing::generate().unwrap());
    publish(&dir, &signer, "0.2.0", 5, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "release"))]);
    let newest = program_source::look(&source(&dir, &store, &signer)).unwrap();
    for (azci, serial, expected) in [
        // a person put it there
        ("0.1.9", None, Standing::Behind),
        ("0.2.0+gaaaaaaaaaaaa", None, Standing::OtherBuild),
        ("0.3.0", None, Standing::Ahead),
        // it came from the host: a later release may take a version back
        ("0.1.9", Some("4"), Standing::Behind),
        ("0.2.0+gaaaaaaaaaaaa", Some("4"), Standing::Behind),
        ("0.3.0", Some("4"), Standing::Behind),
        // the program before was put back, or another build lies there
        ("0.1.9", Some("5"), Standing::Behind),
        ("0.3.0", Some("0005\n"), Standing::Ahead),
    ] {
        let here = here(&dir, azci);
        let _ = fs::remove_file(here.serial_file());
        if let Some(serial) = serial {
            fs::write(here.serial_file(), serial).unwrap();
        }
        assert_eq!(standing(&here, &newest), Ok(expected), "{azci} {serial:?}");
    }
    let arm = Here { arch: "aarch64", ..here(&dir, "0.1.0") };
    assert_eq!(standing(&arm, &newest), Ok(Standing::NoProgram));
    assert!(matches!(apply(&source(&dir, &store, &signer), &arm), Err(Trouble::NoProgram { .. })));
    // a file that holds something else, or that cannot be read, is not "no serial"
    let here = here(&dir, "0.1.0");
    for wrong in ["", "five", "-1", "123456789012345678901"] {
        fs::write(here.serial_file(), wrong).unwrap();
        assert!(matches!(standing(&here, &newest), Err(Trouble::Serial(_))), "{wrong:?}");
    }
    fs::remove_file(here.serial_file()).unwrap();
    std::os::unix::fs::symlink("nowhere", here.serial_file()).unwrap();
    assert!(matches!(standing(&here, &newest), Err(Trouble::Serial(_))));
}

#[test]
fn a_second_update_at_once_is_refused_and_one_after_a_rollback_is_taken() {
    let dir = folder("twice");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0"));
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "good"))]);
    let from = source(&dir, &store, &signer);
    let lock = here.program.with_file_name(".azci.serial.lock");
    let held = fsio::lock_file(&lock).unwrap().unwrap();
    assert_eq!(apply(&from, &here), Err(Trouble::Busy(lock)));
    untouched(&here);
    drop(held);
    assert!(is_done(&apply(&from, &here)));
    fs::copy(Files::of(&here.program).prev, &here.program).unwrap();
    assert!(text_of(&here.program).contains("installed"));
    assert!(is_done(&apply(&from, &here)));
    assert!(text_of(&here.program).contains("good"));
}

#[test]
fn the_answer_has_the_keys_of_an_update_from_a_network() {
    let dir = folder("answer");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0"));
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "good"))]);
    let from = source(&dir, &store, &signer);
    let newest = program_source::look(&from).unwrap();
    let shown = machine(&here, &newest, standing(&here, &newest).unwrap());
    assert_eq!((shown["state"].as_str(), shown["latest"].as_str(), shown["this_machine"].as_bool()), (Some("behind"), Some("0.2.0"), Some(true)));
    let done = answer("the host", &here, &apply(&from, &here).unwrap());
    assert_eq!((done["updated"].as_bool(), done["from"].as_str(), done["to"].as_str(), done["source"].as_str()), (Some(true), Some("0.1.0"), Some("0.2.0"), Some("the host")));
    assert!(done["serial_not_written"].is_null());
    let again = answer("the host", &here, &apply(&from, &here).unwrap());
    assert_eq!((again["updated"].as_bool(), again["state"].as_str()), (Some(false), Some("current")));
}

#[test]
fn a_release_that_does_not_work_goes_back_and_leaves_no_serial() {
    let dir = folder("bad-release");
    let (store, signer, here) = (dir.join("store"), Signing::generate().unwrap(), here(&dir, "0.1.0"));
    publish(&dir, &signer, "0.2.0", 4, &[("x86_64-linux", "x86-64-v2", &says("0.2.0", "broken"))]);
    let Ok(Applied::Ran(report)) = apply(&source(&dir, &store, &signer), &here) else { panic!("no update") };
    assert!(matches!(report.end, End::WentBack { .. }), "{report:?}");
    assert!(text_of(&here.program).contains("installed"));
    assert!(!here.serial_file().exists() && !Files::of(&here.program).new_serial.exists());
    // the next release is taken
    publish(&dir, &signer, "0.2.1", 5, &[("x86_64-linux", "x86-64-v2", &says("0.2.1", "good"))]);
    assert!(is_done(&apply(&source(&dir, &store, &signer), &here)));
    assert_eq!(text_of(&here.serial_file()), "5\n");
}

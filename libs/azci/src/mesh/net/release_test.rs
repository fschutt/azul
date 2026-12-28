use super::*;
use crate::mesh::net::{
    keys::{Identity, Owner},
    members,
    scratch,
};

fn release(version: &str) -> Release {
    Release { version: version.to_string(), target: "x86_64-unknown-linux-musl".to_string(), id: format!("sha384:{}", "ab".repeat(48)), size: 2 << 20, issued: 1_765_000_000 }
}

#[test]
fn a_signed_record_opens_for_its_owner_and_for_nobody_else() {
    let (owner, other) = (Owner::generate().unwrap(), Owner::generate().unwrap());
    let envelope = release("0.1.1").sign(&owner).unwrap();
    assert_eq!(Release::open(&envelope, &owner.verify).unwrap(), release("0.1.1"));
    assert!(Release::open(&envelope, &other.verify).unwrap_err().contains("another owner"));
}

#[test]
fn a_record_that_was_changed_does_not_open() {
    let owner = Owner::generate().unwrap();
    let mut envelope = release("0.1.1").sign(&owner).unwrap();
    let body = unhex(envelope["body"].as_str().unwrap(), MAX_RELEASE_RECORD).unwrap();
    let changed = String::from_utf8(body).unwrap().replace("0.1.1", "9.9.9");
    envelope["body"] = json!(hex(changed.as_bytes()));
    assert!(Release::open(&envelope, &owner.verify).unwrap_err().contains("verify"));
    let mut no_sig = release("0.1.1").sign(&owner).unwrap();
    no_sig.as_object_mut().unwrap().remove("sig");
    assert!(Release::open(&no_sig, &owner.verify).is_err());
    assert!(Release::open(&json!({"v": 2}), &owner.verify).is_err());
}

#[test]
fn a_record_with_a_size_or_a_name_out_of_range_is_refused_even_when_signed() {
    let owner = Owner::generate().unwrap();
    let keys = &owner.verify;
    let mut small = release("0.1.1");
    small.size = 10;
    assert!(Release::open(&small.sign(&owner).unwrap(), keys).unwrap_err().contains("bytes"));
    let mut huge = release("0.1.1");
    huge.size = MAX_RELEASE_BYTES + 1;
    assert!(Release::open(&huge.sign(&owner).unwrap(), keys).is_err());
    let mut id = release("0.1.1");
    id.id = "sha384:abc".to_string();
    assert!(Release::open(&id.sign(&owner).unwrap(), keys).is_err());
    let mut target = release("0.1.1");
    target.target = "../etc".to_string();
    assert!(Release::open(&target.sign(&owner).unwrap(), keys).is_err());
    assert!(Release::open(&release("v1").sign(&owner).unwrap(), keys).is_err(), "a version starts with a digit");
}

#[test]
fn versions_compare_by_their_numbers() {
    assert!(newer("0.1.1", "0.1.0"));
    assert!(newer("0.2.0", "0.1.9"));
    assert!(newer("0.10.0", "0.9.0"), "numbers, not text");
    assert!(newer("1", "0.9.9"));
    assert!(!newer("0.1.0", "0.1.0"));
    assert!(!newer("0.1", "0.1.0"), "a missing number is 0");
    assert!(!newer("0.1.0", "0.1.1"));
    assert!(newer("1.0.0", "1.0.0-rc1"), "a release is newer than its candidate");
    assert!(!newer("1.0.0-rc1", "1.0.0"));
}

#[test]
fn a_prerelease_sorts_below_its_release_and_above_the_release_before() {
    assert!(newer("0.1.1", "0.1.1-night"));
    assert!(!newer("0.1.1-night", "0.1.1"));
    assert!(newer("0.1.1-night", "0.1.0"));
    assert!(!newer("0.1.0", "0.1.1-night"));
    assert!(!newer("0.1.1-night", "0.1.1-night"), "the same version is not newer");
    assert!(newer("0.1.1-night+g1234abcd", "0.1.0+gunknown"), "what --version says of a night build");
}

#[test]
fn a_hyphen_in_the_build_part_makes_no_prerelease() {
    assert!(!newer("0.1.1", "0.1.1+g1234-dirty"), "the build is ignored: the same version");
    assert!(!newer("0.1.1+g1234-dirty", "0.1.1"));
    assert!(!newer("0.1.1+g1234-dirty", "0.1.1+g5678"));
    assert!(newer("0.1.2+g1234-dirty", "0.1.1"));
    assert!(newer("0.1.1+g1234-dirty", "0.1.1-night"), "a dirty build of the release is the release");
    assert!(!newer("0.1.1-night+g1234", "0.1.1+g5678-dirty"));
}

#[test]
fn the_build_part_is_not_part_of_the_version() {
    assert_eq!(base_version("0.1.0+gunknown"), "0.1.0");
    assert_eq!(base_version("0.1.0"), "0.1.0");
    assert_eq!(base_version("1.0.0-rc1+g1a2b3c4d5e6f"), "1.0.0-rc1");
    assert_eq!(base_version(""), "");
    assert!(valid_version("0.1.0+g1a2b3c4d5e6f"), "what --version says is a version");
    assert!(!newer("0.1.0+gunknown", "0.1.0"), "the same numbers are not newer");
    assert!(newer("0.1.1", "0.1.0+gunknown"));
}

#[test]
fn targets_and_versions_are_words_of_a_file_name() {
    assert!(valid_target("x86_64-unknown-linux-musl"));
    assert!(valid_target("aarch64-apple-darwin"));
    assert!(valid_target("x86_64-unknown-linux-musl-x86-64-v3"), "the kind of a file of a processor level");
    for bad in ["", "ab", "X86", "a/b", "a b", "..", &"a".repeat(65)] {
        assert!(!valid_target(bad), "{bad:?}");
    }
    assert!(valid_version("0.1.1"));
    assert!(valid_version("1.0.0-rc1+7"));
    for bad in ["", "v1", "1 2", "1/2", &"1".repeat(33)] {
        assert!(!valid_version(bad), "{bad:?}");
    }
}

#[test]
fn a_machine_takes_the_file_of_its_system_and_cpu() {
    assert!(target_fits("linux", "x86_64", "x86_64-unknown-linux-musl"));
    assert!(target_fits("linux", "x86_64", "x86_64-unknown-linux-gnu"));
    assert!(target_fits("linux", "x86_64", "x86_64-unknown-linux-musl-x86-64-v2"), "a kind with a processor level is a file of its system");
    assert!(!target_fits("linux", "aarch64", "x86_64-unknown-linux-musl-x86-64-v2"));
    assert!(!target_fits("linux", "x86_64", "aarch64-unknown-linux-musl"));
    assert!(target_fits("macos", "aarch64", "aarch64-apple-darwin"));
    assert!(!target_fits("macos", "aarch64", "x86_64-apple-darwin"));
    assert!(!target_fits("macos", "aarch64", "aarch64-unknown-linux-musl"));
    assert!(target_fits("windows", "x86_64", "x86_64-pc-windows-msvc"));
    assert!(!target_fits("freebsd", "x86_64", "x86_64-unknown-linux-musl"));
}

#[test]
fn a_program_starts_like_one_for_its_target() {
    assert!(program_magic_fits(b"\x7fELF", "x86_64-unknown-linux-musl"));
    assert!(!program_magic_fits(b"\x7fELF", "aarch64-apple-darwin"));
    assert!(program_magic_fits(&[0xcf, 0xfa, 0xed, 0xfe], "aarch64-apple-darwin"));
    assert!(program_magic_fits(b"MZ\x90\x00", "x86_64-pc-windows-msvc"));
    assert!(!program_magic_fits(b"#!/b", "x86_64-unknown-linux-musl"));
    assert!(!program_magic_fits(b"\x7fELF", "riscv"));
}

#[test]
fn a_file_of_a_package_manager_is_not_replaced() {
    assert_eq!(owned_by(Path::new("/usr/bin/azci")), Some("the packages of the system"));
    assert_eq!(owned_by(Path::new("/opt/homebrew/bin/azci")), Some("Homebrew"));
    assert_eq!(owned_by(Path::new("/nix/store/abc-azci/bin/azci")), Some("Nix"));
    assert_eq!(owned_by(Path::new("/snap/azci/current/azci")), Some("snap"));
    assert_eq!(owned_by(Path::new("/home/me/.local/bin/azci")), None);
    assert_eq!(owned_by(Path::new("/usr/local/bin/azci-not-a-link")), None);
}

/// A mesh of one with a founder, and a file that looks like a program of 2 MB.
fn founded(name: &str) -> (Home, Owner, PathBuf, crate::scratch::Scratch) {
    let keep1 = scratch(name);
    let home = Home::at(keep1.to_path_buf());
    let (owner, founder) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let _ = members::found(&home, &owner, &founder, "pc", "home").unwrap();
    let file = home.dir.join("azci-x86_64-unknown-linux-musl");
    let mut bytes = b"\x7fELF".to_vec();
    bytes.resize(2 << 20, 7);
    fs::write(&file, bytes).unwrap();
    (home, owner, file, keep1)
}

#[test]
fn the_founder_publishes_and_every_record_is_found_again() {
    let (home, owner, file, _kept) = founded("release-publish");
    let keys = &owner.verify;
    let (envelope, published) = publish(&home, &owner, &file, "0.1.1", "x86_64-unknown-linux-musl").unwrap();
    assert_eq!(published.size, 2 << 20);
    assert!(blob_file(&home, &published.id).is_file(), "the file is kept by its hash");
    let (again, held) = load(&home, keys, "x86_64-unknown-linux-musl").unwrap().unwrap();
    assert_eq!(held, published);
    assert_eq!(again, envelope);
    assert!(load(&home, keys, "aarch64-apple-darwin").unwrap().is_none());
    let said = summary(&home, keys);
    assert_eq!(said["x86_64-unknown-linux-musl"]["version"], "0.1.1");
    assert_eq!(said["x86_64-unknown-linux-musl"]["id"], published.id.as_str());
    assert!(load(&home, &Owner::generate().unwrap().verify, "x86_64-unknown-linux-musl").is_err(), "another owner's key does not open it");
}

#[test]
fn the_file_of_each_processor_level_is_its_own_record() {
    let (home, owner, file, _kept) = founded("release-levels");
    let keys = &owner.verify;
    let (v2, v3) = ("x86_64-unknown-linux-musl-x86-64-v2", "x86_64-unknown-linux-musl-x86-64-v3");
    publish(&home, &owner, &file, "0.1.1", v2).unwrap();
    publish(&home, &owner, &file, "0.1.1", v3).unwrap();
    assert_eq!(load(&home, keys, v2).unwrap().unwrap().1.target, v2);
    assert_eq!(load(&home, keys, v3).unwrap().unwrap().1.target, v3);
    assert!(load(&home, keys, "x86_64-unknown-linux-musl").unwrap().is_none(), "no record without a level");
    let said = summary(&home, keys);
    assert_eq!(said[v2]["version"], "0.1.1");
    assert_eq!(said[v3]["version"], "0.1.1");
    // a record is kept for its own kind only
    let (envelope, _) = load(&home, keys, v2).unwrap().unwrap();
    assert_ne!(Release::open(&envelope, keys).unwrap().target, v3);
}

#[test]
fn an_older_version_is_not_published_over_a_newer_one() {
    let (home, owner, file, _kept) = founded("release-older");
    publish(&home, &owner, &file, "0.2.0", "x86_64-unknown-linux-musl").unwrap();
    assert!(publish(&home, &owner, &file, "0.1.9", "x86_64-unknown-linux-musl").unwrap_err().contains("older"));
    assert!(publish(&home, &owner, &file, "0.2.0", "x86_64-unknown-linux-musl").is_ok(), "the same version again replaces the file");
}

#[test]
fn a_file_that_is_no_program_or_not_the_size_of_one_is_not_published() {
    let (home, owner, file, _kept) = founded("release-refuse");
    let script = home.dir.join("script");
    let mut bytes = b"#!/b".to_vec();
    bytes.resize(2 << 20, b'x');
    fs::write(&script, bytes).unwrap();
    assert!(publish(&home, &owner, &script, "0.1.1", "x86_64-unknown-linux-musl").unwrap_err().contains("start like a program"));
    let tiny = home.dir.join("tiny");
    fs::write(&tiny, b"\x7fELF").unwrap();
    assert!(publish(&home, &owner, &tiny, "0.1.1", "x86_64-unknown-linux-musl").is_err());
    assert!(publish(&home, &owner, &file, "one", "x86_64-unknown-linux-musl").is_err());
    assert!(publish(&home, &owner, &file, "0.1.1", "../x").is_err());
    let stranger = Owner::generate().unwrap();
    assert!(publish(&home, &stranger, &file, "0.1.1", "x86_64-unknown-linux-musl").unwrap_err().contains("owner key"));
}

#[test]
fn a_record_that_is_taken_over_does_not_replace_a_newer_one() {
    let (home, owner, file, _kept) = founded("release-keep");
    let (_, newest) = publish(&home, &owner, &file, "0.3.0", "x86_64-unknown-linux-musl").unwrap();
    let old = release("0.2.0");
    let envelope = old.sign(&owner).unwrap();
    assert_eq!(keep(&home, &envelope, &old, None), Ok(false));
    let held = load(&home, &owner.verify, "x86_64-unknown-linux-musl").unwrap().unwrap().1;
    assert_eq!(held, newest);
    let newer_one = release("0.4.0");
    assert_eq!(keep(&home, &newer_one.sign(&owner).unwrap(), &newer_one, None), Ok(true));
    assert_eq!(load(&home, &owner.verify, "x86_64-unknown-linux-musl").unwrap().unwrap().1.version, "0.4.0");
}

/// The program at `file` runs, with its updates in the folder of the network.
fn runs(home: &Home, version: &str, file: &Path) -> impl Fn() -> Result<Running, String> {
    let running = (version.to_string(), file.to_path_buf(), Files::of(&home.dir.join("azci")));
    move || Ok(Running { version: running.0.clone(), file: running.1.clone(), files: running.2.clone() })
}

/// A release whose id is the one of the bytes of `file`.
fn release_of(file: &Path, version: &str) -> Release {
    Release { id: blobs::id_of_file(file).unwrap(), size: fs::metadata(file).unwrap().len(), ..release(version) }
}

fn open_update(files: &Files) -> azlin_update_flow::journal::Place {
    use azlin_update_flow::{check::Findings, journal::{Journal, Place, Stage, FORMAT}};
    let place = Place::new(&files.state);
    let journal = Journal { format: FORMAT, part: "azci".into(), from: "1".into(), to: "2".into(), stage: Stage::PutIn, began_ms: 1, times: Vec::new(), before: Findings::default(), copy: None, why: None };
    place.write(&journal).unwrap();
    place
}

#[test]
fn a_release_that_an_update_brings_is_handed_on_only_when_this_machine_runs_it() {
    let (home, owner, file, _kept) = founded("release-trial");
    let target = "x86_64-unknown-linux-musl";
    let coming = release_of(&file, "98.0.0");
    keep_for_trial(&home, &coming.sign(&owner).unwrap(), &coming, &file).unwrap();
    let held = load(&home, &owner.verify, target).unwrap().unwrap().1;
    assert_eq!(held, coming, "the watch of this machine finds the record before the program is replaced");
    assert!(is_on_trial(&home, &held, &runs(&home, "0.2.0", &file)), "the old program runs: before the end, and after a way back");
    assert!(is_on_trial(&home, &held, &|| Err("not known".to_string())));
    assert!(summary(&home, &owner.verify).get(target).is_none(), "nobody hears of it");
    assert!(!is_on_trial(&home, &held, &runs(&home, "98.0.0", &file)), "the new program runs");
    // what the owner publishes here is no trial, whatever this machine runs
    let (_, published) = publish(&home, &owner, &file, "99.0.0", target).unwrap();
    assert!(!is_on_trial(&home, &published, &runs(&home, "0.2.0", &file)));
    assert_eq!(summary(&home, &owner.verify)[target]["version"], "99.0.0");
}

#[test]
fn another_build_of_the_same_version_and_an_update_that_is_open_keep_a_release_back() {
    let (home, owner, file, _kept) = founded("release-same-version");
    let coming = release_of(&file, "98.0.0");
    let old_build = home.dir.join("old-build");
    fs::write(&old_build, b"\x7fELF another build of 98.0.0").unwrap();
    keep_for_trial(&home, &coming.sign(&owner).unwrap(), &coming, &file).unwrap();
    assert!(is_on_trial(&home, &coming, &runs(&home, "98.0.0", &old_build)), "the version is the same and the program is not");
    // the new program runs already and its tests are not over, or the update was broken off there
    let running = runs(&home, "98.0.0", &file);
    let place = open_update(&running().unwrap().files);
    assert!(is_on_trial(&home, &coming, &running));
    fs::write(place.folder().join("update.json"), "x").unwrap();
    assert!(is_on_trial(&home, &coming, &running), "nobody knows whether it is over");
    place.clear().unwrap();
    assert!(!is_on_trial(&home, &coming, &running));
}

#[cfg(unix)]
mod swap {
    use super::*;

    /// A program that says `azci <version>` when it is asked its version.
    fn program(dir: &Path, name: &str, says: &str) -> PathBuf {
        let path = dir.join(name);
        crate::scratch::write_exe(&path, &format!("#!/bin/sh\necho \"azci {says}\"\n")).unwrap();
        path
    }

    /// What an update does with the files: beside the program, a copy of the old one, a rename.
    fn install(file: &Path, exe: &Path, version: &str, digest: Digest) -> Result<PathBuf, NotReplaced> {
        let new = stage(file, exe, version, digest)?;
        let prev = crate::machine_update::Files::of(exe).prev;
        fs::copy(exe, &prev).unwrap();
        fs::rename(new, exe).unwrap();
        Ok(prev)
    }

    /// [`install`] with the digest that the file has.
    fn swap_in(file: &Path, exe: &Path, version: &str) -> Result<PathBuf, NotReplaced> {
        install(file, exe, version, Digest::Id(&blobs::id_of_file(file).unwrap()))
    }

    #[test]
    fn a_file_that_is_busy_for_a_moment_is_run_when_it_is_free() {
        // a program that another thread started holds a copy of the write handle for a moment: the kernel answers "text file busy"
        let dir = scratch("release-busy");
        let file = program(&dir, "azci", "0.1.0");
        let writer = fs::OpenOptions::new().write(true).open(&file).unwrap();
        let free = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(writer);
        });
        assert_eq!(version_of(&file).unwrap(), "0.1.0");
        free.join().unwrap();
    }

    #[test]
    fn the_new_file_takes_the_place_and_the_old_one_stays_beside_it() {
        let dir = scratch("release-install");
        let exe = program(&dir, "azci", "0.1.0");
        let new = program(&dir, "downloaded", "0.1.1");
        let prev = swap_in(&new, &exe, "0.1.1").unwrap();
        assert_eq!(prev, dir.join("azci.prev"));
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.1"));
        assert!(fs::read_to_string(&prev).unwrap().contains("0.1.0"));
        assert!(!dir.join("azci.next").exists(), "the copy beside it is gone");
        // the kept one is put beside it for the way back, and stays itself
        assert_eq!(stage_kept(&exe).unwrap(), "0.1.0");
        assert!(fs::read_to_string(dir.join("azci.next")).unwrap().contains("0.1.0"));
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.1"));
        // what lies there does not run: the program stays
        fs::remove_file(dir.join("azci.next")).unwrap();
        fs::write(dir.join("azci.prev"), "a part of a pro").unwrap();
        assert!(stage_kept(&exe).unwrap_err().contains("nothing was changed"));
        assert!(!dir.join("azci.next").exists());
    }

    #[test]
    fn a_copy_with_other_bytes_is_not_started() {
        let dir = scratch("release-bytes");
        let exe = program(&dir, "azci", "0.1.0");
        let mark = dir.join("started");
        let new = dir.join("downloaded");
        crate::scratch::write_exe(&new, &format!("#!/bin/sh\n: > '{}'\necho azci 0.1.1\n", mark.display())).unwrap();
        let sha256 = crate::runtime::sha256(&new).unwrap();
        for other in [Digest::Sha256(&"0".repeat(64)), Digest::Id("sha384:0")] {
            assert_eq!(install(&new, &exe, "0.1.1", other), Err(NotReplaced::OtherBytes(dir.join("azci.next"))));
            assert!(!mark.exists() && !dir.join("azci.next").exists() && !dir.join("azci.prev").exists());
        }
        install(&new, &exe, "0.1.1", Digest::Sha256(&sha256)).unwrap();
        assert!(mark.exists());
    }

    #[test]
    fn the_new_program_has_the_mode_of_the_old_one_whatever_the_umask_of_the_process() {
        use std::os::unix::fs::PermissionsExt;
        let mode_of = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for old in [0o755, 0o750, 0o711, 0o700] {
            for umask in [0o077, 0o000, 0o022] {
                let dir = scratch(&format!("release-mode-{old:o}-{umask:o}"));
                let exe = program(&dir, "azci", "0.1.0");
                fs::set_permissions(&exe, fs::Permissions::from_mode(old)).unwrap();
                let new = program(&dir, "downloaded", "0.1.1");
                // SAFETY: umask sets the mask of this process; the old mask is put back right after the install.
                let saved = unsafe { libc::umask(umask) };
                let done = swap_in(&new, &exe, "0.1.1");
                // SAFETY: as above.
                unsafe { libc::umask(saved) };
                done.unwrap();
                assert!(fs::read_to_string(&exe).unwrap().contains("0.1.1"));
                assert_eq!(mode_of(&exe), old, "old {old:03o}, umask {umask:03o}");
                assert_eq!(mode_of(&dir.join("azci.prev")), old, "the old program keeps its mode beside it");
            }
        }
    }

    #[test]
    fn a_program_that_is_new_gets_mode_0755_and_the_execute_bit_follows_the_read_bit() {
        let dir = scratch("release-program-mode");
        assert_eq!(program_mode(&dir.join("missing")), 0o755);
        for (mode, expected) in [(0o755, 0o755), (0o750, 0o750), (0o711, 0o711), (0o700, 0o700), (0o644, 0o755), (0o640, 0o750), (0o600, 0o700), (0o4755, 0o755)] {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join(format!("p{mode:o}"));
            fs::write(&file, "x").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(program_mode(&file), expected, "mode {mode:o}");
        }
    }

    #[test]
    fn a_file_that_says_another_version_changes_nothing() {
        let dir = scratch("release-wrong");
        let exe = program(&dir, "azci", "0.1.0");
        let new = program(&dir, "downloaded", "0.0.9");
        let why = swap_in(&new, &exe, "0.1.1").unwrap_err();
        assert!(matches!(why, NotReplaced::DoesNotFit(_)) && why.to_string().contains("nothing was changed"), "{why}");
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.0"));
        assert!(!dir.join("azci.next").exists());
        assert!(!dir.join("azci.prev").exists());
    }

    #[test]
    fn a_file_that_says_its_commit_after_the_version_is_the_version_of_the_record() {
        let dir = scratch("release-commit");
        let exe = program(&dir, "azci", "0.1.0+gunknown");
        let new = program(&dir, "downloaded", "0.1.1+g1a2b3c4d5e6f");
        assert_eq!(version_of(&new).unwrap(), "0.1.1");
        swap_in(&new, &exe, "0.1.1").unwrap();
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.1+g1a2b3c4d5e6f"));
        assert!(fs::read_to_string(dir.join("azci.prev")).unwrap().contains("0.1.0+gunknown"));
    }

    #[test]
    fn a_file_with_another_version_and_a_commit_changes_nothing() {
        let dir = scratch("release-commit-wrong");
        let exe = program(&dir, "azci", "0.1.0+gunknown");
        let new = program(&dir, "downloaded", "0.1.2+gunknown");
        let why = swap_in(&new, &exe, "0.1.1").unwrap_err();
        assert!(matches!(why, NotReplaced::DoesNotFit(_)) && why.to_string().contains("nothing was changed"), "{why}");
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.0+gunknown"));
        assert!(!dir.join("azci.next").exists());
        assert!(!dir.join("azci.prev").exists());
        let said_nothing = program(&dir, "plain", "");
        assert!(swap_in(&said_nothing, &exe, "0.1.1").is_err());
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.0+gunknown"));
    }

    #[test]
    fn a_file_that_stops_on_an_illegal_instruction_says_so_and_changes_nothing() {
        let dir = scratch("release-illegal");
        let exe = program(&dir, "azci", "0.1.0");
        let new = dir.join("downloaded");
        crate::scratch::write_exe(&new, "#!/bin/sh\nkill -ILL $$\n").unwrap();
        let why = swap_in(&new, &exe, "0.1.1").unwrap_err();
        assert_eq!(why, NotReplaced::IllegalInstruction);
        assert!(why.to_string().contains("the program is unchanged"), "{why}");
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.0"));
        assert!(!dir.join("azci.next").exists());
        // a file that does not run for another reason does not say it
        fs::write(&new, "#!/bin/sh\nexit 3\n").unwrap();
        let other = swap_in(&new, &exe, "0.1.1").unwrap_err();
        assert!(matches!(other, NotReplaced::DoesNotFit(_)), "{other}");
    }

    #[test]
    fn a_file_that_does_not_run_changes_nothing() {
        let dir = scratch("release-broken");
        let exe = program(&dir, "azci", "0.1.0");
        let new = dir.join("downloaded");
        fs::write(&new, b"not a program").unwrap();
        assert!(swap_in(&new, &exe, "0.1.1").is_err());
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.0"));
        assert!(!dir.join("azci.next").exists());
    }

    #[test]
    fn there_is_nothing_to_go_back_to_without_a_previous_file() {
        let dir = scratch("release-noprev");
        let exe = program(&dir, "azci", "0.1.0");
        assert!(stage_kept(&exe).unwrap_err().contains("to go back to"));
        assert!(fs::read_to_string(&exe).unwrap().contains("0.1.0"));
    }
}

#[test]
fn every_machine_is_compared_with_the_newest_release_of_its_target() {
    let held = |version: &str| json!({"x86_64-unknown-linux-musl": {"version": version, "id": "sha384:x"}});
    let machines = vec![
        json!({"name": "box", "online": true, "this_machine": false, "azci": "0.1.1", "target": "x86_64-unknown-linux-musl", "releases": held("0.1.1")}),
        json!({"name": "pc2", "online": true, "this_machine": false, "azci": "0.1.0", "target": "x86_64-unknown-linux-musl", "releases": {}}),
        json!({"name": "mac", "online": true, "this_machine": true, "azci": "0.1.0", "target": "aarch64-apple-darwin", "releases": {}}),
        json!({"name": "old", "online": true, "this_machine": false, "azci": "0.0.9"}),
        json!({"name": "gone", "online": false, "this_machine": false, "why": "no answer within 8 seconds"}),
    ];
    let states = states(&machines);
    let by = |name: &str| states.iter().find(|s| s["name"] == name).unwrap().clone();
    assert_eq!(by("box")["state"], "current");
    assert_eq!(by("pc2")["state"], "behind");
    assert_eq!(by("pc2")["latest"], "0.1.1");
    assert_eq!(by("pc2")["why"], "0.1.1 is held by box: run `azci update --apply` on pc2");
    assert_eq!(by("mac")["state"], "no-release");
    assert_eq!(by("mac")["this_machine"], true);
    assert_eq!(by("old")["state"], "unknown");
    assert_eq!(by("gone")["state"], "offline");
    assert_eq!(by("gone")["why"], "no answer within 8 seconds");
    assert!(by("gone")["azci"].is_null());
}

#[test]
fn a_machine_is_compared_with_the_newest_file_of_any_processor_level_of_its_target() {
    let held = |kind: &str, version: &str| json!({ kind: {"version": version, "id": "sha384:x"} });
    let machines = vec![
        json!({"name": "box", "online": true, "this_machine": false, "azci": "0.1.1", "target": "x86_64-unknown-linux-musl",
               "releases": held("x86_64-unknown-linux-musl-x86-64-v2", "0.1.1")}),
        json!({"name": "pc2", "online": true, "this_machine": false, "azci": "0.1.0", "target": "x86_64-unknown-linux-musl", "releases": {}}),
        json!({"name": "gnu", "online": true, "this_machine": false, "azci": "0.1.0", "target": "x86_64-unknown-linux-gnu", "releases": {}}),
        json!({"name": "arm", "online": true, "this_machine": false, "azci": "0.1.0", "target": "aarch64-unknown-linux-musl", "releases": {}}),
    ];
    let states = states(&machines);
    let by = |name: &str| states.iter().find(|s| s["name"] == name).unwrap().clone();
    assert_eq!(by("box")["state"], "current");
    assert_eq!(by("pc2")["state"], "behind");
    assert_eq!(by("pc2")["why"], "0.1.1 is held by box: run `azci update --apply` on pc2");
    assert_eq!(by("gnu")["state"], "no-release", "a file of musl is no file of gnu");
    assert_eq!(by("arm")["state"], "no-release", "a file of x86_64 is no file of arm64");
}

#[test]
fn the_records_that_members_offered_go_newest_first_whoever_answered_first() {
    let at = |version: &str, issued: u64| Release { issued, ..release(version) };
    let offers = vec![(at("0.2.0", 100), "first"), (at("0.3.0", 50), "second"), (at("0.3.0", 90), "third"), (at("0.1.9", 999), "fourth"), (at("0.3.0", 90), "fifth")];
    let order: Vec<&str> = newest_first(offers).into_iter().map(|(_, from)| from).collect();
    assert_eq!(order, vec!["third", "fifth", "second", "first", "fourth"], "the higher version, then the later issue, then the order of the answers");
    // a version with a suffix ranks below the same numbers without it
    let order: Vec<&str> = newest_first(vec![(at("0.3.0-rc1", 5), "candidate"), (at("0.3.0", 1), "release")]).into_iter().map(|(_, from)| from).collect();
    assert_eq!(order, vec!["release", "candidate"]);
    let none: Vec<(Release, ())> = newest_first(Vec::new());
    assert!(none.is_empty());
}

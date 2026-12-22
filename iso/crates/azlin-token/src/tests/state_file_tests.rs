//! ENV27 leftover: the native token server's `token.json` (the token master, the private issuer
//! keys) was written with the default file permissions. It is written owner-only, whole, and an
//! older one others could read is tightened at the next start.

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use azlin_proto::master::MasterKey;

use crate::{
    create_state_file, create_state_file_with, money_switch, remove_state_leftovers,
    tighten_state_file, write_state_file, Config,
};

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "azlin-token-{tag}-{}-{}",
        std::process::id(),
        azlin_proto::hex(&azlin_proto::random_vec(6))
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn env27_token_json_is_written_owner_only_and_a_readable_one_is_tightened() {
    let dir = temp_dir("state");
    let masters = [MasterKey::new(0, [3; 32])];
    let p = dir.join("token.json");
    Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert!(p.exists(), "written");
    assert_eq!(mode(&p), 0o600, "a new token.json is the owner's alone");
    assert!(
        !dir.join("token.json.tmp").exists(),
        "no temporary file left"
    );
    // a token.json from before, readable by everyone: the next start makes it 0600
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    let again = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert_eq!(mode(&p), 0o600, "tightened");
    assert_eq!(again.masters().len(), 1, "and still read");
    assert_eq!(tighten_state_file(&p), Ok(None), "nothing more to tighten");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(
        tighten_state_file(&p),
        Ok(Some(0o640)),
        "a group's read counts too"
    );
    // a temporary file a cut run left, readable by all, gives way to an owner-only file
    let tmp = dir.join("token.json.tmp");
    std::fs::write(&tmp, b"half").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o666)).unwrap();
    write_state_file(&p, b"{}").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"{}");
    assert_eq!(mode(&p), 0o600);
    assert_eq!(tighten_state_file(&dir.join("absent.json")), Ok(None));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- X-ARCH30-2: a stat that FAILS is no "no file" -------------------------------------------------------------
// `Config::load_or_create` read `Path::exists()` as "is there a state file": false for a stat that fails (EIO, ELOOP, a
// stale mount) and for a link whose target is gone, so a fresh config was renamed over what was there - the private
// issuer keys and the token master. The failures below are built so that they hold for root too: a link that points at
// itself (ELOOP), a link whose target is gone, a folder where the file should be, a regular file where a folder
// should be (ENOTDIR). EACCES alone cannot reach the old rename (the old save's open of the temporary file fails
// first, in the same folder), so the one permission test is only a pin.

/// The names in `dir`, sorted: what a refused start must leave exactly as it found it.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

const MARK: &str = "PRIVATE-KEY-MARKER-1234";

/// ARCH30-3A, cell (a): the stat of the path fails and `tighten_state_file` said "nothing to tighten" - the start
/// then went on as if there were no file. Below a regular file the stat fails with ENOTDIR (root fails it too): that
/// is the error, naming the path. NotFound alone is "not there".
#[test]
fn x_arch30_2_tighten_state_file_names_a_stat_that_fails_and_only_not_found_is_not_there() {
    let dir = temp_dir("tighten");
    let file = dir.join("a-file");
    std::fs::write(&file, b"x").unwrap();
    let below = file.join("token.json");
    let e = tighten_state_file(&below)
        .expect_err("a stat that fails is no 'nothing to tighten' (it was Ok(None))");
    assert!(
        e.contains(&below.display().to_string()) && e.contains("cannot be looked at"),
        "{e}"
    );
    // NotFound is the one 'not there': a missing file, and a missing folder above it
    assert_eq!(tighten_state_file(&dir.join("absent.json")), Ok(None));
    assert_eq!(
        tighten_state_file(&dir.join("no-folder").join("token.json")),
        Ok(None)
    );
    // a folder where the file should be is no file to tighten: its mode is not touched (the reader refuses it)
    let folder = dir.join("token.json");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(tighten_state_file(&folder), Ok(None));
    assert_eq!(mode(&folder), 0o755, "a folder is not chmod 0600");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (a) through the start: `token.json` is a link that points at itself, so its stat fails with ELOOP.
/// The old start read that as "no file", made a fresh config and renamed it over the link. Now the start refuses with
/// a sentence naming the path and the error, and the entry is as it was.
#[test]
fn x_arch30_2_a_state_file_whose_stat_fails_refuses_the_start_and_is_not_replaced() {
    let dir = temp_dir("loop");
    let p = dir.join("token.json");
    symlink("token.json", &p).unwrap();
    let setup = std::fs::metadata(&p).expect_err("setup: the stat of a link to itself fails");
    assert_ne!(
        setup.kind(),
        std::io::ErrorKind::NotFound,
        "setup: and not with NotFound"
    );
    let before = names(&dir);
    let e = Config::load_or_create(&dir, &[MasterKey::new(0, [3; 32])], true, false).expect_err(
        "a stat that fails is no 'no file': the start refuses (it made a new config over it)",
    );
    assert!(e.contains(&p.display().to_string()), "names the path: {e}");
    assert!(e.contains("cannot be looked at"), "says what failed: {e}");
    assert!(
        e.contains("writes nothing"),
        "says nothing was written: {e}"
    );
    assert!(
        std::fs::symlink_metadata(&p)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link is still the entry: it was renamed over by a fresh state file"
    );
    assert_eq!(std::fs::read_link(&p).unwrap(), Path::new("token.json"));
    assert_eq!(names(&dir), before, "no new file and no temporary file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (a): a link whose target is gone (the secrets volume it points into is not mounted). The stat
/// FOLLOWS the link and says NotFound, so the old start read it as "no file" and renamed a fresh state file over the
/// link - the volume's keys then are not the server's. The link is an entry: it is there, its read fails, the start
/// refuses and leaves it.
#[test]
fn x_arch30_2_a_link_whose_target_is_gone_is_there_and_cannot_be_read_not_a_missing_file() {
    let dir = temp_dir("dangling");
    let target = dir.join("volume").join("token.json");
    let p = dir.join("token.json");
    symlink(&target, &p).unwrap();
    let before = names(&dir);
    let e = Config::load_or_create(&dir, &[MasterKey::new(0, [3; 32])], true, false)
        .expect_err("the link is an entry that cannot be read (it was replaced by a new file)");
    assert!(e.contains(&p.display().to_string()), "{e}");
    assert!(e.contains("what it points to cannot be looked at"), "{e}");
    assert!(
        std::fs::symlink_metadata(&p)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link stays"
    );
    assert_eq!(std::fs::read_link(&p).unwrap(), target);
    assert!(
        !target.try_exists().unwrap() && !target.parent().unwrap().try_exists().unwrap(),
        "nothing was made behind the link"
    );
    assert_eq!(names(&dir), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (c): a file that is there and cannot be used is refused, never regenerated: a folder where the
/// file should be (as root too), a file that cannot be read (EACCES: a pin, it needs a user that is not root), and
/// truncated JSON. Each leaves its bytes, and the folder, exactly as they were.
#[test]
fn x_arch30_2_a_state_file_that_is_there_and_cannot_be_used_is_refused_not_regenerated() {
    let masters = [MasterKey::new(0, [3; 32])];
    // a folder stands where the file should be
    let dir = temp_dir("folder");
    let p = dir.join("token.json");
    std::fs::create_dir(&p).unwrap();
    std::fs::write(p.join("inside"), b"kept").unwrap();
    let e =
        Config::load_or_create(&dir, &masters, true, false).expect_err("a folder is no state file");
    assert!(
        e.contains(&p.display().to_string()) && e.contains("is no regular file"),
        "{e}"
    );
    assert_eq!(std::fs::read(p.join("inside")).unwrap(), b"kept");
    assert_eq!(names(&dir), ["token.json"]);
    let _ = std::fs::remove_dir_all(&dir);

    // truncated JSON: half of a real file
    let dir = temp_dir("truncated");
    let p = dir.join("token.json");
    Config::load_or_create(&dir, &masters, true, false).unwrap();
    let whole = std::fs::read(&p).unwrap();
    let cut = &whole[..whole.len() / 2];
    std::fs::write(&p, cut).unwrap();
    let e = Config::load_or_create(&dir, &masters, true, false).expect_err("a cut file is refused");
    assert!(e.contains(&p.display().to_string()), "{e}");
    assert!(e.contains("is no token server state file"), "{e}");
    assert_eq!(
        std::fs::read(&p).unwrap(),
        cut,
        "not one byte of it changed"
    );
    assert_eq!(names(&dir), ["token.json"], "no temporary file");
    let _ = std::fs::remove_dir_all(&dir);

    // a file the user cannot read (mode 000): as root it reads, and then this cell guards nothing - say so loudly
    let dir = temp_dir("unreadable");
    let p = dir.join("token.json");
    Config::load_or_create(&dir, &masters, true, false).unwrap();
    let whole = std::fs::read(&p).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(
        std::fs::read(&p).is_err(),
        "setup: a mode-000 file does not read (as root it does: run this test as a user)"
    );
    let e = Config::load_or_create(&dir, &masters, true, false)
        .expect_err("an unreadable file is refused");
    assert!(
        e.contains(&p.display().to_string()) && e.contains("cannot be read"),
        "{e}"
    );
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        whole,
        "not one byte of it changed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (c), the words: serde quotes the value it chokes on, and the values of this file are private keys.
/// The sentence names the path and the error's kind and quotes nothing (ARCH27 RF10; the old start returned serde's
/// own text with the value in it).
#[test]
fn x_arch30_2_the_refusal_of_a_file_that_does_not_parse_quotes_none_of_its_values() {
    let dir = temp_dir("scrub");
    let p = dir.join("token.json");
    std::fs::write(&p, format!(r#"{{"dev": "{MARK}"}}"#)).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    let e = Config::load_or_create(&dir, &[MasterKey::new(0, [3; 32])], true, false)
        .expect_err("a state file of the wrong shape is refused");
    assert!(e.contains(&p.display().to_string()), "{e}");
    assert!(
        e.contains("expected a boolean"),
        "the error says what was wrong: {e}"
    );
    assert!(
        !e.contains(MARK),
        "the value serde quoted is in the sentence: {e}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (b): NotFound is the one answer that makes a config; the next start reads it (what the operator
/// put into the file stays, a new master generation joins) and writes the same state back.
#[test]
fn x_arch30_2_a_missing_file_is_made_once_and_the_next_start_reads_it() {
    let dir = temp_dir("once");
    let p = dir.join("token.json");
    let masters = [MasterKey::new(0, [3; 32])];
    let first = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert_eq!(mode(&p), 0o600, "a new file is the owner's alone");
    assert_eq!(names(&dir), ["token.json"], "no temporary name is left");
    assert!(first.issuer_keys.is_empty());
    // the operator's keys land in the file (`--issuer-keys`, then the start's save)
    let mut keyed = first.clone();
    keyed
        .issuer_keys
        .insert("100GB/2026".into(), "THE-KEY".into());
    keyed.save().unwrap();
    let before = std::fs::read(&p).unwrap();
    let second = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert_eq!(
        second
            .issuer_keys
            .get("100GB/2026")
            .map(|k| k.expose().as_str()),
        Some("THE-KEY"),
        "the second start read the file: it did not make another"
    );
    assert_eq!(
        std::fs::read(&p).unwrap(),
        before,
        "and wrote the same state back"
    );
    let two = [MasterKey::new(0, [3; 32]), MasterKey::new(1, [4; 32])];
    let third = Config::load_or_create(&dir, &two, true, false).unwrap();
    assert_eq!(third.masters().len(), 2, "a new generation joined");
    assert_eq!(third.issuer_keys.len(), 1, "and the keys stayed");
    assert_eq!(names(&dir), ["token.json"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (d): another start makes the file between this start's look ("no file") and this start's make.
/// This start does not replace it: it reads what the other made - its issuer key included - and goes on as a start
/// that found the file. (The old start renamed its fresh config over the other's file: the other's keys were gone.)
#[test]
fn x_arch30_2_a_start_that_loses_the_race_reads_the_winners_file_and_replaces_nothing() {
    let masters = [MasterKey::new(0, [3; 32])];
    // the other start's file: a config with an issuer key of its own
    let donor = temp_dir("donor");
    let mut theirs = Config::load_or_create(&donor, &masters, true, false).unwrap();
    theirs
        .issuer_keys
        .insert("100GB/2026".into(), "THEIR-ISSUER-KEY".into());
    let body = serde_json::to_vec_pretty(&theirs).unwrap();
    let _ = std::fs::remove_dir_all(&donor);

    let dir = temp_dir("race");
    let p = dir.join("token.json");
    let made = std::cell::Cell::new(0);
    let hook = |path: &Path| {
        // the window: the look said "no file", this start has not made it yet
        assert!(
            !path.try_exists().unwrap(),
            "the look said 'no file' and nothing is there"
        );
        made.set(made.get() + 1);
        assert_eq!(
            create_state_file(path, &body),
            Ok(true),
            "the other start makes the file"
        );
    };
    let mine = Config::load_or_create_at(&dir, &masters, true, false, &hook)
        .expect("the loser reads the winner's file and goes on");
    assert_eq!(made.get(), 1);
    assert_eq!(
        mine.issuer_keys
            .get("100GB/2026")
            .map(|k| k.expose().as_str()),
        Some("THEIR-ISSUER-KEY"),
        "the winner's issuer key is in what this start holds"
    );
    let on_disk: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(
        on_disk["issuer_keys"]["100GB/2026"], "THEIR-ISSUER-KEY",
        "and in the file: a fresh config was renamed over it"
    );
    assert_eq!(mode(&p), 0o600);
    assert_eq!(names(&dir), ["token.json"], "no temporary file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ARCH30-3A, cell (d), the make itself: `create_state_file` makes a file only where no entry is - a file, a link
/// (dangling or not) and a folder are entries - and of eight starts at once on a missing file exactly one wins and its
/// bytes are what the file holds.
#[test]
fn x_arch30_2_create_state_file_makes_the_file_once_and_never_replaces_an_entry() {
    let dir = temp_dir("create");
    // a file is there: not replaced, not touched (mode and bytes)
    let there = dir.join("there.json");
    std::fs::write(&there, b"theirs").unwrap();
    std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(create_state_file(&there, b"mine"), Ok(false));
    assert_eq!(std::fs::read(&there).unwrap(), b"theirs");
    assert_eq!(mode(&there), 0o640);
    // a link whose target is gone is an entry too
    let link = dir.join("link.json");
    symlink(dir.join("gone"), &link).unwrap();
    assert_eq!(create_state_file(&link, b"mine"), Ok(false));
    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(
        !dir.join("gone").try_exists().unwrap(),
        "nothing was made behind the link"
    );
    // a folder
    let folder = dir.join("folder.json");
    std::fs::create_dir(&folder).unwrap();
    assert_eq!(create_state_file(&folder, b"mine"), Ok(false));
    assert!(std::fs::metadata(&folder).unwrap().is_dir());
    assert_eq!(
        names(&dir),
        ["folder.json", "link.json", "there.json"],
        "no temporary file"
    );
    // eight at once on a missing file
    let p = dir.join("token.json");
    let gate = std::sync::Barrier::new(8);
    let won: Vec<(usize, bool)> = std::thread::scope(|s| {
        let runs: Vec<_> = (0..8usize)
            .map(|i| {
                let (p, gate) = (&p, &gate);
                s.spawn(move || {
                    gate.wait();
                    (
                        i,
                        create_state_file(p, format!("start-{i}").as_bytes()).unwrap(),
                    )
                })
            })
            .collect();
        runs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let winners: Vec<usize> = won
        .iter()
        .filter(|(_, made)| *made)
        .map(|(i, _)| *i)
        .collect();
    assert_eq!(
        winners.len(),
        1,
        "exactly one start makes the file: {won:?}"
    );
    assert_eq!(
        std::fs::read(&p).unwrap(),
        format!("start-{}", winners[0]).as_bytes()
    );
    assert_eq!(mode(&p), 0o600);
    assert_eq!(
        names(&dir),
        ["folder.json", "link.json", "there.json", "token.json"],
        "the losers left no temporary file"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- X-DELTA-STRUCT4-10: a file system that refuses hard links, and the temporary names a cut start leaves ---------------
// `create_state_file` (X-ARCH30-2) put the written file into place with `hard_link`. A state folder on a file system that
// refuses it (a VirtualBox shared folder, FAT, some network mounts: EPERM) could not make its first token.json at all - the old
// rename worked there - and a kill between the temporary write and the link left `token.json.new.<hex>`, a 0600 copy of the token
// master, under a new random name every time (the old fixed name was written over by the next start). The refused link is a seam
// of `Config::load_or_create_with`, as the window of the race is a seam of `load_or_create_at`.

/// A hard link that a file system refuses: `kind` is PermissionDenied (EPERM) or Unsupported (EOPNOTSUPP).
fn refusing(kind: std::io::ErrorKind) -> impl Fn(&Path, &Path) -> std::io::Result<()> {
    move |_: &Path, _: &Path| Err(std::io::Error::new(kind, "link refused"))
}

/// The mtime of the file at `path` set to `ago` before now.
fn age(path: &Path, ago: std::time::Duration) {
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() - ago).unwrap();
}

/// X-DELTA-STRUCT4-10 (a): the first start on a file system that refuses `link(2)` - PermissionDenied (EPERM) or Unsupported
/// (EOPNOTSUPP) - makes `token.json` itself, create-new, 0600, whole and synced; the old start refused with the OS error and a
/// token server could never run there. Through `Config::load_or_create_with`, the function the start calls: the file is there, no
/// temporary name is left, and the next start (a real link, nothing to make) reads what the first made. A link that fails for
/// any other reason is the refusal it was: the error is named and nothing is made. RED on the old code: the first start returns
/// "cannot be made (link refused)".
#[test]
fn x_delta_struct4_10_a_file_system_that_refuses_hard_links_still_makes_the_first_state_file() {
    let masters = [MasterKey::new(0, [3; 32])];
    for kind in [
        std::io::ErrorKind::PermissionDenied,
        std::io::ErrorKind::Unsupported,
    ] {
        let dir = temp_dir("nolink");
        let p = dir.join("token.json");
        let first = Config::load_or_create_with(
            &dir,
            &masters,
            true,
            false,
            &|_| (),
            &refusing(kind),
        )
        .unwrap_or_else(|e| {
            panic!("{kind:?}: the first start on a file system without hard links was refused: {e}")
        });
        assert_eq!(
            names(&dir),
            ["token.json"],
            "{kind:?}: a temporary name is left"
        );
        assert_eq!(
            mode(&p),
            0o600,
            "{kind:?}: a new token.json is the owner's alone"
        );
        let on_disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(
            on_disk["dev"], true,
            "{kind:?}: the whole body is in the file"
        );
        // the next start reads what the first made
        let second = Config::load_or_create(&dir, &masters, true, false).unwrap();
        assert_eq!(second.masters().len(), first.masters().len(), "{kind:?}");
        assert_eq!(names(&dir), ["token.json"], "{kind:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    // any other failure of the link is the refusal it was, and makes nothing (the temporary name goes too)
    let dir = temp_dir("nolink-other");
    let broken = |_: &Path, _: &Path| Err(std::io::Error::other("the disk is on fire"));
    let e = Config::load_or_create_with(&dir, &masters, true, false, &|_| (), &broken)
        .expect_err("a link that fails for another reason is no 'refused'");
    assert!(
        e.contains("cannot be made") && e.contains("the disk is on fire"),
        "{e}"
    );
    assert!(names(&dir).is_empty(), "nothing is made: {:?}", names(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

/// X-DELTA-STRUCT4-10 (a), the make itself: where the link is refused the file is made in place, and an entry that is there -
/// a file, a link (dangling or not), a folder - is never replaced and never touched, as with the link. When the link AND the make
/// in place fail the sentence names both (the folder is taken away between the two, by the seam).
#[test]
fn x_delta_struct4_10_the_in_place_make_never_replaces_an_entry_and_names_both_failures() {
    let dir = temp_dir("inplace");
    let refused = refusing(std::io::ErrorKind::PermissionDenied);
    let there = dir.join("there.json");
    std::fs::write(&there, b"theirs").unwrap();
    std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(create_state_file_with(&there, b"mine", &refused), Ok(false));
    assert_eq!(std::fs::read(&there).unwrap(), b"theirs");
    assert_eq!(mode(&there), 0o640);
    let link = dir.join("link.json");
    symlink(dir.join("gone"), &link).unwrap();
    assert_eq!(create_state_file_with(&link, b"mine", &refused), Ok(false));
    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(
        !dir.join("gone").try_exists().unwrap(),
        "nothing was made behind the link"
    );
    let folder = dir.join("folder.json");
    std::fs::create_dir(&folder).unwrap();
    assert_eq!(
        create_state_file_with(&folder, b"mine", &refused),
        Ok(false)
    );
    assert!(std::fs::metadata(&folder).unwrap().is_dir());
    // made: whole, 0600, no temporary name
    let made = dir.join("made.json");
    assert_eq!(create_state_file_with(&made, b"mine", &refused), Ok(true));
    assert_eq!(std::fs::read(&made).unwrap(), b"mine");
    assert_eq!(mode(&made), 0o600);
    assert_eq!(
        names(&dir),
        ["folder.json", "link.json", "made.json", "there.json"]
    );
    // the link is refused and the folder is gone before the make in place: both failures are in the sentence
    let doomed = temp_dir("inplace-gone");
    let p = doomed.join("token.json");
    let take_the_folder_away = |_: &Path, _: &Path| {
        std::fs::remove_dir_all(&doomed).unwrap();
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "link refused",
        ))
    };
    let e = create_state_file_with(&p, b"mine", &take_the_folder_away)
        .expect_err("the make in place failed too");
    assert!(e.contains(&p.display().to_string()), "{e}");
    assert!(
        e.contains("link into place is refused (link refused)"),
        "{e}"
    );
    assert!(e.contains("cannot be created in place either"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// X-DELTA-STRUCT4-10 (b): a start removes the temporary files a cut start left and nothing else. Planted beside a real
/// `token.json` (with a private issuer key of its own): the file of a kill between the write and the link, the second name of a
/// kill between the link and the unlink (a hard link to `token.json` itself), and - which must stay - a file that is minutes
/// young (a start that is making its file right now), names that only look like one (15 and non-hex digits, upper case, a suffix,
/// another prefix), `token.json.tmp`, a folder and a link of that name. Through `Config::load_or_create`: the two are gone, the
/// rest is as it was, and `token.json` is the same bytes and mode before and after (the second name's removal leaves the state
/// where it was). RED on the old code: both leftovers stay.
#[test]
fn x_delta_struct4_10_a_start_removes_the_temporary_files_a_cut_start_left_and_never_token_json() {
    let masters = [MasterKey::new(0, [3; 32])];
    let dir = temp_dir("leftovers");
    let p = dir.join("token.json");
    let mut keyed = Config::load_or_create(&dir, &masters, true, false).unwrap();
    keyed
        .issuer_keys
        .insert("100GB/2026".into(), "THE-KEY".into());
    keyed.save().unwrap();
    let state = std::fs::read(&p).unwrap();
    let minutes = |n: u64| std::time::Duration::from_secs(60 * n);

    let cut_before_link = dir.join("token.json.new.0123456789abcdef");
    std::fs::write(&cut_before_link, b"a fresh config, never linked").unwrap();
    age(&cut_before_link, minutes(5));
    let second_name = dir.join("token.json.new.aaaaaaaaaaaaaaaa");
    std::fs::hard_link(&p, &second_name).unwrap();
    age(&second_name, minutes(5));

    let stays: Vec<(&str, &str)> = vec![
        (
            "token.json.new.fedcba9876543210",
            "in flight: a start is making its file",
        ),
        ("token.json.new.0123456789abcde", "15 digits"),
        ("token.json.new.FEDCBA0987654321", "upper case"),
        ("token.json.new.zzzzzzzzzzzzzzzz", "not hex"),
        ("token.json.new.0123456789abcdef.bak", "a suffix"),
        ("other.json.new.0123456789abcdef", "another prefix"),
    ];
    for (name, text) in &stays {
        std::fs::write(dir.join(name), text).unwrap();
        if *name != "token.json.new.fedcba9876543210" {
            age(&dir.join(name), minutes(5));
        }
    }
    let folder = dir.join("token.json.new.bbbbbbbbbbbbbbbb");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("inside"), b"kept").unwrap();
    let link = dir.join("token.json.new.cccccccccccccccc");
    symlink("token.json", &link).unwrap();

    let before = names(&dir);
    let again = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert_eq!(
        again
            .issuer_keys
            .get("100GB/2026")
            .map(|k| k.expose().as_str()),
        Some("THE-KEY"),
        "the start read the real file"
    );
    let mut want = before.clone();
    want.retain(|n| {
        n != "token.json.new.0123456789abcdef" && n != "token.json.new.aaaaaaaaaaaaaaaa"
    });
    assert_eq!(
        names(&dir),
        want,
        "exactly the two temporary files of cut starts are gone"
    );
    assert_eq!(
        std::fs::read(&p).unwrap(),
        state,
        "token.json is the same bytes"
    );
    assert_eq!(mode(&p), 0o600);
    for (name, text) in &stays {
        assert_eq!(
            std::fs::read_to_string(dir.join(name)).unwrap(),
            *text,
            "{name} was touched"
        );
    }
    assert_eq!(std::fs::read(folder.join("inside")).unwrap(), b"kept");
    assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("token.json"));
    // the save's own temporary name matches no leftover, and the cleanup says what it did, for the log
    let tmp = dir.join("token.json.tmp");
    std::fs::write(&tmp, b"the save's own temporary name").unwrap();
    age(&tmp, minutes(5));
    std::fs::write(&cut_before_link, b"again").unwrap();
    age(&cut_before_link, minutes(5));
    let said = remove_state_leftovers(&dir);
    assert!(tmp.exists(), "token.json.tmp is no leftover of this kind");
    assert!(!cut_before_link.exists());
    assert!(
        said.iter()
            .any(|l| l.contains("token.json.new.0123456789abcdef") && l.contains("removed")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|l| l.contains("token.json.new.bbbbbbbbbbbbbbbb") && l.contains("no regular file")),
        "a folder of that name is said and left: {said:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// X-DELTA-STRUCT4-10 (b), the first start: a kill between the write and the link of the FIRST start left only the temporary
/// name. The next start finds no token.json, makes it, and removes the old name - so a cut start costs one name once, not one
/// per start. (The leftover is minutes old here: a restart within the minute leaves it for the next one.)
#[test]
fn x_delta_struct4_10_the_start_after_a_cut_first_start_makes_the_file_and_removes_the_old_name() {
    let masters = [MasterKey::new(0, [3; 32])];
    let dir = temp_dir("cut-first");
    let left = dir.join("token.json.new.0123456789abcdef");
    std::fs::write(&left, b"a fresh config, never linked").unwrap();
    age(&left, std::time::Duration::from_secs(300));
    Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert_eq!(
        names(&dir),
        ["token.json"],
        "the old temporary name was left"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// X-DELTA-STRUCT4-10 (a), the cut run: a first start killed while it wrote `token.json` in place leaves a short file - empty,
/// or half of the body. The next start refuses it, byte for byte unchanged, replaces nothing, and the sentence names both what
/// such a file may be (a first start that was cut) and the temporary names a cut start leaves (which the next start removes,
/// never this file). Even where the link is refused again: the make is not asked, the reader refuses first.
#[test]
fn x_delta_struct4_10_a_short_state_file_a_cut_first_start_left_is_refused_and_never_replaced() {
    let masters = [MasterKey::new(0, [3; 32])];
    let donor = temp_dir("short-donor");
    Config::load_or_create(&donor, &masters, true, false).unwrap();
    let whole = std::fs::read(donor.join("token.json")).unwrap();
    let _ = std::fs::remove_dir_all(&donor);
    for cut in [0, whole.len() / 2] {
        let dir = temp_dir("short");
        let p = dir.join("token.json");
        std::fs::write(&p, &whole[..cut]).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        let before = names(&dir);
        let e = Config::load_or_create_with(
            &dir,
            &masters,
            true,
            false,
            &|_| (),
            &refusing(std::io::ErrorKind::PermissionDenied),
        )
        .expect_err("a short state file is refused, not replaced");
        assert!(e.contains(&p.display().to_string()), "{cut}: {e}");
        assert!(e.contains("is no token server state file"), "{cut}: {e}");
        assert!(
            e.contains("first start that was cut"),
            "{cut}: names what such a file may be: {e}"
        );
        assert!(
            e.contains("token.json.new.*"),
            "{cut}: names the temporary names: {e}"
        );
        assert_eq!(
            std::fs::read(&p).unwrap(),
            &whole[..cut],
            "{cut}: not one byte of it changed"
        );
        assert_eq!(names(&dir), before, "{cut}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- X-DELTA-SCHEMA-MONEY2-1: the requirement of the drive rows' MACs is the server's own ----------------------

/// The requirement is a field of `token.json` and of nothing in the control database: a file from before the field reads
/// as off (D-ARCH29-1), one that sets it keeps it through every start - the start's own flags never lower it - and
/// through the save that start makes.
#[test]
fn x_delta_schema_money2_1_token_json_holds_the_requirement_and_a_start_never_lowers_it() {
    let dir = temp_dir("macs");
    let masters = [MasterKey::new(0, [3; 32])];
    let p = dir.join("token.json");
    let fresh = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert!(!fresh.drive_mac_required, "off until it is set");
    let edit = |set: Option<bool>| {
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        let object = json.as_object_mut().unwrap();
        match set {
            Some(on) => object.insert("drive_mac_required".into(), on.into()),
            None => object.remove("drive_mac_required"),
        };
        write_state_file(&p, &serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    };
    // a token.json from before the field
    edit(None);
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(!text.contains("drive_mac_required"), "setup: {text}");
    let cfg = Config::load_or_create(&dir, &masters, true, false).unwrap();
    assert!(!cfg.drive_mac_required, "a file from before reads as off");
    // the operator sets it
    edit(Some(true));
    for dev in [true, false, true] {
        let cfg = Config::load_or_create(&dir, &masters, dev, false).unwrap();
        assert!(cfg.drive_mac_required, "a start with dev = {dev} keeps it");
        let saved = std::fs::read_to_string(&p).unwrap();
        assert!(
            saved.contains("\"drive_mac_required\": true"),
            "the start's own save keeps it: {saved}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- X-DELTA-MONEY11-2: the Worker's settings become the configuration in native code, and the money switch is read strictly ----

/// The settings of a Worker as `Config::from_settings` takes them: the token master it must have, and `more`.
fn settings<'a>(more: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    let master = MasterKey::new(0, [3; 32]).entry();
    move |name: &str| {
        if name == "TOKEN_MASTER" {
            return Some(master.clone());
        }
        let given = more.iter().find(|(k, _)| *k == name);
        // the other money switch, which every test but its own leaves on
        let default = (name == "MONEY_SEAL_REQUIRED").then_some(&"1");
        given.map(|(_, v)| v).or(default).map(|v| (*v).to_string())
    }
}

/// The switch of the money rows' seals is read as strictly as the one of the drive rows, and says which it is.
#[test]
fn the_switch_of_the_money_seals_is_never_off_by_being_mistyped() {
    let with = |value| [("DRIVE_MAC_REQUIRED", "1"), ("MONEY_SEAL_REQUIRED", value)];
    for (value, want) in [("1", true), ("true", true), ("0", false), ("false", false)] {
        let cfg = Config::from_settings(&settings(&with(value))).expect(value);
        assert_eq!((cfg.money_seal_required, cfg.drive_mac_required), (want, true), "{value}");
    }
    for value in ["", "on", " 0"] {
        let e = Config::from_settings(&settings(&with(value))).expect_err(value);
        assert!(e.contains("MONEY_SEAL_REQUIRED"), "{value:?}: {e}");
    }
    let absent = |name: &str| match name {
        "MONEY_SEAL_REQUIRED" => None,
        _ => settings(&[("DRIVE_MAC_REQUIRED", "1")])(name),
    };
    assert!(Config::from_settings(&absent).expect_err("absent").contains("MONEY_SEAL_REQUIRED is not set"));
}

/// X-DELTA-MONEY11-2. Property (planning/architecture.md section 2.4, the account plane: entitlements): a money switch is never
/// off by being missing or mistyped. `0`, `false`, `1` and `true` are the four answers; everything else - absent, empty, a space
/// before the digit, `yes`, `on`, `True` - is an error that names the setting, and the Worker that meets it does not start.
/// `flag()` of the Worker read `unwrap_or(false)` with exact spellings only: a mistyped value was silently OFF.
#[test]
fn x_delta_money11_2_the_money_switch_has_four_spellings_and_nothing_else_is_read_as_off() {
    for (value, want) in [("1", true), ("true", true), ("0", false), ("false", false)] {
        assert_eq!(
            money_switch("DRIVE_MAC_REQUIRED", Some(value)),
            Ok(want),
            "{value}"
        );
    }
    for value in [
        " 1", "1 ", "yes", "on", "enabled", "True", "TRUE", "FALSE", "2", "-1", "", "00", "1\n",
    ] {
        let e = money_switch("DRIVE_MAC_REQUIRED", Some(value)).expect_err(value);
        assert!(e.contains("DRIVE_MAC_REQUIRED"), "{value:?}: {e}");
    }
    let e = money_switch("DRIVE_MAC_REQUIRED", None).expect_err("absent");
    assert!(
        e.contains("DRIVE_MAC_REQUIRED") && e.contains("not set"),
        "{e}"
    );
    // a value that is long is shown cut: a setting never fills a log
    let e = money_switch("X", Some("y".repeat(500).as_str())).expect_err("long");
    assert!(e.len() < 250, "{e}");
}

/// X-DELTA-MONEY11-2, the Worker's wiring, natively: the setting `DRIVE_MAC_REQUIRED` becomes `Config::drive_mac_required` -
/// `1` and `true` on, `0` and `false` off - and a Worker that has none, or one that is mistyped, does not start (the error is the
/// answer to every request). The other settings keep the readings they had in the Worker: `DEV` and `LONG_LIVED` are the loose
/// switches (anything but `1` and `true` is off), the year is a number or the clock's, a missing master is the message it was.
#[test]
fn x_delta_money11_2_the_workers_settings_become_the_configuration_and_the_requirement_is_never_missing(
) {
    for (value, want) in [("1", true), ("true", true), ("0", false), ("false", false)] {
        let set = [
            ("DRIVE_MAC_REQUIRED", value),
            ("DEV", "1"),
            ("BASE_URL", "http://127.0.0.1:8081"),
            ("ISSUER_YEAR", "2027"),
        ];
        let cfg = Config::from_settings(&settings(&set)).expect(value);
        assert_eq!(cfg.drive_mac_required, want, "{value}");
        assert!(cfg.dev && !cfg.long_lived, "{value}: the loose switches");
        assert_eq!(
            (cfg.base_url.as_str(), cfg.year),
            ("http://127.0.0.1:8081", 2027)
        );
        assert_eq!(cfg.masters().len(), 1, "the token master it was given");
    }
    for (what, set) in [
        ("absent", vec![]),
        ("empty", vec![("DRIVE_MAC_REQUIRED", "")]),
        ("a typo", vec![("DRIVE_MAC_REQUIRED", "yes")]),
        ("a space", vec![("DRIVE_MAC_REQUIRED", " 1")]),
    ] {
        let e = Config::from_settings(&settings(&set)).expect_err(what);
        assert!(e.contains("DRIVE_MAC_REQUIRED"), "{what}: {e}");
    }
    let on = [("DRIVE_MAC_REQUIRED", "1")];
    let cfg = Config::from_settings(&settings(&[
        ("DRIVE_MAC_REQUIRED", "1"),
        ("DEV", "yes"),
        ("LONG_LIVED", "TRUE"),
        ("ISSUER_YEAR", "not a year"),
    ]))
    .expect("loose switches and a loose year");
    assert!(!cfg.dev, "DEV: anything but 1 and true is off");
    assert!(cfg.long_lived, "LONG_LIVED: true in any case is on");
    assert_eq!(cfg.year, 0, "no year: the clock's");
    let no_master = |name: &str| (name == "DRIVE_MAC_REQUIRED").then(|| "1".to_string());
    assert_eq!(
        Config::from_settings(&no_master).expect_err("no master"),
        "TOKEN_MASTER missing"
    );
    let bad_keys = |name: &str| match name {
        "ISSUER_KEYS" => Some("[1, 2".to_string()),
        _ => settings(&on)(name),
    };
    let e = Config::from_settings(&bad_keys).expect_err("issuer keys that are no JSON");
    assert!(e.starts_with("ISSUER_KEYS is not the JSON"), "{e}");
}

/// X-DELTA-MONEY11-2, the deployed settings: every environment of the Worker's wrangler.toml - the top level, trial, live and
/// local - ships the requirement ON, and the file's own value starts a Worker. Nothing is launched, so no row without a MAC
/// exists anywhere (D-MONEY11 point 3); the local stack has no reason to keep it off (its drives are born with a MAC,
/// `wo_1_a_dev_drive_is_born_with_a_signed_row`). A test of the file itself, not of a copy of it.
#[test]
fn x_delta_money11_2_every_environment_of_the_token_worker_ships_the_requirement_on() {
    let toml = include_str!("../../../../azworker/token/wrangler.toml");
    // the value of DRIVE_MAC_REQUIRED in the section `header` opens: the top-level `[vars]` table or an environment's own
    // `vars = { .. }` line, up to the next table
    let value_in = |header: &str| -> Option<String> {
        let at = toml.find(header)?;
        let rest = &toml[at + header.len()..];
        let section = &rest[..rest.find("\n[").unwrap_or(rest.len())];
        let after = section.split("DRIVE_MAC_REQUIRED = \"").nth(1)?;
        Some(after.split('"').next()?.to_string())
    };
    for header in ["\n[vars]", "\n[env.trial]", "\n[env.live]", "\n[env.local]"] {
        let value = value_in(header);
        assert_eq!(
            value.as_deref(),
            Some("1"),
            "{header}: the requirement ships on"
        );
        let set = [("DRIVE_MAC_REQUIRED", value.as_deref().unwrap_or(""))];
        let cfg = Config::from_settings(&settings(&set)).expect("the file's value starts a Worker");
        assert!(cfg.drive_mac_required, "{header}");
    }
    assert_eq!(
        toml.matches("DRIVE_MAC_REQUIRED = ").count(),
        4,
        "no fifth section ships it otherwise"
    );
}

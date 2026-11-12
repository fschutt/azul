//! ENV27 leftover: the native token server's `token.json` (the token master, the private issuer
//! keys) was written with the default file permissions. It is written owner-only, whole, and an
//! older one others could read is tightened at the next start.

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use azlin_proto::master::MasterKey;

use crate::{create_state_file, tighten_state_file, write_state_file, Config};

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

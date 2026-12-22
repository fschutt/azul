//! The state folder is found or reported missing, and removed only when it is one (REVIEW28 C2-21,
//! X-AR4-22).

use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};

use super::*;
use crate::ctx::Io;

/// A run whose `HOME` is `home`.
fn run_with_home(home: &Path) -> (std::sync::Arc<crate::ctx::Run>, crate::ctx::Entered) {
    crate::ctx::begin(Io::new(std::io::sink(), std::io::sink()).with_var("HOME", home))
}

/// C2-21: `dev down --wipe` removed `.` when no state folder could be found, the current
/// directory's contents with it. A folder is wiped only when it is a state folder and is not the
/// current directory, the home folder, a folder that holds it, or the root.
#[test]
fn c2_21_a_wipe_never_deletes_the_current_directory_or_home_or_a_folder_that_is_no_state_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    std::fs::create_dir_all(&state).unwrap();

    // the current directory is never one, whatever it holds
    assert!(check_wipeable(Path::new(".")).is_err());
    assert!(check_wipeable(Path::new("/")).is_err(), "the root");
    // a folder with neither the marker nor the stack's files
    let e = check_wipeable(&state).unwrap_err();
    assert!(format!("{e:#}").contains("no state folder"), "{e:#}");
    assert!(state.exists(), "nothing was deleted");

    // with the marker, or with a file an older build left (only names no other program writes:
    // X-DELTA-OPS-CMD-20)
    StateDir(state.clone()).make().unwrap();
    check_wipeable(&state).expect("the marker");
    let old = tmp.path().join("older");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("dev.json"), b"{}").unwrap();
    check_wipeable(&old).expect("a folder an older build made");

    // the home folder, and a folder that holds it
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("dev.json"), b"{}").unwrap();
    {
        let (_run, _entered) = run_with_home(&home);
        let e = check_wipeable(&home).unwrap_err();
        assert!(format!("{e:#}").contains("home folder"), "{e:#}");
        let e = check_wipeable(tmp.path()).unwrap_err();
        assert!(format!("{e:#}").contains("home folder"), "{e:#}");
        // a state folder beside it is fine
        check_wipeable(&state).expect("beside the home folder");
    }
}

/// The current directory itself is never wiped, whatever it holds.
#[test]
fn c2_21_the_current_directory_is_never_wiped() {
    let here = std::env::current_dir().unwrap();
    let e = check_wipeable(&here).unwrap_err();
    assert!(format!("{e:#}").contains("current directory"), "{e:#}");
}

/// The proof is made by the check and by nothing else, and removes the folder.
#[test]
fn c2_21_a_wipeable_folder_goes_and_a_refused_one_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let state = StateDir(tmp.path().join("state"));
    state.make().unwrap();
    std::fs::create_dir_all(state.path().join("sqld")).unwrap();
    std::fs::create_dir_all(state.path().join("logs")).unwrap();
    let proof = state.wipeable().expect("a state folder");
    proof.wipe_previous();
    assert!(!state.path().join("sqld").exists(), "the previous database");
    assert!(
        state.path().join("logs").exists(),
        "only the previous environment's parts"
    );
    proof.wipe().unwrap();
    assert!(!state.path().exists());

    let other = StateDir(tmp.path().join("other"));
    std::fs::create_dir_all(&other.0).unwrap();
    std::fs::write(other.0.join("precious.txt"), b"mine").unwrap();
    assert!(other.wipeable().is_err());
    assert!(other.0.join("precious.txt").exists());
}

/// X-AR4-22: no state folder is not the current directory. A relative one (an empty `HOME` makes
/// `.local/share/azlin/dev`) is refused as well, and the reader's stand-in can be neither read nor
/// created under.
#[test]
fn x_ar4_22_no_state_folder_is_an_error_and_never_the_current_directory() {
    let n = nowhere();
    assert!(n.is_absolute(), "{}", n.display());
    assert_ne!(n, PathBuf::from("."));
    // `locate` answers a full path or says why not, in a run whose settings are its own
    let tmp = tempfile::tempdir().unwrap();
    let (_run, _entered) = crate::ctx::begin(
        Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_DEV_STATE", tmp.path()),
    );
    let found = StateDir::locate().expect("the variable names a folder");
    assert_eq!(found.path(), tmp.path());
    assert!(found.path().is_absolute());
}

// ---- X-DELTA-OPS-CMD-20: what proves a state folder ------------------------------------------------

/// `config`, `nodes`, `token`, `sqld` and `lb` are the names of a folder of any project, and a
/// folder holding one of them was a state folder: `AZLIN_DEV_STATE=/Users/me/Documents/project` (with
/// a `config` folder) was stamped by `dev up`, which removed its `sqld nodes token lb config`, and
/// `dev down --wipe` removed the folder. Only the marker and the files only azctl writes prove one.
#[test]
fn x_delta_ops_cmd_20_a_folder_with_a_generic_name_in_it_is_no_state_folder() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["config", "nodes", "token", "sqld", "lb"] {
        let project = tmp.path().join(format!("project-{name}"));
        std::fs::create_dir_all(project.join(name)).unwrap();
        std::fs::write(project.join("notes.txt"), b"mine").unwrap();
        let e = check_wipeable(&project).expect_err(name);
        assert!(
            format!("{e:#}").contains("no state folder"),
            "{name}: {e:#}"
        );
        assert!(project.join(name).exists(), "{name}: nothing was deleted");
    }
    // each file only azctl writes proves one
    for file in ["dev.json", "plan.json", "up.json", "drives.json"] {
        let made = tmp.path().join(format!("made-{file}"));
        std::fs::create_dir_all(&made).unwrap();
        std::fs::write(made.join(file), b"{}").unwrap();
        check_wipeable(&made).unwrap_or_else(|e| panic!("{file}: {e:#}"));
    }
}

/// The start itself, not `make` alone: `dev up` wrote `up.json` first, one of the files that prove a
/// state folder, so the refusal never came and `dev down --wipe` deleted the folder.
#[tokio::test]
async fn a_start_in_a_folder_of_other_things_changes_nothing_in_it() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    std::fs::create_dir_all(project.join("nodes")).unwrap();
    std::fs::write(project.join("notes.txt"), b"mine").unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_DEV_STATE", project.display().to_string());
    let (_run, _entered) = crate::ctx::begin(io);
    let choice = crate::ctl::devsim::UpRequest::default().choice().unwrap();
    let opts = crate::ctl::devsim::up_opts(&choice, true, None);
    let e = crate::ctl::dev::up(opts).await.expect_err("refused");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{e:#}");
    let mut left: Vec<String> = std::fs::read_dir(&project)
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["nodes", "notes.txt"], "nothing came, nothing went");
}

/// `dev up` made the folder with its marker first and checked it was a state folder second, so
/// the check proved its own stamp. `make` (the first thing `dev up` does) stamps only what is
/// empty, absent or already the stack's: a folder of other things is refused untouched, and a
/// wipe of it stays refused.
#[test]
fn x_delta_ops_cmd_20_dev_up_does_not_stamp_a_folder_of_other_things() {
    let tmp = tempfile::tempdir().unwrap();
    // a project folder with a `config` folder in it
    let project = StateDir(tmp.path().join("project"));
    std::fs::create_dir_all(project.path().join("config")).unwrap();
    std::fs::write(project.path().join("notes.txt"), b"mine").unwrap();
    let e = project.make().expect_err("a folder of other things");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{e:#}");
    let said = format!("{e:#}");
    assert!(
        said.contains("nothing was changed") && said.contains(MARKER),
        "{said}"
    );
    assert!(
        !project.path().join(MARKER).exists(),
        "the marker was not written"
    );
    assert!(project.path().join("config").exists());
    assert!(
        project.wipeable().is_err(),
        "the old order proved its own stamp"
    );
    // empty or absent: made and stamped
    let fresh = StateDir(tmp.path().join("fresh"));
    fresh.make().expect("an absent folder");
    assert!(fresh.path().join(MARKER).is_file());
    let empty = StateDir(tmp.path().join("empty"));
    std::fs::create_dir_all(empty.path()).unwrap();
    empty.make().expect("an empty folder");
    assert!(empty.path().join(MARKER).is_file());
    // one the stack made (a file only azctl writes, no marker yet): stamped, and the second `up` too
    let older = StateDir(tmp.path().join("older"));
    std::fs::create_dir_all(older.path().join("sqld")).unwrap();
    std::fs::write(older.path().join("dev.json"), b"{}").unwrap();
    older.make().expect("a folder an older build made");
    older.make().expect("and again");
    assert!(older.path().join(MARKER).is_file());
    let _proof = older.wipeable().expect("it is a state folder");
}

/// `dev down` found no state folder (an empty `HOME`: a relative one) and said "nothing to stop"
/// with an exit status of success, while a stack started elsewhere may be running. It is the error
/// now, in the words of `locate`.
#[tokio::test]
async fn x_delta_ops_cmd_20_dev_down_with_no_state_folder_is_an_error_not_nothing_to_stop() {
    let (_run, _entered) = crate::ctx::begin(
        Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_DEV_STATE", "state-here"),
    );
    for wipe in [false, true] {
        let e = crate::ctl::dev::down(wipe)
            .await
            .expect_err("no state folder can be found");
        assert_eq!(out::kind_of(&e), out::NOT_CONFIGURED, "wipe {wipe}: {e:#}");
        assert!(format!("{e:#}").contains("AZLIN_DEV_STATE"), "{e:#}");
    }
}

// ---- no other removal of a folder -----------------------------------------------------------------

const REMOVE: &str = "remove_dir_all(";

/// Where azctl removes a folder it does not name by a path of its own. The state folder goes
/// through [`Wipeable`] only; the rest are folders a command made for itself.
const REMOVERS: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azctl/src/ctl/statedir.rs",
        REMOVE,
        2,
        "the proof's two removals: the whole folder, and the parts of a previous environment",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/image.rs",
        REMOVE,
        1,
        "the staging folder an image import made for itself",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/davmock.rs",
        REMOVE,
        1,
        "the stand-in server's own folder",
    ),
    Allow::file(
        "iso/crates/azctl/src/ctl/testing/",
        "the dev harness: temporary folders of its own, and the kernel test's folder under the located state folder",
    ),
];

/// X-AR4-22, C2-21: `dev up` removed `sqld`, `nodes` and three more relative to `.`, `dev down
/// --wipe` removed `.`, `test kernel` removed `./kernel-test`. A new removal of a folder fails here
/// until it says why it is no state folder.
#[test]
fn x_ar4_22_no_remove_dir_all_outside_the_state_folders_proof() {
    Gate {
        name: "remove_dir_all outside Wipeable",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::text(
            REMOVE,
            &["    std::fs::remove_dir_all(&dir)?;"],
            &["    std::fs::remove_file(&dir)?;"],
        )],
        allows: REMOVERS,
    }
    .run();
}

/// ARCH30-3: the marker is the proof a later wipe rests on, made only where no entry is. A dangling link at the
/// marker's name is an entry, and `fs::write` through it makes a file somewhere else. (RED: `exists()` said "no
/// marker" for the link and the file at its target was made.)
#[test]
fn x_arch30_3_the_state_marker_is_not_written_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    // a file only azctl writes proves the folder is the stack's, so `make` reaches the marker
    std::fs::write(state.join("dev.json"), b"{}").unwrap();
    let target = state.join("stray-target");
    let marker = state.join(MARKER);
    std::os::unix::fs::symlink(&target, &marker).unwrap();
    StateDir(state.clone())
        .make()
        .expect("the folder is the stack's");
    assert!(
        !target.try_exists().unwrap(),
        "the marker was written through the link"
    );
    assert!(std::fs::symlink_metadata(&marker)
        .unwrap()
        .file_type()
        .is_symlink());
}

/// The Setup page writes the environment's keys before anybody starts it: that makes the folder the
/// stack's, so the start that follows takes it; into a folder of other things nothing is written.
#[test]
fn keys_written_before_the_first_start_make_the_folder_the_stack_s() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |dir: &std::path::Path| {
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_DEV_STATE", dir.display().to_string());
        let (_run, _entered) = crate::ctx::begin(io);
        crate::ctl::api::secrets_env("dev");
    };
    let new = tmp.path().join("state");
    run(&new);
    assert!(new.join("jwt-seed").exists() && new.join(MARKER).exists());
    StateDir(new).make().expect("the start takes it");
    let project = tmp.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("notes.txt"), b"mine").unwrap();
    run(&project);
    assert_eq!(
        std::fs::read_dir(&project).unwrap().count(),
        1,
        "nothing came"
    );
}

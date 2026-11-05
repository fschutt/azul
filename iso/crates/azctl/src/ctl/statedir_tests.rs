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

    // with the marker, or with a file or folder an older build left
    StateDir(state.clone()).make().unwrap();
    check_wipeable(&state).expect("the marker");
    let old = tmp.path().join("older");
    std::fs::create_dir_all(old.join("sqld")).unwrap();
    check_wipeable(&old).expect("a folder an older build made");

    // the home folder, and a folder that holds it
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join("sqld")).unwrap();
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

//! ARCH30-3 (the compiler's sweep, step 2): the decisions of azctl that acted on a stat that FAILED.
//!
//! `Path::exists` / `is_file` / `is_dir` answer false for EIO, EACCES, ENOTDIR, ELOOP and a stale mount, and
//! each test here drives a command through the function production calls with a path whose stat fails and
//! asserts what the old code did with that "no": it wrote a default or a new key over what was there, replaced
//! a backup, started over a running environment, left a file out of a checksum list. The failure is built so
//! that it holds for root too: a link that points at itself (ELOOP, `look::tests::loop_link`). The old
//! behaviour of every test is named in its doc; a test that also passes on the old code says so.

use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Arc;

use super::config::CtlConfig;
use super::keychain::tests::{run_with, Counting};
use super::secrets;

/// `p` made a link that points at itself, whatever was there: its stat fails with ELOOP, for root too.
pub(crate) fn plant_loop(p: &Path) {
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let _ = std::fs::remove_file(p);
    let name = p.file_name().unwrap();
    symlink(name, p).unwrap();
    let e = std::fs::metadata(p).expect_err("setup: the stat of a link to itself fails");
    assert_ne!(
        e.kind(),
        std::io::ErrorKind::NotFound,
        "setup: and not with NotFound"
    );
}

/// The link at `p` is still the entry it was: nothing replaced it.
pub(crate) fn still_the_loop(p: &Path, what: &str) {
    let m = std::fs::symlink_metadata(p).expect("the entry is still there");
    assert!(
        m.file_type().is_symlink(),
        "{what}: the link was replaced by a file"
    );
    assert_eq!(
        std::fs::read_link(p).unwrap(),
        Path::new(p.file_name().unwrap()),
        "{what}"
    );
}

/// A run in `dir` with a local secrets store made (`secrets init --local`), as the payments tests have it.
fn run_with_store(
    dir: &Path,
) -> (
    CtlConfig,
    std::sync::Arc<crate::ctx::Run>,
    crate::ctx::Entered,
) {
    let store = Arc::new(Counting::default());
    let (run, entered) = crate::ctx::begin(run_with(&store, dir));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init --local");
    (cfg, run, entered)
}

/// `secrets set` and `secrets fill` read the environment's file with `Path::exists` and took a stat that fails
/// for "no secrets yet": the file was written again with that one key, and every other secret in it was gone.
/// Now both stop with "nothing was changed" and the entry is as it was. (RED: both returned Ok and the link
/// was replaced by a new encrypted file.)
#[test]
fn x_arch30_3_secrets_set_and_fill_stop_at_a_file_they_cannot_look_at_and_replace_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, _run, _entered) = run_with_store(dir.path());
    let repo = secrets::repo(&cfg, false).unwrap();
    let file = repo.join("trial").join("token-server.yaml.age");
    secrets::set(&cfg, "trial/token-server.cash_key", "k1")
        .expect("a file that is there takes a value");
    plant_loop(&file);

    let e = secrets::set(&cfg, "trial/token-server.cash_key", "k2").expect_err(
        "a stat that fails is no 'no secrets yet' (it wrote the file again with this one key)",
    );
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    still_the_loop(&file, "secrets set");

    let values = [("token-server.cash_key".to_string(), "k3".to_string())];
    let e = secrets::fill(&cfg, "trial", &values, "fill")
        .expect_err("fill read the same failure as an empty file");
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    still_the_loop(&file, "secrets fill");
}

/// `secrets init`'s layout made the README and the template of every secrets file "where none is" with
/// `exists()`: a template written over a file whose stat failed is an empty set of secrets where the real ones
/// were. The entry is an entry: left alone. (RED: the link was replaced by the template.)
#[test]
fn x_arch30_3_secrets_layout_leaves_an_entry_it_cannot_look_at_alone() {
    let repo = tempfile::tempdir().unwrap();
    let own = secrets::Identity::generate();
    let key = own.public();
    let knows = super::sealed_to::Knows::Own(own);
    secrets::lay_out(repo.path(), &key, &knows).expect("a new repo is laid out");
    let template = repo.path().join("trial").join("cloudflare.yaml.age");
    let readme = repo.path().join("README.md");
    plant_loop(&template);
    plant_loop(&readme);
    secrets::lay_out(repo.path(), &key, &knows).expect("a second layout");
    still_the_loop(&template, "the template of a secrets file");
    still_the_loop(&readme, "the README");
}

/// The encrypted file keychain is "the only copy of every secret". Its load read a stat that fails as "no file
/// yet" and the next `set` wrote a keychain of ONE secret over it. Now both the read and the write refuse.
/// (RED: `set` returned Ok and replaced the entry.)
#[test]
fn x_arch30_3_the_file_keychain_is_not_started_anew_over_a_file_it_cannot_look_at() {
    let dir = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test");
    let (_run, _entered) = crate::ctx::begin(io);
    super::keychain::set("trial/first", "1").expect("a new keychain file");
    let p = super::keychain::file_path();
    assert_eq!(
        super::keychain::backend_read("trial/first")
            .unwrap()
            .as_deref(),
        Some("1")
    );
    plant_loop(&p);
    let e = super::keychain::set("trial/second", "2")
        .expect_err("a stat that fails is no 'a new keychain'");
    assert!(e.contains("nothing was changed"), "{e}");
    still_the_loop(&p, "keychain set");
    assert!(
        super::keychain::backend_read("trial/first").is_err(),
        "a read of a file that cannot be looked at is no 'not stored'"
    );
}

/// `CtlConfig::load` and the finance settings made the defaults of a stat that fails; `config set` then saved
/// them over the operator's file, and a finance document was made on settings nobody wrote. Now the error
/// names the file. (RED: both returned Ok with the defaults.)
#[test]
fn x_arch30_3_the_settings_files_are_not_replaced_by_defaults_when_their_stat_fails() {
    let dir = tempfile::tempdir().unwrap();
    let (_cfg, _run, _entered) = run_with_store(dir.path());
    // the ctl settings
    let p = super::config::config_path();
    plant_loop(&p);
    let e = CtlConfig::load().expect_err("a stat that fails is no 'no settings yet'");
    assert!(format!("{e:#}").contains(&p.display().to_string()), "{e:#}");
    // `config set` goes through load: nothing is saved
    still_the_loop(&p, "the ctl settings");
    // the finance settings
    let f = super::finance::config_path();
    plant_loop(&f);
    let e = super::finance::load_config().expect_err("the books on defaults");
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    still_the_loop(&f, "the finance settings");
    // and what is not there is still the defaults
    let _ = std::fs::remove_file(&p);
    assert_eq!(CtlConfig::load().unwrap().secrets.repo.as_deref(), None);
}

/// `release key new --dev` told the operator that a dev key is replaced only when `exists()` said it was
/// there, so a stat that fails planned (and then made) a replacement the plan did not mention; the offline
/// export of the NEXT release key checked "never written over" with the same call and wrote over it. Now the
/// entry is a key that is there: the plan says it is replaced, and the export refuses. (RED: the plan came back
/// without its warning; the export replaced the entry.)
#[test]
fn x_arch30_3_the_release_key_commands_do_not_replace_what_they_cannot_look_at() {
    use super::relkey::{key_new, offline_export, Cost, NewOpts, Passphrase, DEV_SEALED};
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    let sealed = state.join(DEV_SEALED);
    let opts = |dry_run| NewOpts {
        dev: true,
        share_b: dir.path().join("share-b"),
        share_c: None,
        offline_export: None,
        pass: Passphrase::Stdin,
        passphrases: None,
        dry_run,
    };
    let plan = key_new(&state, opts(true)).expect("a plan");
    assert!(
        !plan.warnings.iter().any(|w| w.contains("a dev key exists")),
        "setup: no dev key, no warning: {:?}",
        plan.warnings
    );
    plant_loop(&sealed);
    let plan = key_new(&state, opts(true)).expect("a plan");
    assert!(
        plan.warnings.iter().any(|w| w.contains("a dev key exists")),
        "an entry that cannot be looked at is a dev key that is there, and the plan says it is replaced: {:?}",
        plan.warnings
    );
    still_the_loop(&sealed, "release key new");

    let export = dir.path().join("next.export");
    plant_loop(&export);
    let cost = Cost {
        memory_kib: 8,
        passes: 1,
    };
    let e = offline_export(&export, "a passphrase", cost)
        .expect_err("an export is never written over what cannot be looked at");
    assert!(
        format!("{e:#}").contains(&export.display().to_string()),
        "{e:#}"
    );
    still_the_loop(&export, "the offline export");
    // a path that is not there is made, and then it is there
    let fresh = dir.path().join("fresh.export");
    offline_export(&fresh, "a passphrase", cost).expect("a new export");
    let e = offline_export(&fresh, "a passphrase", cost)
        .expect_err("one that is there is never written over");
    assert!(format!("{e:#}").contains("never written over"), "{e:#}");
}

// ---- the local stack and the tools around it ---------------------------------------------------------------

/// A run whose state folder is `dir/dev` (`AZLIN_DEV_STATE`), as `run_with` makes it.
fn run_in(dir: &Path) -> (std::sync::Arc<crate::ctx::Run>, crate::ctx::Entered) {
    let store = Arc::new(Counting::default());
    crate::ctx::begin(run_with(&store, dir))
}

/// `dev down` said "nothing to stop" and succeeded for a state folder whose stat failed: a stack in it may
/// run, and the command's whole point is to stop it (X-DELTA-OPS-CMD-20 had closed the folder that is not
/// found; this is the folder that cannot be looked at). (RED: Ok, "nothing to stop".)
#[tokio::test]
async fn x_arch30_3_dev_down_does_not_report_nothing_to_stop_for_a_folder_it_cannot_look_at() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, _entered) = run_in(dir.path());
    let state = dir.path().join("dev");
    plant_loop(&state);
    let e = super::dev::down(false)
        .await
        .expect_err("a state folder that cannot be looked at is no 'nothing to stop'");
    assert!(
        format!("{e:#}").contains(&state.display().to_string()),
        "{e:#}"
    );
    still_the_loop(&state, "dev down");
}

/// The environment's record (dev.json) is asked three-way by everything that decides on it: a test command
/// started a stack over one that runs and then took it down and wiped it (`started_here`), `dev up` started a
/// second one, `load_dev` said "no running dev environment". Now each stops at a record it cannot look at, and
/// the commands that never bring a stack up (`--no-up`) are still never the stack's owners.
#[test]
fn x_arch30_3_the_environments_record_is_never_read_as_absent_when_it_cannot_be_looked_at() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, _entered) = run_in(dir.path());
    let record = super::dev::dev_json_path();
    // not there: ours to bring up and to take down; with --no-up never
    assert!(!super::dev::dev_json_present().unwrap());
    assert!(super::dev::started_here(false).unwrap());
    assert!(!super::dev::started_here(true).unwrap());
    assert!(super::dev::load_dev()
        .unwrap_err()
        .to_string()
        .contains("no running dev environment"));
    // cannot be looked at: none of them takes it for "absent"
    plant_loop(&record);
    for (what, said) in [
        (
            "dev_json_present",
            super::dev::dev_json_present().map(|_| ()),
        ),
        ("started_here", super::dev::started_here(false).map(|_| ())),
        ("load_dev", super::dev::load_dev().map(|_| ())),
    ] {
        let e = said.expect_err(what);
        assert!(
            format!("{e:#}").contains(&record.display().to_string()),
            "{what}: {e:#}"
        );
        assert!(
            !format!("{e:#}").contains("no running dev environment"),
            "{what}: {e:#}"
        );
    }
    assert!(
        !super::dev::started_here(true).unwrap(),
        "--no-up asks nothing"
    );
    still_the_loop(&record, "the record");
}

/// The throwaway vault's age identity and the local stack's keys and tokens are made once: a stat that fails
/// made them again, over the file (the vault's exports are encrypted to the identity; the apps database was
/// made with the seed). Now every one of them stops. (RED: Ok, and each link was replaced by a new key.)
#[test]
fn x_arch30_3_the_stacks_keys_are_made_once_and_never_over_a_file_it_cannot_look_at() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, _entered) = run_in(dir.path());
    // the vault's identity
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let id = vault.join(super::dev::AGE_IDENTITY_FILE);
    plant_loop(&id);
    super::dev::throwaway_vault(&vault)
        .expect_err("a vault identity that cannot be looked at is made again");
    still_the_loop(&id, "the vault's identity");
    // the stack's keys: the apps database's seed, then its public key and the tokens
    let paths = super::stack::StackPaths::of(&dir.path().join("dev"));
    let control = azlin_proto::keys::Seed::generate();
    super::stack::make_keys(&paths, &control).expect("the keys of a new stack");
    // the seed is read after the check: that read fails on the link, so `make_keys` says so; the others are
    // not read again, so their link is only left alone - what the old code did not (it made a new one)
    let before_seed = std::fs::read(paths.apps_db_seed()).expect("the seed");
    plant_loop(&paths.apps_db_seed());
    let e = super::stack::make_keys(&paths, &control)
        .expect_err("a seed that cannot be looked at is made again");
    assert!(
        format!("{e:#}").contains(&paths.apps_db_seed().display().to_string()),
        "{e:#}"
    );
    still_the_loop(&paths.apps_db_seed(), "the seed");
    std::fs::remove_file(paths.apps_db_seed()).unwrap();
    std::fs::write(paths.apps_db_seed(), before_seed).unwrap();
    for (what, p) in [
        ("the public key", paths.apps_db_public()),
        ("the apps database's token", paths.apps_db_token()),
        ("the control token", paths.control_rw()),
        ("the watcher's token", paths.control_watcher()),
    ] {
        let before = std::fs::read(&p).expect(what);
        plant_loop(&p);
        let _ = super::stack::make_keys(&paths, &control);
        still_the_loop(&p, what);
        // put it back for the next one
        std::fs::remove_file(&p).unwrap();
        std::fs::write(&p, before).unwrap();
    }
}

/// A disk image the file system cannot look at stays in the VM's list (QEMU fails loudly at its open); leaving it
/// out started the node without a data disk, unsaid, and ended the walk of hot-plugged bays there.
/// (RED: the list stopped at the image before it.)
#[test]
fn x_arch30_3_a_hot_plugged_disk_image_that_cannot_be_looked_at_is_not_left_out_of_the_vm() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..2 {
        std::fs::write(dir.path().join(format!("disk{i}.img")), b"").unwrap();
    }
    plant_loop(&dir.path().join("disk2.img"));
    let got = super::dev::vm_disk_images(dir.path(), 2);
    let names: Vec<String> = got
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, ["disk0.img", "disk1.img", "disk2.img"], "{got:?}");
}

/// A bundle goes to Cloudflare as the modules under its folder: a folder that cannot be looked at was a file
/// that is no module, and the Worker went up without what was in it. Now the bundle is not made. (RED: Ok,
/// without the folder's modules.)
#[test]
fn x_arch30_3_a_worker_bundle_is_not_made_without_a_folder_it_cannot_look_at() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("shim.mjs"), b"export default {}").unwrap();
    let ok =
        super::workers::bundle_modules(dir.path(), "shim.mjs").expect("a bundle of one module");
    assert_eq!(ok.len(), 1);
    plant_loop(&dir.path().join("worker"));
    let e = super::workers::bundle_modules(dir.path(), "shim.mjs")
        .expect_err("an incomplete bundle is not made");
    assert!(format!("{e:#}").contains("worker"), "{e:#}");
}

/// A node's disk image is made blank only where no disk is: an entry the file system cannot look at is a disk
/// (its data would be replaced by a blank one), and `prepare_disk` leaves it. (RED: `exists()` said "no disk",
/// the blank disks of this checkout's build were unpacked over the entry, and the link was a file.)
#[test]
fn x_arch30_3_a_node_disk_image_that_cannot_be_looked_at_is_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, _entered) = run_in(dir.path());
    let disk = dir.path().join("disk3.img");
    plant_loop(&disk);
    super::vm::prepare_disk(3, &disk).expect("a disk that is there is kept");
    still_the_loop(&disk, "the node's disk");
}

/// The copy of an old local database is never written over one that cannot be looked at: the second name is
/// taken (the time in it), as for a copy that is there.
#[test]
fn x_arch30_3_a_kept_database_copy_that_cannot_be_looked_at_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        super::schema::kept_path(dir.path(), 4, 77),
        dir.path().join("data.sqlite.old-4"),
        "nothing there: the first name"
    );
    plant_loop(&dir.path().join("data.sqlite.old-4"));
    assert_eq!(
        super::schema::kept_path(dir.path(), 4, 77),
        dir.path().join("data.sqlite.old-4-77"),
        "a copy that cannot be looked at is a copy"
    );
}

/// `git init` of the secrets repo went on to make a repository where `.git` could not be looked at; now it stops
/// there, naming it. A pin: gix refuses an existing `.git` as well.
#[test]
fn x_arch30_3_git_init_does_not_make_a_repository_over_a_dot_git_it_cannot_look_at() {
    let dir = tempfile::tempdir().unwrap();
    plant_loop(&dir.path().join(".git"));
    let e = super::git::init(dir.path()).expect_err("a .git that cannot be looked at");
    assert!(format!("{e:#}").contains(".git"), "{e:#}");
    still_the_loop(&dir.path().join(".git"), "git init");
}

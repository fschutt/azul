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
    let key = age::x25519::Identity::generate().to_public().to_string();
    secrets::lay_out(repo.path(), &key).expect("a new repo is laid out");
    let template = repo.path().join("trial").join("cloudflare.yaml.age");
    let readme = repo.path().join("README.md");
    plant_loop(&template);
    plant_loop(&readme);
    secrets::lay_out(repo.path(), &key).expect("a second layout");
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


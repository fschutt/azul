//! The stack's databases as `dev up` and the stack start them (azctl's own stand-in for Turso,
//! or sqld), and the local environment's secrets, which need no git program.

use std::path::Path;

use super::*;
use crate::ctx::{begin, Io};
use crate::localcfg::{DbEngine, DbSettings, DbStorage, LocalConfig};

fn io() -> Io {
    Io::new(Vec::new(), Vec::new())
}

#[test]
fn the_built_in_database_is_azctl_itself_with_sqlds_own_flags() {
    let (data, key) = (Path::new("/s/sqld"), Path::new("/s/jwt.pub.pem"));
    assert_eq!(
        db_args(DbEngine::Builtin, DbStorage::Disk, data, key, 8080),
        [
            "local-db",
            "--http-listen-addr",
            "127.0.0.1:8080",
            "--db-path",
            "/s/sqld",
            "--auth-jwt-key-file",
            "/s/jwt.pub.pem"
        ]
    );
    assert_eq!(
        db_args(DbEngine::Builtin, DbStorage::Memory, data, key, 18_080),
        [
            "local-db",
            "--http-listen-addr",
            "127.0.0.1:18080",
            "--memory",
            "--auth-jwt-key-file",
            "/s/jwt.pub.pem"
        ]
    );
    assert_eq!(
        db_args(DbEngine::Sqld, DbStorage::Memory, data, key, 8080),
        [
            "--db-path",
            "/s/sqld",
            "--http-listen-addr",
            "127.0.0.1:8080",
            "--auth-jwt-key-file",
            "/s/jwt.pub.pem"
        ],
        "sqld keeps its data on disk whatever the setting says"
    );
}

/// A restart (a chaos drill's lost control plane, `dev restart`) serves the database with the
/// engine the environment started with, even when the settings changed meanwhile.
#[test]
fn a_restart_serves_the_database_with_the_engine_the_environment_started_with() {
    let settings = DbSettings {
        engine: Some(DbEngine::Sqld),
        storage: None,
    };
    let mut dev = DevJson::default();
    assert_eq!(
        db_of(Some(&dev), &settings).engine(),
        DbEngine::Sqld,
        "an environment from before the record: the settings"
    );
    dev.db = Some(DbSettings {
        engine: Some(DbEngine::Builtin),
        storage: Some(DbStorage::Memory),
    });
    assert_eq!(db_of(Some(&dev), &settings).engine(), DbEngine::Builtin);
    assert_eq!(db_of(Some(&dev), &settings).storage(), DbStorage::Memory);
    assert_eq!(db_of(None, &settings).engine(), DbEngine::Sqld);
}

/// `dev up` on a machine without git (a shipped AzCtl started from Finder): the control plane's
/// key and the token master are there before the throwaway secrets repo is made, and the repo is
/// a git repository made in-process (ctl/git.rs), so no git program is needed.
#[cfg(unix)]
#[test]
fn the_local_environments_secrets_need_no_git_and_its_keys_come_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = LocalConfig::default();
    cfg.paths.state_dir = Some(dir.path().to_path_buf());
    let (_run, entered) = begin(io().with_local(cfg).with_var("PATH", "/nonexistent"));
    dev_secret_env_public();
    let seed = super::super::control::jwt_seed(DEV_ENV);
    let repo = crate::ctx::var(super::super::secrets::REPO_ENV).ok();
    drop(entered);
    assert!(
        seed.is_some(),
        "the control plane's key is there without git"
    );
    let repo = std::path::PathBuf::from(repo.expect("the secrets repo is set for the run"));
    assert!(
        repo.join(".age-recipients").is_file(),
        "the repo is laid out"
    );
    assert!(
        repo.join(".git").is_dir(),
        "the throwaway repo is a git repository, made without the git program"
    );
}

/// A shipped AzCtl has no second binary: a process-mode node runs as azctl itself (`s3d` is a
/// role of the library, which links the node's code). A node program the settings name (a build
/// to try) runs instead, and one that is gone is said.
#[test]
fn a_node_runs_as_azctl_itself_unless_the_settings_name_a_node_program() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = LocalConfig::default();
    cfg.paths.state_dir = Some(dir.path().to_path_buf());
    let (_run, entered) = begin(io().with_local(cfg.clone()));
    let own = node_program().unwrap();
    drop(entered);
    assert_eq!(own, None, "azctl itself");
    let azinit = dir.path().join("azinit");
    std::fs::write(&azinit, b"").unwrap();
    cfg.paths.azinit = Some(azinit.clone());
    let (_run, entered) = begin(io().with_local(cfg.clone()));
    let chosen = node_program().unwrap();
    drop(entered);
    assert_eq!(chosen, Some(azinit));
    cfg.paths.azinit = Some(dir.path().join("gone"));
    let (_run, entered) = begin(io().with_local(cfg));
    let gone = node_program();
    drop(entered);
    assert!(
        gone.is_err(),
        "a chosen program that is gone is said, never replaced"
    );
    assert_eq!(NODE_ROLE, "s3d");
}

/// A program that does not start is said with what it is for and how to get it, never as a bare
/// "No such file or directory".
#[test]
fn a_program_that_does_not_start_is_named_with_how_to_get_it() {
    use std::ffi::OsStr;
    use std::io::{Error, ErrorKind};
    let missing = Error::from(ErrorKind::NotFound);
    let qemu = super::super::localrun::spawn_error(
        "n1",
        OsStr::new("/opt/homebrew/bin/qemu-system-aarch64"),
        &missing,
    )
    .to_string();
    assert!(
        qemu.contains("QEMU is not installed") && qemu.contains("brew install qemu"),
        "{qemu}"
    );
    let sqld =
        super::super::localrun::spawn_error("sqld", OsStr::new("sqld"), &missing).to_string();
    assert!(sqld.contains("sqld") && sqld.contains("built-in"), "{sqld}");
    let node =
        super::super::localrun::spawn_error("worker-meet", OsStr::new("npx"), &missing).to_string();
    assert!(node.contains("Node.js"), "{node}");
    let other =
        super::super::localrun::spawn_error("x", OsStr::new("frobnicate"), &missing).to_string();
    assert!(
        other.contains("frobnicate") && other.contains("not found"),
        "{other}"
    );
    let denied = super::super::localrun::spawn_error(
        "x",
        OsStr::new("/bin/thing"),
        &Error::from(ErrorKind::PermissionDenied),
    )
    .to_string();
    assert!(
        denied.contains("/bin/thing") && denied.to_lowercase().contains("permission"),
        "{denied}"
    );
}

/// No keychain prompt from a debug build (every rebuild is a new code signature, and macOS asks
/// again for each entry it reads): unless AZLIN_KEYCHAIN says otherwise, a debug azctl or AzCtl
/// keeps its secrets in the encrypted test file.
#[test]
fn a_debug_build_never_asks_the_os_keychain() {
    let (_run, entered) = begin(io());
    let chosen = super::super::keychain::backend();
    let asked = crate::ctx::var("AZLIN_KEYCHAIN").ok();
    drop(entered);
    if cfg!(debug_assertions) && asked.is_none() {
        assert_eq!(chosen, super::super::keychain::Backend::File);
    }
    let (_run, entered) = begin(io().with_var("AZLIN_KEYCHAIN", "macos"));
    let named = super::super::keychain::backend();
    drop(entered);
    assert_eq!(
        named,
        super::super::keychain::Backend::MacOs,
        "a choice still wins"
    );
}

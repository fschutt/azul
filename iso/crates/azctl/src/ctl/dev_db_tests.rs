//! The stack's databases as `dev up` and the stack start them (azctl's own stand-in for Turso,
//! or sqld), and the local environment's secrets, which need no git.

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
/// key and the token master are there before the throwaway secrets repo is made, and the repo
/// needs no git, since nobody reads its history.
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
    assert!(seed.is_some(), "the control plane's key is there without git");
    let repo = std::path::PathBuf::from(repo.expect("the secrets repo is set for the run"));
    assert!(repo.join(".age-recipients").is_file(), "the repo is laid out");
    assert!(!repo.join(".git").exists(), "the throwaway repo keeps no history");
}

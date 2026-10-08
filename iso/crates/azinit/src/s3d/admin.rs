//! The admin token and the node.toml keys that change at runtime (§7.2, §4.8 "node.toml changes at
//! runtime", X26).
//!
//! The admin token is checked against the SHA-256 in node.toml. It rotates only through
//! `POST /admin/admin-token`, authorised by the current token: the node first persists the new hash
//! where node.toml lives, then switches. Turso never carries a token or a hash, so a leaked Turso token
//! cannot take node admin. `POST /admin/master-keys` (the token-master anchors, §4.9) persists the same
//! way.
//!
//! Where node.toml lives decides how a change is persisted ([`Persist`]):
//! - process mode (`dev up`): `s3d` rewrites its `--node-toml` file itself;
//! - the image: `s3d` runs as uid 1000 and cannot write the ESP, so it leaves a [`ConfigRequest`] in
//!   [`CONFIG_DIR`]; `init` remounts every ESP read-write, rewrites `azlin/node.toml` there and in
//!   `/run/azlin/node.toml` ([`answer_requests`]) and answers `<id>.done` or `<id>.failed`.

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Where `s3d` asks `init` to change node.toml (the image; process mode has no init).
pub const CONFIG_DIR: &str = "/run/azlin/config";

/// How long `s3d` waits for `init`'s answer (its loop looks every 5 s at most).
pub const INIT_ANSWER_SECS: u64 = 30;

/// A change of node.toml's runtime keys.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigRequest {
    /// Names the answer files (`<id>.done`, `<id>.failed`).
    pub id: String,
    #[serde(default)]
    pub admin_token_sha256: Option<String>,
    #[serde(default)]
    pub master_keys: Option<Vec<String>>,
}

impl ConfigRequest {
    /// `text` (a node.toml) with the request's keys set; every other key kept.
    pub fn apply(&self, text: &str) -> Result<String, String> {
        todo!("ConfigRequest::apply({})", text.len())
    }
}

/// Why a change was not made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdminError {
    /// The request itself is wrong (HTTP 400).
    #[error("{0}")]
    BadRequest(String),
    /// node.toml could not be changed; nothing changed (HTTP 409).
    #[error("node.toml was not changed: {0}")]
    CannotPersist(String),
}

/// Where this node's node.toml is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Persist {
    /// Process mode: the `--node-toml` file.
    File(PathBuf),
    /// The image: requests to `init` in this directory ([`CONFIG_DIR`]).
    Init(PathBuf),
    /// Nowhere (why).
    Nowhere(String),
}

/// A 64-character hex SHA-256.
pub fn valid_sha256_hex(s: &str) -> bool {
    todo!("valid_sha256_hex({})", s.len())
}

/// Persists `req` where node.toml lives; returns once it is written (or why not).
pub async fn persist(target: &Persist, req: &ConfigRequest) -> Result<(), AdminError> {
    todo!("persist({target:?}, {})", req.id)
}

/// `init`'s side: answers every request in `dir` by rewriting each of `targets` (the ESPs' node.toml
/// and `/run/azlin/node.toml`), or, with `refuse`, by refusing all of them. Returns how many requests
/// it answered.
pub fn answer_requests(dir: &Path, targets: &[PathBuf], refuse: Option<&str>) -> usize {
    todo!(
        "answer_requests({}, {}, {refuse:?})",
        dir.display(),
        targets.len()
    )
}

/// The admin token's hash, and how a new one is persisted.
pub struct AdminToken {
    sha256: RwLock<Option<String>>,
    pub persist: Persist,
    rotating: tokio::sync::Mutex<()>,
}

impl AdminToken {
    pub fn new(sha256: Option<String>, persist: Persist) -> AdminToken {
        AdminToken {
            sha256: RwLock::new(sha256.map(|h| h.to_ascii_lowercase())),
            persist,
            rotating: tokio::sync::Mutex::new(()),
        }
    }

    /// Whether a token is configured (none: every admin request passes, as before).
    pub fn configured(&self) -> bool {
        todo!("AdminToken::configured")
    }

    /// Whether `bearer` is the admin token (constant time); every request when none is configured.
    pub fn allows(&self, bearer: Option<&str>) -> bool {
        todo!("AdminToken::allows({})", bearer.is_some())
    }

    /// Makes `new_sha256` the admin token's hash: persisted first, in effect only then. On any error
    /// the current token stays.
    pub async fn rotate(&self, new_sha256: &str) -> Result<(), AdminError> {
        let _one_at_a_time = self.rotating.lock().await;
        todo!("AdminToken::rotate({})", new_sha256.len())
    }
}

#[allow(dead_code)]
fn sleep_step() -> Duration {
    Duration::from_millis(200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::keys::Seed;
    use azlin_proto::node_toml::{NodeToml, Ports};

    fn hash(token: &str) -> String {
        crate::util::sha256_hex(token.as_bytes())
    }

    /// A node.toml with the admin token `old` in a fresh directory.
    fn node_toml(dir: &Path, old: &str) -> PathBuf {
        let n = NodeToml {
            node_id: 3,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: Some(hash(old)),
            master_keys: vec![],
            net: vec![],
            dns: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec![],
            bind: None,
            dev: Default::default(),
            iroh: Default::default(),
        };
        let p = dir.join("node.toml");
        std::fs::write(&p, n.to_toml()).unwrap();
        p
    }

    fn read(p: &Path) -> NodeToml {
        let text = std::fs::read_to_string(p).unwrap();
        NodeToml::parse(&text).unwrap()
    }

    #[test]
    fn a_hash_is_64_hex_characters() {
        assert!(valid_sha256_hex(&hash("x")));
        assert!(valid_sha256_hex(&hash("x").to_ascii_uppercase()));
        assert!(!valid_sha256_hex("abc"));
        assert!(!valid_sha256_hex(&"z".repeat(64)));
    }

    #[test]
    fn a_request_sets_its_keys_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let before = read(&p);
        let req = ConfigRequest {
            id: "r1".into(),
            admin_token_sha256: Some(hash("new")),
            master_keys: Some(vec!["g1:AAAA".into()]),
        };
        let text = req.apply(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let after = NodeToml::parse(&text).unwrap();
        assert_eq!(after.admin_token_sha256, Some(hash("new")));
        assert_eq!(after.master_keys, vec!["g1:AAAA".to_string()]);
        assert_eq!((after.node_id, after.seed.0), (3, before.seed.0));
    }

    #[tokio::test]
    async fn the_new_hash_is_written_to_node_toml_and_only_the_new_token_works() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let admin = AdminToken::new(Some(hash("old")), Persist::File(p.clone()));
        assert!(admin.configured());
        assert!(admin.allows(Some("old")));
        assert!(!admin.allows(Some("new")));
        assert!(!admin.allows(None));
        admin.rotate(&hash("new")).await.unwrap();
        assert!(admin.allows(Some("new")));
        assert!(!admin.allows(Some("old")), "the old token is gone");
        assert_eq!(read(&p).admin_token_sha256, Some(hash("new")));
    }

    #[tokio::test]
    async fn a_bad_hash_or_a_node_toml_that_cannot_be_written_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let admin = AdminToken::new(Some(hash("old")), Persist::File(p.clone()));
        let bad = admin.rotate("not-a-hash").await;
        assert!(matches!(bad, Err(AdminError::BadRequest(_))), "{bad:?}");
        let gone = dir.path().join("missing").join("node.toml");
        let lost = AdminToken::new(Some(hash("old")), Persist::File(gone));
        let r = lost.rotate(&hash("new")).await;
        assert!(matches!(r, Err(AdminError::CannotPersist(_))), "{r:?}");
        assert!(lost.allows(Some("old")), "the old token stays");
        let nowhere = Persist::Nowhere("fw_cfg".into());
        let fixed = AdminToken::new(Some(hash("old")), nowhere);
        assert!(fixed.rotate(&hash("new")).await.is_err());
        assert!(fixed.allows(Some("old")));
        assert_eq!(read(&p).admin_token_sha256, Some(hash("old")));
    }

    #[tokio::test]
    async fn under_init_the_change_goes_through_a_request_that_init_answers() {
        let dir = tempfile::tempdir().unwrap();
        let requests = dir.path().join("config");
        std::fs::create_dir_all(&requests).unwrap();
        let esp = dir.path().join("esp");
        let run = dir.path().join("run");
        std::fs::create_dir_all(&esp).unwrap();
        std::fs::create_dir_all(&run).unwrap();
        let targets = vec![node_toml(&esp, "old"), node_toml(&run, "old")];
        // init's loop, played by a thread
        let (dir2, targets2) = (requests.clone(), targets.clone());
        let init = std::thread::spawn(move || {
            for _ in 0..100 {
                if answer_requests(&dir2, &targets2, None) > 0 {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        });
        let admin = AdminToken::new(Some(hash("old")), Persist::Init(requests.clone()));
        admin.rotate(&hash("new")).await.unwrap();
        assert!(init.join().unwrap(), "init answered");
        assert!(admin.allows(Some("new")));
        for t in &targets {
            assert_eq!(read(t).admin_token_sha256, Some(hash("new")));
        }
        let left: Vec<_> = std::fs::read_dir(&requests).unwrap().collect();
        assert!(left.is_empty(), "requests and answers are cleaned up");
    }

    #[tokio::test]
    async fn init_refuses_a_node_toml_that_did_not_come_from_the_esp() {
        let dir = tempfile::tempdir().unwrap();
        let requests = dir.path().join("config");
        std::fs::create_dir_all(&requests).unwrap();
        let dir2 = requests.clone();
        let init = std::thread::spawn(move || {
            for _ in 0..100 {
                if answer_requests(&dir2, &[], Some("node.toml came from QEMU's fw_cfg")) > 0 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let admin = AdminToken::new(Some(hash("old")), Persist::Init(requests));
        let r = admin.rotate(&hash("new")).await;
        init.join().unwrap();
        match r {
            Err(AdminError::CannotPersist(why)) => assert!(why.contains("fw_cfg"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(admin.allows(Some("old")));
    }
}

//! The admin token and the node.toml keys that change at runtime.
//!
//! The admin token is checked against the SHA-256 in node.toml; without one every admin request is
//! refused. It rotates only through `POST /admin/admin-token`, authorised by the current token: the
//! node first stores the new hash where node.toml lives, and only then switches. Turso never
//! carries a token or a hash, so a leaked Turso token cannot take over a node's admin port.
//! `POST /admin/master-keys` (the token-master anchors) is stored the same way.
//!
//! Where node.toml lives decides how a change is persisted ([`Persist`]):
//! - process mode (`dev up`): `s3d` rewrites its `--node-toml` file itself;
//! - the image: `s3d` runs as uid 1000 and cannot write the ESP, so it leaves a [`ConfigRequest`] in
//!   [`CONFIG_DIR`]; `init` rewrites the node.toml on the volumes that hold THIS node's file
//!   (read-write only while it does; a node.toml of another node's disk is never written) and
//!   `/run/azlin/node.toml` ([`answer_requests`]) and answers `<id>.done` or `<id>.failed`. A volume
//!   can hold a node.toml for each release ([`Files`]).

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::Duration;

use azlin_proto::node_toml::set_key;
use serde::{Deserialize, Serialize};

/// Where `s3d` asks `init` to change node.toml (the image; process mode has no init).
pub const CONFIG_DIR: &str = crate::contract::files::CONFIG_DIR;

/// How long `s3d` waits for `init`'s answer (its loop looks every 5 s at most).
pub const INIT_ANSWER_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);

/// A change of node.toml's runtime keys.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigRequest {
    /// Names the answer files (`<id>.done`, `<id>.failed`).
    pub id: String,
    /// The new admin token's hash (`POST /admin/admin-token`).
    #[serde(default)]
    pub admin_token_sha256: Option<String>,
    /// When the node took it (unix seconds): with every new hash, and alone when node.toml had
    /// none ([`AdminToken::stamp`]).
    #[serde(default)]
    pub admin_token_set_at: Option<i64>,
    /// The new token-master anchors (`POST /admin/master-keys`).
    #[serde(default)]
    pub master_keys: Option<Vec<String>>,
    /// The node's renewed Turso token ([`super::node_token`]). Written to init's request file
    /// (mode 0600) and nowhere else: `Debug` shows `<redacted>` (ARCH27 RF10).
    #[serde(default, serialize_with = "azlin_proto::secret::exposed")]
    pub control_token: Option<azlin_proto::Secret<String>>,
    /// The `[vswitch]` section set or removed (`POST /admin/vswitch`).
    #[serde(default)]
    pub vswitch: Option<VswitchChange>,
    /// The `[firewall]` section changed (`POST /admin/firewall`).
    #[serde(default)]
    pub firewall: Option<FirewallChange>,
}

/// A change of node.toml's `[firewall]`: `enabled` set, `admin_from` replaced when given. The boot
/// `peers` stay; s3d keeps the live set current from Turso anyway.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FirewallChange {
    /// `[firewall] enabled` after the change: init applies the ruleset, or removes it.
    pub enabled: bool,
    /// The new `admin_from` (IPv4 ranges as `network/len`; empty: anyone, the token guards the
    /// port). None keeps the node's own.
    #[serde(default)]
    pub admin_from: Option<Vec<String>>,
}

/// A change of node.toml's `[vswitch]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VswitchChange {
    /// Write this `[vswitch]` section.
    Set(azlin_proto::node_toml::Vswitch),
    /// Remove the section; init takes the VLAN down.
    Remove,
}

impl ConfigRequest {
    /// `text` (a node.toml) with the request's keys set; every other key kept.
    pub fn apply(&self, text: &str) -> Result<String, String> {
        let mut out = text.to_string();
        if let Some(h) = &self.admin_token_sha256 {
            let value = toml::Value::String(h.to_ascii_lowercase());
            out = set_key(&out, "admin_token_sha256", value)?;
        }
        if let Some(t) = self.admin_token_set_at {
            out = set_key(&out, "admin_token_set_at", toml::Value::Integer(t))?;
        }
        if let Some(keys) = &self.master_keys {
            let values = keys.iter().map(|k| toml::Value::String(k.clone()));
            out = set_key(&out, "master_keys", toml::Value::Array(values.collect()))?;
        }
        if let Some(t) = &self.control_token {
            let value = toml::Value::String(t.expose().clone());
            out = set_key(&out, "control_token", value)?;
        }
        if let Some(fw) = &self.firewall {
            // the section as node.toml has it, so the boot peers stay
            let mut section = azlin_proto::node_toml::NodeToml::parse(&out)
                .map_err(|e| e.to_string())?
                .firewall;
            section.enabled = fw.enabled;
            if let Some(from) = &fw.admin_from {
                section.admin_from = from.clone();
            }
            let value = toml::Value::try_from(&section).map_err(|e| e.to_string())?;
            out = set_key(&out, "firewall", value)?;
        }
        match &self.vswitch {
            Some(VswitchChange::Set(v)) => {
                let value = toml::Value::try_from(v).map_err(|e| e.to_string())?;
                out = set_key(&out, "vswitch", value)?;
            }
            Some(VswitchChange::Remove) => {
                out = azlin_proto::node_toml::remove_key(&out, "vswitch")?;
            }
            None => {}
        }
        Ok(out)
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
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A fresh request id.
pub fn request_id() -> String {
    azlin_proto::random_id("r")
}

/// A request and its answer are small: read at most this much.
const SMALL_FILE: u64 = 64 * 1024;

/// The node.toml files a change goes into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    /// Those of the running release, which knows every name of a change. init's own copy, which this boot
    /// goes by, is the last.
    pub of_this_release: Vec<PathBuf>,
    /// Those of a release in another slot, which a rollback would start. They get only what they have a
    /// name for ([`azlin_proto::node_toml::carry_over`]).
    pub of_others: Vec<PathBuf>,
}

impl Files {
    /// One file, of the running release.
    pub fn only(path: impl Into<PathBuf>) -> Files {
        Files {
            of_this_release: vec![path.into()],
            of_others: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.of_this_release.len() + self.of_others.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn all(&self) -> impl Iterator<Item = &PathBuf> {
        self.of_others.iter().chain(&self.of_this_release)
    }
}

/// Every target with `req` applied, all or nothing (K3-7): all texts are made before the first
/// file is written, and every new file is written and synced on its ESP before the first is renamed
/// ([`crate::util::durable::replace_all`]), so an ESP that does not take the write leaves every
/// node.toml as it was, and the 409 the caller answers holds: nothing changed. A change that the store
/// could not start with is refused ([`crate::contract::started::fits`]). Mode 0600, because
/// node.toml holds the seed. Should a rename itself fail after others, the old texts are put back.
fn apply_all(targets: &Files, req: &ConfigRequest) -> Result<usize, String> {
    change_all(targets, |text| req.apply(text))
}

/// [`apply_all`] for any change: `change` gives the new text for an old one.
///
/// # Errors
/// Why nothing was changed. When it cannot be known that everything is as before, the sentence says so.
pub(crate) fn change_all(
    targets: &Files,
    change: impl Fn(&str) -> Result<String, String>,
) -> Result<usize, String> {
    use crate::util::durable::{replace_all, DurableFile};
    let read = |t: &PathBuf| {
        crate::util::safe_fs::read_regular_string(t, crate::contract::files::NODE_TOML_MAX)
            .map_err(|e| format!("{}: {e}", t.display()))
    };
    let mut of_this = Vec::new();
    for t in &targets.of_this_release {
        let text = read(t)?;
        let new = change(&text)?;
        let node = azlin_proto::node_toml::NodeToml::parse(&new)
            .map_err(|e| format!("{}: {e}", t.display()))?;
        crate::contract::started::fits(&node)?;
        of_this.push((DurableFile::secret(t), text, new));
    }
    let Some((_, before, after)) = of_this.last() else {
        return Err("no node.toml to change".into());
    };
    let mut texts = Vec::new();
    for t in &targets.of_others {
        let text = read(t)?;
        let new = azlin_proto::node_toml::carry_over(&text, before, after)
            .map_err(|e| format!("{}: {e}", t.display()))?;
        if !new.left_out.is_empty() {
            log::warn!(
                target: "azlin::persist",
                "{}: the release this node.toml is for may not know {}: left out",
                t.display(),
                new.left_out.join(", ")
            );
        }
        texts.push((DurableFile::secret(t), text, new.text));
    }
    texts.append(&mut of_this);
    let new: Vec<(&DurableFile, &[u8])> = texts
        .iter()
        .map(|(f, _, new)| (f, new.as_bytes()))
        .collect();
    if let Err(e) = replace_all(&new) {
        let undone: Vec<(&DurableFile, &[u8])> = texts
            .iter()
            .take(e.renamed)
            .map(|(f, old, _)| (f, old.as_bytes()))
            .collect();
        let back = match replace_all(&undone) {
            Ok(()) => String::new(),
            // AzCtl keeps both tokens on "may have written" (an open outcome), never drops the new
            Err(again) => format!(
                "; the old node.toml was not put back ({again}): init may have written the change on some of them"
            ),
        };
        return Err(format!("{e}{back}"));
    }
    Ok(texts.len())
}

/// Persists `req` where node.toml lives; returns once it is written (or why not).
pub async fn persist(target: &Persist, req: &ConfigRequest) -> Result<(), AdminError> {
    match target {
        Persist::File(path) => apply_all(&Files::only(path), req)
            .map(|_| ())
            .map_err(AdminError::CannotPersist),
        Persist::Init(dir) => ask_init(dir, req).await,
        Persist::Nowhere(why) => Err(AdminError::CannotPersist(why.clone())),
    }
}

/// Leaves `req` for init and waits for its answer.
async fn ask_init(dir: &Path, req: &ConfigRequest) -> Result<(), AdminError> {
    let cannot = AdminError::CannotPersist;
    let body = serde_json::to_vec(req).map_err(|e| cannot(e.to_string()))?;
    let file = dir.join(format!("{}.json", req.id));
    crate::util::durable::DurableFile::secret(&file)
        .replace(&body)
        .map_err(|e| cannot(format!("{}: {e}", file.display())))?;
    let done = dir.join(format!("{}.done", req.id));
    let failed = dir.join(format!("{}.failed", req.id));
    let deadline = tokio::time::Instant::now() + INIT_ANSWER_SECS.to_duration();
    let tidy = |p: &Path| {
        if let Err(e) = std::fs::remove_file(p) {
            log::warn!(target: "azlin::persist", "{}: {e}", p.display());
        }
    };
    loop {
        #[expect(
            clippy::disallowed_methods,
            reason = "X-DELTA-INTEGRITY3-12 B loud at the deadline: init's answer file that cannot be looked at is 'not answered yet' and the wait goes on to its deadline, where it fails with its own error"
        )]
        if done.exists() {
            tidy(&done);
            return Ok(());
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "X-DELTA-INTEGRITY3-12 B loud at the deadline: the same wait; a failure answer that cannot be looked at is read at the deadline's error"
        )]
        if failed.exists() {
            let why = crate::util::safe_fs::read_regular_string(&failed, SMALL_FILE)
                .unwrap_or_else(|e| format!("(the answer does not read: {e})"));
            tidy(&failed);
            return Err(cannot(why.trim().to_string()));
        }
        if tokio::time::Instant::now() >= deadline {
            // take the request back so a late init does not apply it
            let taken = std::fs::remove_file(&file).is_ok();
            return Err(cannot(if taken {
                "init did not answer".to_string()
            } else {
                "init did not answer in time; it may have written node.toml".to_string()
            }));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// `init`'s side: answers every request in `dir` by rewriting each of `targets` (this node's node.toml
/// on the ESPs that hold it, and `/run/azlin/node.toml`), or, with `refuse`, by refusing all of them.
/// Returns how many requests it answered.
pub fn answer_requests(dir: &Path, targets: &Files, refuse: Option<&str>) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut requests: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    requests.sort();
    if refuse.is_none() && !requests.is_empty() {
        remove_node_toml_leftovers(targets);
    }
    for path in &requests {
        let id = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        // A request s3d left is read only as a small regular file (no link, no FIFO, no
        // device), and the answer is a new file (a link planted there is unlinked, not written
        // through).
        let read = crate::util::safe_fs::read_regular(path, SMALL_FILE);
        // taken before it is applied (DURABLE27 round 2): once it is gone here, s3d's deadline
        // cannot take it back and says init may have written node.toml, never a definite failure
        // of a change init is writing; one s3d took back already is not applied (s3d answered)
        let taken = match crate::util::durable::claim(path) {
            Ok(true) => Ok(()),
            Ok(false) => continue,
            Err(e) => Err(format!("the request could not be taken: {e}")),
        };
        let outcome = match (refuse, taken, read) {
            (Some(why), _, _) => Err(why.to_string()),
            (None, Err(why), _) => Err(why),
            (None, Ok(()), Err(e)) => Err(e.to_string()),
            (None, Ok(()), Ok(bytes)) => match serde_json::from_slice::<ConfigRequest>(&bytes) {
                Ok(req) => apply_all(targets, &req),
                // serde's message without the values it quotes: a request carries the control
                // token, and the answer reaches s3d's log and the operator (ARCH27 RF10)
                Err(e) => Err(format!(
                    "not a request: {}",
                    azlin_proto::scrub::serde_message(&e.to_string())
                )),
            },
        };
        let (name, body) = match outcome {
            Ok(n) => (format!("{id}.done"), format!("{n} file(s)")),
            Err(why) => (format!("{id}.failed"), why),
        };
        let answer = dir.join(name);
        // a new file renamed into place (a link planted at the name is unlinked, never written
        // through), so s3d sees the answer whole or not at all
        if let Err(e) = crate::util::durable::DurableFile::new(&answer).replace(body.as_bytes()) {
            log::error!(target: "azlin::persist", "{}: {e}", answer.display());
        }
    }
    requests.len()
}

/// DURABLE27 round 2: the staging files a crash of an earlier init left beside each node.toml
/// (each replace stages in a file of its own, so nothing overwrites one); the side ESPs are only
/// mounted while init answers, so they go here, before the change is written.
pub(crate) fn remove_node_toml_leftovers(targets: &Files) {
    for t in targets.all() {
        let dir = t
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let Some(name) = t.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        for p in crate::util::durable::remove_crash_leftovers(dir, Some(name)) {
            log::warn!(target: "azlin::persist", "{}: a crash's staging file; removed", p.display());
        }
    }
}

/// What the node makes of a request's admin token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// The token, in effect from `set_at` until `expires_at` (unix seconds).
    Allowed { set_at: i64, expires_at: i64 },
    /// The token, past its lifetime ([`azlin_proto::admin_token::LIFETIME_SECS`]).
    Expired,
    /// No token, or another one.
    Refused,
    /// The node has no token configured: every request is refused.
    NotConfigured,
}

/// The admin token's hash, when the node took it, and how a new one is persisted.
pub struct AdminToken {
    /// The current token's SHA-256, lower-case hex. None: no token, and the admin port refuses
    /// every request.
    sha256: RwLock<Option<String>>,
    /// When the node took the current hash, and whether node.toml says so (false: this run's
    /// start stands in until [`AdminToken::stamp`] wrote it).
    set_at: RwLock<(i64, bool)>,
    /// How long a token lives ([`azlin_proto::admin_token::LIFETIME_SECS`]; a dev build's node.toml
    /// may shorten it).
    lifetime: i64,
    /// Where a new hash is stored before it takes effect.
    pub persist: Persist,
    /// Held during a rotation, so two rotations cannot interleave their store and switch.
    rotating: tokio::sync::Mutex<()>,
}

impl AdminToken {
    /// A token taken at an unknown time (counted from now), with the default lifetime.
    pub fn new(sha256: Option<String>, persist: Persist) -> AdminToken {
        let life = azlin_proto::admin_token::LIFETIME_SECS.to_i64();
        AdminToken::with_lifetime(sha256, None, life, crate::util::now(), persist)
    }

    /// A token node.toml says was taken at `set_at` (none: counted from `now` until stamped),
    /// living `lifetime` seconds.
    pub fn with_lifetime(
        sha256: Option<String>,
        set_at: Option<i64>,
        lifetime: i64,
        now: i64,
        persist: Persist,
    ) -> AdminToken {
        AdminToken {
            sha256: RwLock::new(sha256.map(|h| h.to_ascii_lowercase())),
            set_at: RwLock::new((set_at.unwrap_or(now), set_at.is_some())),
            lifetime,
            persist,
            rotating: tokio::sync::Mutex::new(()),
        }
    }

    /// Whether a token is configured (none: the admin port refuses every request).
    pub fn configured(&self) -> bool {
        self.current().is_some()
    }

    fn current(&self) -> Option<String> {
        let held = self.sha256.read().unwrap_or_else(|p| p.into_inner());
        held.clone()
    }

    /// When the current token started and ends (`/admin/status`).
    pub fn lifetime_of_current(&self) -> (i64, i64) {
        let (set_at, _) = *self.set_at.read().unwrap_or_else(|p| p.into_inner());
        (set_at, set_at.saturating_add(self.lifetime))
    }

    /// What `bearer` is at `now` (the hash compared in constant time). With no token configured
    /// nothing passes: a node.toml without `admin_token_sha256` leaves the admin port shut, not
    /// open. The hard reset writes one.
    pub fn check(&self, bearer: Option<&str>, now: i64) -> Check {
        let Some(want) = self.current() else {
            return Check::NotConfigured;
        };
        let Some(got) = bearer else {
            return Check::Refused;
        };
        let got = crate::util::sha256_hex(got.as_bytes());
        if !azlin_proto::ct_eq(got.as_bytes(), want.as_bytes()) {
            return Check::Refused;
        }
        let (set_at, expires_at) = self.lifetime_of_current();
        if now >= expires_at {
            return Check::Expired;
        }
        Check::Allowed { set_at, expires_at }
    }

    /// Whether `bearer` is the admin token and in its lifetime now.
    pub fn allows(&self, bearer: Option<&str>) -> bool {
        matches!(
            self.check(bearer, crate::util::now()),
            Check::Allowed { .. }
        )
    }

    /// Makes `new_sha256` the admin token's hash: persisted first, in effect only then. On any error
    /// the current token stays.
    pub async fn rotate(&self, new_sha256: &str) -> Result<(), AdminError> {
        self.rotate_at(new_sha256, crate::util::now()).await
    }

    /// [`AdminToken::rotate`], the new token's life starting at `now`, and never before the
    /// token it replaces took effect (a renewal may have taken effect at its signer's later
    /// time): each token is taken after the one before, so a renewal signed for an older one
    /// stays older than the token in effect, whichever clock signed it.
    pub async fn rotate_at(&self, new_sha256: &str, now: i64) -> Result<(), AdminError> {
        let _one_at_a_time = self.rotating.lock().await;
        let new = new_sha256.trim().to_ascii_lowercase();
        if !valid_sha256_hex(&new) {
            let why = "sha256: the new token's SHA-256, 64 hex characters";
            return Err(AdminError::BadRequest(why.into()));
        }
        let (before, known) = *self.set_at.read().unwrap_or_else(|p| p.into_inner());
        let now = if known {
            now.max(before.saturating_add(1))
        } else {
            now
        };
        let req = ConfigRequest {
            id: request_id(),
            admin_token_sha256: Some(new.clone()),
            admin_token_set_at: Some(now),
            master_keys: None,
            control_token: None,
            vswitch: None,
            firewall: None,
        };
        persist(&self.persist, &req).await?;
        *self.sha256.write().unwrap_or_else(|p| p.into_inner()) = Some(new);
        *self.set_at.write().unwrap_or_else(|p| p.into_inner()) = (now, true);
        Ok(())
    }

    /// Makes `new_sha256` the admin token without the current one: `renewal` must carry a
    /// signature of a token-master generation `trust` accepts over this node, the hash and a time
    /// within [`azlin_proto::admin_token::RENEWAL_SKEW_SECS`] of `now` and after the token in
    /// effect was taken (a renewal sent again never brings an older token back). An expired (or lost) token
    /// is renewed this way; a legacy node trusts no generation and renews nothing.
    pub async fn renew(
        &self,
        new_sha256: &str,
        renewal: &azlin_proto::admin_token::Renewal,
        node_id: u64,
        trust: &azlin_proto::master::Trust,
        overlap: i64,
        now: i64,
    ) -> Result<(), AdminError> {
        use azlin_proto::admin_token::{renewal_fresh, renewal_message};
        let refused = |why: &str| Err(AdminError::BadRequest(format!("renewal refused: {why}")));
        let new = new_sha256.trim().to_ascii_lowercase();
        if !valid_sha256_hex(&new) {
            return refused("sha256 is not the new token's SHA-256 (64 hex characters)");
        }
        // legacy trust takes every row unsigned: it must not take every renewal too
        if trust.is_legacy() || trust.trusted.is_empty() {
            return refused(
                "this node trusts no token-master generation (POST /admin/master-keys)",
            );
        }
        if !renewal_fresh(renewal.at, now) {
            return refused("signed too long ago (or ahead of this node's clock)");
        }
        // a renewal is for a token newer than the one in effect: one signed before it (a
        // renewal sent again after a later rotation) would bring an older token back
        let (set_at, _) = *self.set_at.read().unwrap_or_else(|p| p.into_inner());
        if renewal.at <= set_at {
            return refused("signed before the token in effect was taken (a renewal sent again)");
        }
        let msg = renewal_message(node_id, &new, renewal.at);
        if let Err(why) = trust.check_row(&msg, Some(renewal.sig.as_str()), now, overlap) {
            return refused(&why);
        }
        // the renewed token takes effect no earlier than its signed time: a signer whose clock
        // runs ahead of this node's (up to the skew allowed) leaves the token in effect, and
        // every later one, after it, so the same renewal sent again stays refused
        self.rotate_at(&new, now.max(renewal.at)).await
    }

    /// Writes this run's start as the token's into node.toml when node.toml had none (a node.toml
    /// from before lifetimes), so a restart does not start the life again. Whether it wrote one.
    pub async fn stamp(&self) -> Result<bool, AdminError> {
        let _one_at_a_time = self.rotating.lock().await;
        let (set_at, known) = *self.set_at.read().unwrap_or_else(|p| p.into_inner());
        if known || !self.configured() {
            return Ok(false);
        }
        let req = ConfigRequest {
            id: request_id(),
            admin_token_set_at: Some(set_at),
            ..Default::default()
        };
        persist(&self.persist, &req).await?;
        self.set_at.write().unwrap_or_else(|p| p.into_inner()).1 = true;
        Ok(true)
    }

    /// [`AdminToken::stamp`] until node.toml took the start or needs none, tried again every
    /// `every`; whether it wrote one. DURABLE27 round 2 (a K4 pattern): it was tried once per
    /// start, so a start whose write failed (init busy, an ESP that did not remount) counted the
    /// token's life from each start. The first failure is said; the tries go on quietly.
    pub async fn stamp_until_written(&self, every: Duration) -> bool {
        let mut said = false;
        loop {
            match self.stamp().await {
                Ok(wrote) => return wrote,
                Err(e) if !said => {
                    log::warn!(target: "azlin::admin_token", "admin_token_set_at not written ({e}): tried again every {} s; until then the token's life counts from this start", every.as_secs());
                    said = true;
                }
                Err(_) => {}
            }
            tokio::time::sleep(every).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two files of the running release.
    fn both(first: &Path, second: &Path) -> Files {
        Files {
            of_this_release: vec![first.into(), second.into()],
            of_others: vec![],
        }
    }

    /// A node.toml of the release in the other slot: it has a name this release does not know, and lacks
    /// one that this release sets. It gets the new token, keeps the rest, and still starts after a
    /// rollback.
    #[test]
    fn the_node_toml_of_another_release_gets_only_the_names_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let of_this = dir.path().join("node.toml");
        let common = "node_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"old\"\n";
        std::fs::write(&of_this, common).unwrap();
        let of_other = dir.path().join("other.toml");
        std::fs::write(&of_other, format!("{common}a_name_of_that_release = 3\n")).unwrap();
        let req = ConfigRequest {
            id: "r1".into(),
            control_token: Some("new".into()),
            admin_token_set_at: Some(9),
            ..Default::default()
        };
        let files = Files {
            of_this_release: vec![of_this.clone()],
            of_others: vec![of_other.clone()],
        };
        assert_eq!(apply_all(&files, &req), Ok(2));
        assert_eq!(read(&of_this).admin_token_set_at, Some(9));
        let other: toml::Table = std::fs::read_to_string(&of_other).unwrap().parse().unwrap();
        assert_eq!(other["control_token"].as_str(), Some("new"));
        assert_eq!(other["a_name_of_that_release"].as_integer(), Some(3));
        assert!(!other.contains_key("admin_token_set_at"));
        // without a file of the running release there is no change to take over
        let only_others = Files {
            of_this_release: vec![],
            of_others: vec![of_other],
        };
        assert!(apply_all(&only_others, &req).is_err());
    }

    /// The store that runs has its settings already, so a node.toml that is too large showed only when it
    /// started again, and then it did not start any more.
    #[test]
    fn a_change_that_the_store_could_not_start_with_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = node_toml(dir.path(), "old");
        let before = std::fs::read(&target).unwrap();
        let req = ConfigRequest {
            id: "r1".into(),
            control_token: Some("t".repeat(crate::contract::started::SETTINGS_MAX).into()),
            ..Default::default()
        };
        let why = apply_all(&Files::only(&target), &req).unwrap_err();
        assert!(why.contains("at most 65536"), "{why}");
        assert_eq!(std::fs::read(&target).unwrap(), before);
    }

    /// init (root) answers requests s3d left in its directory. A symlink s3d planted where the
    /// answer goes must not be written through, and a request that is a link is refused.
    #[cfg(unix)]
    #[test]
    fn init_answers_requests_without_following_a_link_s3d_planted() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        std::os::unix::fs::symlink(&victim, dir.path().join("r1.failed")).unwrap();
        std::fs::write(dir.path().join("r1.json"), b"{}").unwrap();
        assert_eq!(
            answer_requests(dir.path(), &Files::default(), Some("refused")),
            1
        );
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"keep",
            "written through the link"
        );
        let answer = std::fs::read_to_string(dir.path().join("r1.failed")).unwrap();
        assert_eq!(answer, "refused");
        // a request that is a link to a file elsewhere is not read
        std::os::unix::fs::symlink(&victim, dir.path().join("r2.json")).unwrap();
        assert_eq!(answer_requests(dir.path(), &Files::default(), None), 1);
        let why = std::fs::read_to_string(dir.path().join("r2.failed")).unwrap();
        assert!(!why.contains("keep") && !why.is_empty(), "{why}");
    }

    /// ARCH27 RF10: a request init cannot read was answered with serde's message, which quotes
    /// the value: the control token of a request whose other field had the wrong type reached
    /// the `.failed` answer, s3d's log and the operator. The answer names what was expected.
    #[test]
    fn k11_a_request_init_cannot_read_is_answered_without_its_values() {
        let dir = tempfile::tempdir().unwrap();
        let secret = "eyJrMTEtdG9rZW4tbmV2ZXItYW5zd2VyZWQ";
        std::fs::write(
            dir.path().join("r1.json"),
            format!("{{\"id\":\"r1\",\"admin_token_set_at\":\"{secret}\"}}"),
        )
        .unwrap();
        assert_eq!(answer_requests(dir.path(), &Files::default(), None), 1);
        let why = std::fs::read_to_string(dir.path().join("r1.failed")).unwrap();
        assert!(why.starts_with("not a request"), "{why}");
        assert!(!why.contains(secret), "{why}");
        assert!(why.contains("expected i64"), "{why}");
        // and the request's Debug never shows a token it holds
        let req = ConfigRequest {
            id: "r2".into(),
            control_token: Some(secret.into()),
            ..Default::default()
        };
        assert!(!format!("{req:?}").contains(secret));
        let written = serde_json::to_string(&req).unwrap();
        assert!(
            written.contains(secret),
            "init's request carries it: {written}"
        );
    }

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
            admin_token_set_at: None,
            master_keys: vec![],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec![],
            bind: None,
            dev: Default::default(),
            iroh: Default::default(),
            tls: Default::default(),
            firewall: Default::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: Default::default(),
            native: None,
            logs: None,
        };
        let p = dir.join("node.toml");
        std::fs::write(&p, n.to_toml()).unwrap();
        p
    }

    fn read(p: &Path) -> NodeToml {
        let text = std::fs::read_to_string(p).unwrap();
        NodeToml::parse(&text).unwrap()
    }

    /// K3-7: init writes node.toml to this node's ESPs and /run. One target that does not take the write
    /// (here: a directory planted where its new file goes) used to leave the targets before it
    /// with the new admin token, which AzCtl drops on the 409. Now nothing is changed, and nothing
    /// staged is left behind.
    #[cfg(unix)]
    #[test]
    fn k3_7_a_node_toml_change_is_all_or_nothing_across_the_esps() {
        use crate::util::durable::{fail_next_stage, stage_fault_waits};
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let first = node_toml(a.path(), "old");
        let second = node_toml(b.path(), "old");
        let before = std::fs::read(&first).unwrap();
        // the second ESP does not take the write
        fail_next_stage(&second);
        let req = ConfigRequest {
            id: "r9".into(),
            admin_token_sha256: Some(hash("new")),
            admin_token_set_at: Some(1_700_000_000),
            ..Default::default()
        };
        let r = apply_all(&both(&first, &second), &req);
        assert!(!stage_fault_waits(&second), "the fault never fired");
        assert!(r.is_err(), "{r:?}");
        assert_eq!(
            std::fs::read(&first).unwrap(),
            before,
            "the first ESP took the new token although the second did not"
        );
        assert_eq!(read(&first).admin_token_sha256, Some(hash("old")));
        assert_eq!(read(&second).admin_token_sha256, Some(hash("old")));
        let staged = std::fs::read_dir(a.path())
            .unwrap()
            .flatten()
            .any(|e| crate::util::durable::is_staging(&e.file_name().to_string_lossy()));
        assert!(!staged, "a staged file stayed");
        // once the ESP takes writes the same change lands on both
        assert_eq!(apply_all(&both(&first, &second), &req), Ok(2));
        assert_eq!(read(&first).admin_token_sha256, Some(hash("new")));
        assert_eq!(read(&second).admin_token_sha256, Some(hash("new")));
    }

    /// DURABLE27 round 2: a crash between writing a node.toml's staging file and its rename left
    /// the file on the ESP for good (a name of its own per replace: nothing overwrites it). The
    /// next change init answers removes it, and only node.toml's.
    #[test]
    fn round2_a_staging_file_a_crash_left_beside_node_toml_goes_with_the_next_change() {
        let esp = tempfile::tempdir().unwrap();
        let requests = tempfile::tempdir().unwrap();
        let target = node_toml(esp.path(), "old");
        let left = esp.path().join("node.toml.0123456789abcdef.0.new");
        std::fs::write(&left, b"half a node.toml").unwrap();
        let other = esp.path().join("floor.0123456789abcdef.0.new");
        std::fs::write(&other, b"not node.toml's").unwrap();
        let req = ConfigRequest {
            id: "r1".into(),
            admin_token_sha256: Some(hash("new")),
            admin_token_set_at: Some(1_700_000_000),
            ..Default::default()
        };
        std::fs::write(
            requests.path().join("r1.json"),
            serde_json::to_vec(&req).unwrap(),
        )
        .unwrap();
        assert_eq!(
            answer_requests(requests.path(), &Files::only(&target), None),
            1
        );
        assert!(requests.path().join("r1.done").exists());
        assert_eq!(read(&target).admin_token_sha256, Some(hash("new")));
        assert!(!left.exists(), "the crash's staging file stayed on the ESP");
        assert!(other.exists(), "another file's staging file went");
    }

    /// TESTREVIEW27 (DURABLE27, an ARCH27 K4 pattern): init removed a request only after it had
    /// applied it, so s3d's deadline could take back a request init was writing and report "init
    /// did not answer", a definite failure, while the ESP took the new hash. init takes the
    /// request before it writes anything now (its file operations, in order), and s3d's deadline
    /// then finds it gone and says init may have written node.toml.
    #[test]
    fn a_request_init_has_read_is_not_reported_failed() {
        let esp = tempfile::tempdir().unwrap();
        let requests = tempfile::tempdir().unwrap();
        let target = node_toml(esp.path(), "old");
        let req = ConfigRequest {
            id: "r1".into(),
            admin_token_sha256: Some(hash("new")),
            admin_token_set_at: Some(1_700_000_000),
            ..Default::default()
        };
        let request = requests.path().join("r1.json");
        std::fs::write(&request, serde_json::to_vec(&req).unwrap()).unwrap();
        let ops = crate::util::durable::record(|| {
            assert_eq!(
                answer_requests(requests.path(), &Files::only(&target), None),
                1
            );
        });
        let taken = ops
            .iter()
            .position(|o| *o == format!("remove {}", request.display()))
            .unwrap_or_else(|| panic!("the request was not taken: {ops:#?}"));
        let written = ops
            .iter()
            .position(|o| o.starts_with("create ") && o.contains("node.toml"))
            .unwrap_or_else(|| panic!("node.toml was not written: {ops:#?}"));
        assert!(taken < written, "written before it was taken: {ops:#?}");
        assert_eq!(read(&target).admin_token_sha256, Some(hash("new")));
        assert!(requests.path().join("r1.done").exists());
    }

    /// s3d's side of it: a request init took and has not answered by the deadline is an open
    /// outcome (AzCtl keeps both tokens), never "init did not answer".
    #[tokio::test(start_paused = true)]
    async fn a_request_init_took_is_answered_as_may_have_written_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let req = ConfigRequest {
            id: "r7".into(),
            ..Default::default()
        };
        let file = dir.path().join("r7.json");
        let init = tokio::spawn(async move {
            while !crate::util::durable::claim(&file).unwrap() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let e = ask_init(dir.path(), &req).await.unwrap_err();
        init.await.unwrap();
        assert!(e.to_string().contains("may have written"), "{e}");
    }

    /// K3-7's last case: every new node.toml was written, the first renamed into place, and the
    /// second's rename failed. The first is put back to its old text, so the 409 still means
    /// "nothing changed" and AzCtl's dropping the new token is right.
    #[test]
    fn k3_7_a_rename_that_fails_after_another_puts_the_old_node_toml_back() {
        use crate::util::durable::{fail_next_rename, rename_fault_waits};
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let first = node_toml(a.path(), "old");
        let second = node_toml(b.path(), "old");
        let before = std::fs::read(&first).unwrap();
        fail_next_rename(&second);
        let req = ConfigRequest {
            id: "r10".into(),
            admin_token_sha256: Some(hash("new")),
            admin_token_set_at: Some(1_700_000_000),
            ..Default::default()
        };
        let r = apply_all(&both(&first, &second), &req);
        assert!(!rename_fault_waits(&second), "the fault never fired");
        let why = r.expect_err("the second rename failed");
        assert!(why.contains("after 1 file(s) were replaced"), "{why}");
        assert!(
            !why.contains("may have written"),
            "the rollback failed: {why}"
        );
        assert_eq!(
            std::fs::read(&first).unwrap(),
            before,
            "the first ESP keeps the new token: AzCtl drops it on the 409"
        );
        assert_eq!(read(&second).admin_token_sha256, Some(hash("old")));
    }

    #[test]
    fn a_vswitch_request_sets_or_removes_the_section_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let v = azlin_proto::node_toml::Vswitch {
            vlan_id: 4000,
            address: "10.42.0.13/24".into(),
            mtu: 1400,
            iface: None,
        };
        let set = ConfigRequest {
            id: "r2".into(),
            vswitch: Some(VswitchChange::Set(v.clone())),
            ..Default::default()
        };
        let text = set.apply(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let after = NodeToml::parse(&text).unwrap();
        assert_eq!(after.vswitch, Some(v));
        assert_eq!(
            after.admin_token_sha256,
            read(&p).admin_token_sha256,
            "the rest stays"
        );
        let off = ConfigRequest {
            id: "r3".into(),
            vswitch: Some(VswitchChange::Remove),
            ..Default::default()
        };
        let back = NodeToml::parse(&off.apply(&text).unwrap()).unwrap();
        assert_eq!(back.vswitch, None);
        // the request as s3d leaves it for init
        let json = serde_json::to_string(&set).unwrap();
        let parsed: ConfigRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, set);
    }

    #[test]
    fn a_firewall_request_sets_enabled_replaces_admin_from_when_given_and_keeps_the_boot_peers() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let provisioned = azlin_proto::node_toml::Firewall {
            enabled: false,
            admin_from: vec!["198.51.100.7/32".into()],
            peers: vec!["203.0.113.11".into()],
        };
        let value = toml::Value::try_from(&provisioned).unwrap();
        let text = set_key(&std::fs::read_to_string(&p).unwrap(), "firewall", value).unwrap();
        let change = |enabled, admin_from| ConfigRequest {
            id: "r4".into(),
            firewall: Some(FirewallChange {
                enabled,
                admin_from,
            }),
            ..Default::default()
        };
        let on = NodeToml::parse(&change(true, None).apply(&text).unwrap()).unwrap();
        assert!(on.firewall.enabled);
        let (fw, was) = (&on.firewall, &provisioned);
        assert_eq!(fw.admin_from, was.admin_from, "none given: kept");
        assert_eq!(fw.peers, was.peers, "the boot peers stay");
        let token = read(&p).admin_token_sha256;
        assert_eq!(on.admin_token_sha256, token, "the rest stays");
        let moved = change(true, Some(vec!["192.0.2.0/24".into()]));
        let after = NodeToml::parse(&moved.apply(&text).unwrap()).unwrap();
        assert_eq!(after.firewall.admin_from, vec!["192.0.2.0/24".to_string()]);
        let off = NodeToml::parse(&change(false, None).apply(&text).unwrap()).unwrap();
        assert!(!off.firewall.enabled);
        // the request as s3d leaves it for init; one without the field changes no [firewall]
        let json = serde_json::to_string(&moved).unwrap();
        assert_eq!(serde_json::from_str::<ConfigRequest>(&json).unwrap(), moved);
        let plain: ConfigRequest = serde_json::from_str(r#"{"id": "r6"}"#).unwrap();
        assert_eq!(plain.firewall, None);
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
            admin_token_set_at: Some(1234),
            master_keys: Some(vec!["g1:AAAA".into()]),
            control_token: None,
            vswitch: None,
            firewall: None,
        };
        let text = req.apply(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let after = NodeToml::parse(&text).unwrap();
        assert_eq!(after.admin_token_sha256, Some(hash("new")));
        assert_eq!(after.admin_token_set_at, Some(1234));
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

    /// A token lives its lifetime from when the node took it; a rotation starts a new life,
    /// written to node.toml with the hash (ENTERPRISE27 B01: the token never expired).
    #[tokio::test]
    async fn a_token_expires_after_its_lifetime_and_a_rotation_starts_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let admin = AdminToken::with_lifetime(
            Some(hash("old")),
            Some(1000),
            100,
            1000,
            Persist::File(p.clone()),
        );
        let allowed = Check::Allowed {
            set_at: 1000,
            expires_at: 1100,
        };
        assert_eq!(admin.check(Some("old"), 1050), allowed);
        assert_eq!(admin.check(Some("old"), 1099), allowed);
        assert_eq!(admin.check(Some("old"), 1100), Check::Expired);
        assert_eq!(admin.check(Some("other"), 1050), Check::Refused);
        assert_eq!(admin.check(None, 1050), Check::Refused);
        assert_eq!(
            admin.check(Some("other"), 5000),
            Check::Refused,
            "not 'expired'"
        );
        admin.rotate_at(&hash("new"), 1200).await.unwrap();
        let renewed = Check::Allowed {
            set_at: 1200,
            expires_at: 1300,
        };
        assert_eq!(admin.check(Some("new"), 1250), renewed);
        assert_eq!(admin.check(Some("old"), 1050), Check::Refused);
        let after = read(&p);
        assert_eq!(after.admin_token_set_at, Some(1200));
        assert_eq!(after.admin_token_sha256, Some(hash("new")));
    }

    /// A node.toml from before lifetimes: the token's life counts from this start, and the start
    /// is written once, so a restart does not begin it again.
    #[tokio::test]
    async fn a_token_without_a_start_gets_this_run_s_written_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        assert_eq!(read(&p).admin_token_set_at, None);
        let admin =
            AdminToken::with_lifetime(Some(hash("old")), None, 100, 500, Persist::File(p.clone()));
        let allowed = Check::Allowed {
            set_at: 500,
            expires_at: 600,
        };
        assert_eq!(admin.check(Some("old"), 510), allowed);
        assert!(admin.stamp().await.unwrap(), "written");
        assert_eq!(read(&p).admin_token_set_at, Some(500));
        assert!(!admin.stamp().await.unwrap(), "once");
        let none = AdminToken::with_lifetime(None, None, 100, 500, Persist::File(p.clone()));
        assert!(!none.stamp().await.unwrap(), "no token, nothing to stamp");
    }

    /// DURABLE27 round 2 (a K4 pattern): the stamp was tried once per start; one whose write
    /// failed left the token's life counted from each start. It is tried again until node.toml
    /// takes it (here: node.toml is not there at first, then appears).
    #[tokio::test]
    async fn round2_a_stamp_that_could_not_be_written_is_tried_again_until_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("node.toml");
        let admin =
            AdminToken::with_lifetime(Some(hash("old")), None, 100, 500, Persist::File(p.clone()));
        assert!(admin.stamp().await.is_err(), "no node.toml to write yet");
        let later = {
            let dir = dir.path().to_path_buf();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                node_toml(&dir, "old")
            })
        };
        let wrote = tokio::time::timeout(
            Duration::from_secs(10),
            admin.stamp_until_written(Duration::from_millis(5)),
        )
        .await
        .expect("the stamp gave up or never ended");
        assert!(wrote);
        assert_eq!(later.await.unwrap(), p);
        assert_eq!(read(&p).admin_token_set_at, Some(500));
        assert!(
            !admin.stamp_until_written(Duration::from_millis(5)).await,
            "once"
        );
    }

    /// An expired token comes back only through the token master: a renewal signed by a
    /// generation the node trusts, for this node and this hash, made just now. A legacy node
    /// (no generation trusted) renews nothing.
    #[tokio::test]
    async fn an_expired_token_is_renewed_only_by_a_fresh_master_signed_renewal_for_this_node() {
        use azlin_proto::admin_token::{renewal_message, Renewal};
        use azlin_proto::master::{evaluate, MasterKey, Pin};
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let admin =
            AdminToken::with_lifetime(Some(hash("old")), Some(0), 100, 0, Persist::File(p.clone()));
        assert_eq!(admin.check(Some("old"), 5000), Check::Expired);
        let master = MasterKey::generate(1);
        let trust = evaluate(&[Pin::parse_anchor(&master.anchor()).unwrap()], &[], &[]);
        let sign = |m: &MasterKey, node: u64, h: &str, at: i64| Renewal {
            at,
            sig: m.sign_row(&renewal_message(node, h, at)),
        };
        let new = hash("new");
        let now = 5000;
        let other_node = sign(&master, 4, &new, now);
        assert!(admin
            .renew(&new, &other_node, 3, &trust, 0, now)
            .await
            .is_err());
        let other_hash = sign(&master, 3, &hash("x"), now);
        assert!(admin
            .renew(&new, &other_hash, 3, &trust, 0, now)
            .await
            .is_err());
        let stale = sign(&master, 3, &new, now - 3600);
        assert!(admin.renew(&new, &stale, 3, &trust, 0, now).await.is_err());
        let stranger = sign(&MasterKey::generate(1), 3, &new, now);
        assert!(admin
            .renew(&new, &stranger, 3, &trust, 0, now)
            .await
            .is_err());
        let legacy = evaluate(&[], &[], &[]);
        let good = sign(&master, 3, &new, now);
        assert!(admin.renew(&new, &good, 3, &legacy, 0, now).await.is_err());
        assert_eq!(
            admin.check(Some("new"), now),
            Check::Refused,
            "nothing changed yet"
        );
        admin.renew(&new, &good, 3, &trust, 0, now).await.unwrap();
        assert!(matches!(
            admin.check(Some("new"), now + 1),
            Check::Allowed { set_at: 5000, .. }
        ));
        assert_eq!(read(&p).admin_token_sha256, Some(new));
    }

    /// TESTREVIEW27 (report 2): a renewal was checked for its freshness (±600 s) and its
    /// signature only, so the same signed renewal sent again within those ten minutes, after a
    /// later rotation, brought the older token back. A renewal signed before the token in effect
    /// was taken is refused now, and the newer token stays.
    #[tokio::test]
    async fn a_renewal_replayed_after_a_rotation_is_refused() {
        use azlin_proto::admin_token::{renewal_message, Renewal};
        use azlin_proto::master::{evaluate, MasterKey, Pin};
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let admin =
            AdminToken::with_lifetime(Some(hash("old")), Some(0), 100, 0, Persist::File(p.clone()));
        let master = MasterKey::generate(1);
        let trust = evaluate(&[Pin::parse_anchor(&master.anchor()).unwrap()], &[], &[]);
        let now = 5000;
        let renewed = hash("renewed");
        let good = Renewal {
            at: now,
            sig: master.sign_row(&renewal_message(3, &renewed, now)),
        };
        admin
            .renew(&renewed, &good, 3, &trust, 0, now)
            .await
            .unwrap();
        admin.rotate_at(&hash("newer"), now + 60).await.unwrap();
        let replay = admin.renew(&renewed, &good, 3, &trust, 0, now + 120).await;
        assert!(
            replay.is_err(),
            "the renewal sent again brought the older token back"
        );
        assert!(matches!(
            admin.check(Some("newer"), now + 121),
            Check::Allowed { .. }
        ));
        assert_eq!(admin.check(Some("renewed"), now + 121), Check::Refused);
        assert_eq!(read(&p).admin_token_sha256, Some(hash("newer")));
        // a renewal signed after the token in effect still renews it
        let fresh = Renewal {
            at: now + 130,
            sig: master.sign_row(&renewal_message(3, &hash("later"), now + 130)),
        };
        admin
            .renew(&hash("later"), &fresh, 3, &trust, 0, now + 130)
            .await
            .unwrap();
        assert!(matches!(
            admin.check(Some("later"), now + 131),
            Check::Allowed { .. }
        ));
    }

    /// TESTREVIEW27 (report 5): the replay check compared the renewal's signed time with the
    /// token's start, which is this node's clock. A signer whose clock ran ahead (up to the 600 s
    /// allowed) signed a renewal later than a rotation that followed it here, and the same
    /// renewal sent again brought the older token back. The renewed token takes effect at its
    /// signed time and every later one after it, so the replay is refused and the newer token
    /// stays.
    #[tokio::test]
    async fn a_renewal_signed_by_a_clock_ahead_and_sent_again_after_a_rotation_is_refused() {
        use azlin_proto::admin_token::{renewal_message, Renewal};
        use azlin_proto::master::{evaluate, MasterKey, Pin};
        let dir = tempfile::tempdir().unwrap();
        let p = node_toml(dir.path(), "old");
        let admin = AdminToken::with_lifetime(
            Some(hash("old")),
            Some(0),
            10_000,
            0,
            Persist::File(p.clone()),
        );
        let master = MasterKey::generate(1);
        let trust = evaluate(&[Pin::parse_anchor(&master.anchor()).unwrap()], &[], &[]);
        let now = 50_000;
        let renewed = hash("renewed");
        // the signer's clock is 300 s ahead of this node's
        let ahead = Renewal {
            at: now + 300,
            sig: master.sign_row(&renewal_message(3, &renewed, now + 300)),
        };
        admin
            .renew(&renewed, &ahead, 3, &trust, 0, now)
            .await
            .unwrap();
        admin.rotate_at(&hash("newer"), now + 60).await.unwrap();
        let replay = admin.renew(&renewed, &ahead, 3, &trust, 0, now + 120).await;
        assert!(
            replay.is_err(),
            "the renewal signed ahead and sent again brought the older token back"
        );
        assert!(matches!(
            admin.check(Some("newer"), now + 121),
            Check::Allowed { .. }
        ));
        assert_eq!(admin.check(Some("renewed"), now + 121), Check::Refused);
        assert_eq!(read(&p).admin_token_sha256, Some(hash("newer")));
    }

    #[test]
    fn a_node_without_an_admin_token_refuses_every_admin_request() {
        let admin = AdminToken::new(None, Persist::Nowhere("fw_cfg".into()));
        assert!(!admin.configured());
        assert!(!admin.allows(None), "no bearer");
        assert!(!admin.allows(Some("")), "an empty one");
        assert!(!admin.allows(Some("anything")));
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
        let targets = both(&node_toml(&esp, "old"), &node_toml(&run, "old"));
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
        for t in targets.all() {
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
                if answer_requests(
                    &dir2,
                    &Files::default(),
                    Some("node.toml came from QEMU's fw_cfg"),
                ) > 0
                {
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

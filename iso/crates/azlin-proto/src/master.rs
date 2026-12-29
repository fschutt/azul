//! Token-master generations (§4.9 "Generations", X25): rotating the token master in seconds without
//! letting a Turso writer plant secrets.
//!
//! - A [`MasterKey`] has a generation `g`; generation 0 is the master from before generations, whose
//!   epoch words, key IDs, session tokens and rows are byte for byte what they were.
//! - Each master derives an Ed25519 key ([`MasterKey::signing_key`]). Every `block_secrets` row and
//!   every `access_keys` row carries its signature; only the masters' holders (`ctl`, the token server)
//!   can make one, the nodes only verify.
//! - `master_generations` holds one [`GenerationRow`] per generation: its public key and the vouch of
//!   the previous generation (a signature over the new generation's number, key, voucher and
//!   activation time).
//! - A node trusts its anchors (node.toml `master_keys`), else what it pinned (trust on first use, once),
//!   and then every newer generation vouched for by the **newest** trusted one ([`evaluate`]). It accepts
//!   a superseded generation for [`DEFAULT_OVERLAP_SECS`] after the next one's activation, then drops it.
//!
//! Everything here is pure (no clock, no I/O): the node, `ctl` and the token server pass the time in.

use serde::{Deserialize, Serialize};

use crate::creds::{self, Credentials, Principal};
use crate::keys::ed;
use crate::secret::Secret;
use crate::{b64, b64_decode, hex, sha256};

/// How long a superseded generation keeps working: the longest credential (12 h: temporary
/// credentials, access-link credentials and the nodes' own; a presigned URL ends with its credential)
/// plus an hour for clocks and the token server's switch.
pub const DEFAULT_OVERLAP_SECS: crate::units::Secs =
    crate::units::Secs::new(creds::TEMP_LIFETIME_SECS.get() + 3600);

/// The prefix of a generation in the entry and anchor formats (`g3:...`).
const GEN_TAG: char = 'g';

/// A token master and its generation. Never printed: `Debug` shows the generation, the key is a
/// [`Secret`] (ARCH27 RF10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterKey {
    pub gen: u32,
    pub key: Secret<[u8; 32]>,
}

impl MasterKey {
    pub fn new(gen: u32, key: [u8; 32]) -> MasterKey {
        MasterKey {
            gen,
            key: key.into(),
        }
    }

    /// A fresh random master of generation `gen`.
    pub fn generate(gen: u32) -> MasterKey {
        let mut key = Secret::new([0u8; 32]);
        crate::random_bytes(key.expose_mut());
        MasterKey { gen, key }
    }

    /// One entry: `g<N>:<base64>`, or a bare base64 key (generation 0: the format from before).
    pub fn parse(s: &str) -> Result<MasterKey, String> {
        let s = s.trim();
        let (gen, value) = match split_gen(s) {
            Some(x) => x,
            // base64 has no ':', so a ':' means a malformed entry
            None if s.contains(':') => return Err("a master entry is g<N>:<base64>".into()),
            None => (0, s),
        };
        if gen > creds::MAX_GEN {
            return Err(format!("generation {gen} is past {}", creds::MAX_GEN));
        }
        let key = bytes32(value).ok_or("a master is 32 bytes of base64")?;
        Ok(MasterKey {
            gen,
            key: key.into(),
        })
    }

    /// Entries separated by commas or white space, newest generation first; no two of one generation.
    pub fn parse_list(s: &str) -> Result<Vec<MasterKey>, String> {
        let mut keys: Vec<MasterKey> = Vec::new();
        let parts = s.split(|c: char| c == ',' || c.is_whitespace());
        for part in parts.filter(|p| !p.is_empty()) {
            let k = MasterKey::parse(part)?;
            if keys.iter().any(|x| x.gen == k.gen) {
                return Err(format!("two masters of generation {}", k.gen));
            }
            keys.push(k);
        }
        if keys.is_empty() {
            return Err("no token master".into());
        }
        keys.sort_by_key(|k| std::cmp::Reverse(k.gen));
        Ok(keys)
    }

    /// `g<N>:<base64>`.
    pub fn entry(&self) -> String {
        format!("{GEN_TAG}{}:{}", self.gen, b64(self.key.expose()))
    }

    /// The entries of `keys`, newest first, comma-separated (what the token server's secret holds).
    pub fn list_string(keys: &[MasterKey]) -> String {
        let mut sorted: Vec<&MasterKey> = keys.iter().collect();
        sorted.sort_by_key(|k| std::cmp::Reverse(k.gen));
        let entries: Vec<String> = sorted.iter().map(|k| k.entry()).collect();
        entries.join(",")
    }

    /// The generation's Ed25519 key: `blake3::derive_key("azlin token master signing v1", master)`.
    pub fn signing_key(&self) -> ed25519_dalek::SigningKey {
        let seed = blake3::derive_key("azlin token master signing v1", self.key.expose());
        ed25519_dalek::SigningKey::from_bytes(&seed)
    }

    /// The public half of [`MasterKey::signing_key`], base64 (`master_generations.pubkey`).
    pub fn public_b64(&self) -> String {
        b64(self.signing_key().verifying_key().as_bytes())
    }

    /// The anchor of this generation for node.toml's `master_keys`: `g<N>:<base64 public key>`.
    pub fn anchor(&self) -> String {
        format!("{GEN_TAG}{}:{}", self.gen, self.public_b64())
    }

    /// The epoch word of `epoch` in this generation.
    pub fn word(&self, epoch: u32) -> u32 {
        creds::epoch_word(epoch, self.gen)
    }

    /// The block secret of `(block, epoch)` in this generation: X3's derivation, keyed by the word.
    pub fn block_secret(&self, block_id: u32, epoch: u32) -> [u8; 32] {
        creds::derive_block_secret(self.key.expose(), block_id, self.word(epoch))
    }

    /// Credentials for `principal` in this generation (its word carries the generation).
    pub fn issue(&self, principal: Principal) -> Credentials {
        let p = principal.with_gen(self.gen);
        let secret = creds::derive_block_secret(self.key.expose(), p.block_id, p.epoch);
        creds::issue(&secret, &p)
    }

    /// The signature of a `block_secrets` row (see [`block_secret_message`]).
    pub fn sign_block_secret(
        &self,
        block_id: u32,
        word: u32,
        not_before: i64,
        not_after: i64,
        secret: &[u8; 32],
    ) -> String {
        let msg = block_secret_message(block_id, word, not_before, not_after, secret);
        ed::sign_b64(&self.signing_key(), &msg)
    }

    /// The signature of an `access_keys` row (see [`access_key_message`]).
    pub fn sign_access_key(&self, row: &AccessKeyFields<'_>) -> String {
        ed::sign_b64(&self.signing_key(), &access_key_message(row))
    }

    /// The signature of a signed row's message ([`crate::rowsig`], AZLINSEC17 fix 5).
    pub fn sign_row(&self, msg: &[u8]) -> String {
        ed::sign_b64(&self.signing_key(), msg)
    }
}

/// One `block_secrets` row (§4.9), built in one place for `azctl` and the token server's upkeep
/// (RCONTROL17 RC22): `master`'s secret of `(block, epoch)` sealed to the block's box key, valid
/// from [`creds::EPOCH_LEAD_SECS`] before the epoch to [`creds::EPOCH_SECS`] after it (the
/// previous epoch stays accepted), signed by the generation. The box key must come from a row a
/// master signed or the keychain (RC1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSecretRow {
    pub block_id: u32,
    /// The epoch word (epoch and generation).
    pub word: u32,
    pub sealed: String,
    pub not_before: i64,
    pub not_after: i64,
    pub sig: String,
}

impl BlockSecretRow {
    pub fn new(
        master: &MasterKey,
        block_id: u32,
        box_pubkey: &str,
        epoch: u32,
    ) -> Result<BlockSecretRow, crate::keys::KeyError> {
        let (start, end) = creds::epoch_window(epoch);
        let (not_before, not_after) = (
            start - creds::EPOCH_LEAD_SECS.to_i64(),
            end + creds::EPOCH_SECS.to_i64(),
        );
        let word = master.word(epoch);
        let secret = master.block_secret(block_id, epoch);
        let sealed = crate::keys::seal_to_b64(box_pubkey, &secret)?;
        let sig = master.sign_block_secret(block_id, word, not_before, not_after, &secret);
        Ok(BlockSecretRow {
            block_id,
            word,
            sealed,
            not_before,
            not_after,
            sig,
        })
    }

    /// The values of `(block_id, epoch, sealed, not_before, not_after, sig)`, in that order.
    pub fn args(&self) -> Vec<crate::hrana::Value> {
        crate::args![
            self.block_id,
            self.word,
            self.sealed.as_str(),
            self.not_before,
            self.not_after,
            self.sig.as_str()
        ]
    }
}

/// A long-lived key's row as it is signed: everything but `revoked_at`.
#[derive(Debug, Clone, Copy)]
pub struct AccessKeyFields<'a> {
    pub id: &'a str,
    pub bucket: &'a str,
    /// The right and its folder, as [`crate::creds::KeyRights::text`] writes them.
    pub perms: &'a str,
    pub created_at: i64,
    pub expires_at: i64,
    /// The sealed secret as stored (base64); the signature covers its SHA-256.
    pub secret_sealed: &'a str,
}

/// A string with its length in front, so no two field lists sign the same bytes.
fn push_str(m: &mut Vec<u8>, s: &str) {
    m.extend_from_slice(&(s.len() as u32).to_be_bytes());
    m.extend_from_slice(s.as_bytes());
}

/// What a `block_secrets` row's signature covers: block, word, validity window, SHA-256 of the secret.
pub fn block_secret_message(
    block_id: u32,
    word: u32,
    not_before: i64,
    not_after: i64,
    secret: &[u8; 32],
) -> Vec<u8> {
    let mut m = b"azlin-block-secret-row-v1".to_vec();
    m.extend_from_slice(&block_id.to_be_bytes());
    m.extend_from_slice(&word.to_be_bytes());
    m.extend_from_slice(&not_before.to_be_bytes());
    m.extend_from_slice(&not_after.to_be_bytes());
    m.extend_from_slice(&sha256(secret));
    m
}

/// What an `access_keys` row's signature covers. A right that is not `rw` or `ro` is signed under a
/// domain of its own: a node from before such rights reads a word it does not know as `ro`, which for
/// a key that may only add would open every backup to who steals it. That node checks the signature
/// over the first domain, finds none, and refuses the key.
pub fn access_key_message(row: &AccessKeyFields<'_>) -> Vec<u8> {
    let domain: &[u8] = if crate::creds::KeyRights::plain(row.perms) {
        b"azlin-access-key-row-v1"
    } else {
        b"azlin-access-key-row-v2"
    };
    let mut m = domain.to_vec();
    push_str(&mut m, row.id);
    push_str(&mut m, row.bucket);
    push_str(&mut m, row.perms);
    m.extend_from_slice(&row.created_at.to_be_bytes());
    m.extend_from_slice(&row.expires_at.to_be_bytes());
    m.extend_from_slice(&sha256(row.secret_sealed.as_bytes()));
    m
}

/// What the operator signs when it hands a node a Turso token over the admin API (M10,
/// `azctl node token give`): the node and SHA-256 of the token. The node takes it only with the
/// signature of a token-master generation it trusts.
pub fn control_token_message(node_id: i64, token: &str) -> Vec<u8> {
    let mut m = b"azlin-control-token-v1".to_vec();
    m.extend_from_slice(&node_id.to_be_bytes());
    m.extend_from_slice(&sha256(token.as_bytes()));
    m
}

/// The vouch domain of the token-master generations. Another chain of keys (the operator's map
/// keys) signs its vouches under its own domain, so a vouch of one chain never counts in the other.
pub const MASTER_VOUCH: &[u8] = b"azlin-master-vouch-v1";

/// What a vouch covers: the new generation, its public key, the voucher, the activation time.
pub fn vouch_message(gen: u32, pubkey_b64: &str, vouched_by: u32, activated_at: i64) -> Vec<u8> {
    vouch_message_in(MASTER_VOUCH, gen, pubkey_b64, vouched_by, activated_at)
}

/// [`vouch_message`] under the vouch domain `domain`.
pub fn vouch_message_in(
    domain: &[u8],
    gen: u32,
    pubkey_b64: &str,
    vouched_by: u32,
    activated_at: i64,
) -> Vec<u8> {
    let mut m = domain.to_vec();
    m.extend_from_slice(&gen.to_be_bytes());
    push_str(&mut m, pubkey_b64.trim());
    m.extend_from_slice(&vouched_by.to_be_bytes());
    m.extend_from_slice(&activated_at.to_be_bytes());
    m
}

/// The first 8 hex characters of SHA-256 of a public key (`secrets status`' `key_id`).
pub fn key_id(pubkey_b64: &str) -> String {
    let raw = match b64_decode(pubkey_b64.trim()) {
        Some(raw) => raw,
        None => pubkey_b64.as_bytes().to_vec(),
    };
    hex(&sha256(&raw))[..8].to_string()
}

/// The table `master_generations` names none of the token masters this program holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emptied;

impl std::fmt::Display for Emptied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the table master_generations names none of the token masters this program holds",
        )
    }
}

/// Whether the control database names one of the masters in `held`. azctl writes a master's row there
/// before it signs the first row with it, and only adds rows. azctl and the token server both ask this before they look at a signature.
///
/// Example of what it is for: the token server once took an empty table for a database from before
/// the signatures, where every row counts. Whoever could write the database deleted the rows of the
/// table, and from then on each server that he added got a token.
///
/// # Errors
/// None of `held` is listed: somebody emptied the table or put other keys there, or this is another
/// database. A program that holds no master has nothing to compare, and its rows are checked by no key.
pub fn published(held: &[MasterKey], rows: &[GenerationRow]) -> Result<(), Emptied> {
    let listed = |m: &MasterKey| {
        rows.iter()
            .any(|r| r.gen == m.gen && r.pubkey == m.public_b64())
    };
    if held.is_empty() || held.iter().any(listed) {
        Ok(())
    } else {
        Err(Emptied)
    }
}

/// One row of `master_generations`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationRow {
    pub gen: u32,
    pub pubkey: String,
    #[serde(default)]
    pub vouched_by: Option<u32>,
    #[serde(default)]
    pub vouch: Option<String>,
    pub activated_at: i64,
}

impl GenerationRow {
    /// The root: the first generation `ctl` publishes, vouched for by nobody.
    pub fn root(master: &MasterKey, activated_at: i64) -> GenerationRow {
        GenerationRow {
            gen: master.gen,
            pubkey: master.public_b64(),
            vouched_by: None,
            vouch: None,
            activated_at,
        }
    }

    /// `next`'s row, vouched for by `prev` (the previous generation).
    pub fn vouched(prev: &MasterKey, next: &MasterKey, activated_at: i64) -> GenerationRow {
        let pubkey = next.public_b64();
        let msg = vouch_message(next.gen, &pubkey, prev.gen, activated_at);
        GenerationRow {
            gen: next.gen,
            vouch: Some(ed::sign_b64(&prev.signing_key(), &msg)),
            pubkey,
            vouched_by: Some(prev.gen),
            activated_at,
        }
    }

    /// Whether the vouch verifies under the voucher's public key (false for a root).
    pub fn vouch_verifies(&self, voucher_pubkey_b64: &str) -> bool {
        self.vouch_verifies_in(MASTER_VOUCH, voucher_pubkey_b64)
    }

    /// [`GenerationRow::vouch_verifies`] under the vouch domain `domain`.
    pub fn vouch_verifies_in(&self, domain: &[u8], voucher_pubkey_b64: &str) -> bool {
        let (Some(by), Some(sig)) = (self.vouched_by, self.vouch.as_deref()) else {
            return false;
        };
        let msg = vouch_message_in(domain, self.gen, &self.pubkey, by, self.activated_at);
        ed::verify_b64(voucher_pubkey_b64, &msg, sig).is_ok()
    }
}

/// A trusted generation: its public key and when it was activated (0 for an anchor).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pin {
    pub gen: u32,
    pub pubkey: String,
    #[serde(default)]
    pub activated_at: i64,
}

impl Pin {
    /// An anchor of node.toml's `master_keys`: `g<N>:<base64 public key>`.
    pub fn parse_anchor(s: &str) -> Result<Pin, String> {
        let parsed = split_gen(s.trim());
        let (gen, key) = parsed.ok_or("an anchor is g<N>:<base64 public key>")?;
        let raw = bytes32(key).ok_or("an anchor's key is not 32 bytes")?;
        ed::verifying_key_from_b64(key).map_err(|e| format!("anchor g{gen}: {e}"))?;
        Ok(Pin {
            gen,
            pubkey: b64(&raw),
            activated_at: 0,
        })
    }

    /// `g<N>:<base64 public key>`.
    pub fn anchor(&self) -> String {
        format!("{GEN_TAG}{}:{}", self.gen, self.pubkey)
    }
}

/// Where a node's trust starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustMode {
    /// No generation known at all (a database from before): unsigned rows are accepted as before.
    Legacy,
    /// Nothing anchored or pinned yet: the oldest generation seen now is trusted (and pinned).
    Tofu,
    /// The node's pinned file.
    Pinned,
    /// node.toml's `master_keys`.
    Anchored,
    /// No anchor, no pin, and trust on first use is not allowed (a release build, AZLINSEC17 fix
    /// 6): no generation is trusted, so no signed row counts, until `POST /admin/master-keys`.
    Unanchored,
}

/// A generation a node does not trust, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub gen: u32,
    pub why: String,
}

/// What a node trusts: the outcome of [`evaluate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trust {
    pub mode: TrustMode,
    /// Oldest first.
    pub trusted: Vec<Pin>,
    pub refused: Vec<Refusal>,
}

/// The row trust on first use takes: the oldest root, else the oldest row.
fn tofu_root<'a>(sorted: &[&'a GenerationRow]) -> Option<&'a GenerationRow> {
    let root = sorted.iter().find(|r| r.vouched_by.is_none());
    root.or_else(|| sorted.first()).copied()
}

/// [`evaluate`] where trust on first use may be refused (`allow_tofu` false: a release build,
/// AZLINSEC17 fix 6): a node with neither anchors nor pins then trusts nothing
/// ([`TrustMode::Unanchored`]), whether or not Turso lists generations, instead of taking the
/// oldest it sees or every unsigned row.
pub fn evaluate_with(
    anchors: &[Pin],
    pins: &[Pin],
    rows: &[GenerationRow],
    allow_tofu: bool,
) -> Trust {
    evaluate_with_in(MASTER_VOUCH, anchors, pins, rows, allow_tofu)
}

/// [`evaluate_with`] for a chain whose vouches are signed under `domain`.
pub fn evaluate_with_in(
    domain: &[u8],
    anchors: &[Pin],
    pins: &[Pin],
    rows: &[GenerationRow],
    allow_tofu: bool,
) -> Trust {
    if !allow_tofu && anchors.is_empty() && pins.is_empty() {
        return Trust {
            mode: TrustMode::Unanchored,
            trusted: Vec::new(),
            refused: Vec::new(),
        };
    }
    evaluate_in(domain, anchors, pins, rows)
}

/// Which generations to trust: the `anchors` (node.toml), else the `pins` (the pinned file), else the
/// oldest row (trust on first use), then every newer row vouched for by the newest trusted generation,
/// in order. Rows that conflict with a trusted key, or whose vouch is wrong or not by the newest
/// trusted generation, are refused.
pub fn evaluate(anchors: &[Pin], pins: &[Pin], rows: &[GenerationRow]) -> Trust {
    evaluate_in(MASTER_VOUCH, anchors, pins, rows)
}

/// [`evaluate`] for a chain whose vouches are signed under `domain`.
pub fn evaluate_in(domain: &[u8], anchors: &[Pin], pins: &[Pin], rows: &[GenerationRow]) -> Trust {
    let mut sorted: Vec<&GenerationRow> = rows.iter().collect();
    sorted.sort_by_key(|r| r.gen);
    let (mode, roots) = if !anchors.is_empty() {
        (TrustMode::Anchored, anchors.to_vec())
    } else if !pins.is_empty() {
        (TrustMode::Pinned, pins.to_vec())
    } else if let Some(root) = tofu_root(&sorted) {
        let pin = Pin {
            gen: root.gen,
            pubkey: root.pubkey.clone(),
            activated_at: root.activated_at,
        };
        (TrustMode::Tofu, vec![pin])
    } else {
        return Trust {
            mode: TrustMode::Legacy,
            trusted: Vec::new(),
            refused: Vec::new(),
        };
    };
    let mut trusted: Vec<Pin> = Vec::new();
    for p in roots {
        if !trusted.iter().any(|t| t.gen == p.gen) {
            trusted.push(p);
        }
    }
    trusted.sort_by_key(|p| p.gen);
    let mut refused = Vec::new();
    for row in sorted {
        if let Some(p) = trusted.iter().find(|p| p.gen == row.gen) {
            if p.pubkey != row.pubkey {
                let why = "its key differs from the trusted one".to_string();
                refused.push(Refusal { gen: row.gen, why });
            }
            continue;
        }
        let Some(newest) = trusted.last().cloned() else {
            break;
        };
        if row.gen < newest.gen {
            // older than where the chain starts (an anchor at a later generation): not part of it
            continue;
        }
        let why = match row.vouched_by {
            Some(by) if by == newest.gen => {
                if row.vouch_verifies_in(domain, &newest.pubkey) {
                    trusted.push(Pin {
                        gen: row.gen,
                        pubkey: row.pubkey.clone(),
                        activated_at: row.activated_at,
                    });
                    continue;
                }
                format!("its vouch by generation {by} does not verify")
            }
            Some(by) => format!(
                "vouched for by generation {by}, not by the newest trusted one ({})",
                newest.gen
            ),
            None => "a second root: nothing vouches for it".to_string(),
        };
        refused.push(Refusal { gen: row.gen, why });
    }
    Trust {
        mode,
        trusted,
        refused,
    }
}

impl Trust {
    /// Nothing known: every row is accepted as before generations.
    pub fn is_legacy(&self) -> bool {
        self.mode == TrustMode::Legacy
    }

    pub fn pin(&self, gen: u32) -> Option<&Pin> {
        self.trusted.iter().find(|p| p.gen == gen)
    }

    /// The rows of `rows` this trust took (RCONTROL17 RC4): for each generation trusted through a
    /// vouch, the row it was trusted by (its key, its activation, a vouch that verifies under the
    /// voucher's trusted key). What a node remembers for [`merge_remembered`]; the anchors are
    /// node.toml's and need no row.
    pub fn rows_to_remember(&self, rows: &[GenerationRow]) -> Vec<GenerationRow> {
        self.rows_to_remember_in(MASTER_VOUCH, rows)
    }

    /// [`Trust::rows_to_remember`] for a chain whose vouches are signed under `domain`.
    pub fn rows_to_remember_in(&self, domain: &[u8], rows: &[GenerationRow]) -> Vec<GenerationRow> {
        let mut out: Vec<GenerationRow> = Vec::new();
        for p in &self.trusted {
            let took = rows.iter().find(|r| {
                let voucher = r.vouched_by.and_then(|by| self.pin(by));
                r.gen == p.gen
                    && r.pubkey == p.pubkey
                    && r.activated_at == p.activated_at
                    && voucher.is_some_and(|v| r.vouch_verifies_in(domain, &v.pubkey))
            });
            if let Some(r) = took {
                out.push(r.clone());
            }
        }
        out.sort_by_key(|r| r.gen);
        out
    }

    /// The newest trusted generation.
    pub fn newest(&self) -> Option<u32> {
        self.trusted.iter().map(|p| p.gen).max()
    }

    /// When `gen` stops being accepted: the next trusted generation's activation plus `overlap`;
    /// `None` while it is the newest.
    pub fn retires_at(&self, gen: u32, overlap: i64) -> Option<i64> {
        let next = self.trusted.iter().filter(|p| p.gen > gen);
        let activated = next.map(|p| p.activated_at).min()?;
        Some(activated.saturating_add(overlap.max(0)))
    }

    /// `gen` is trusted and not retired at `now`: the clock decides, so a reader whose clock is behind the
    /// retirement takes the generation's rows again. Where the signed things form a chain that carries its own
    /// order - the cluster map's epochs - the order decides as well and no clock brings a retired generation
    /// back ([`crate::placement::sign::accept_over`], X-DELTA-EDGE-10).
    pub fn accepts(&self, gen: u32, now: i64, overlap: i64) -> bool {
        self.pin(gen).is_some() && self.retires_at(gen, overlap).is_none_or(|end| now < end)
    }

    /// A `block_secrets` row with the secret unsealed: signed by its generation's key, the generation
    /// trusted and not retired. Legacy trust takes every row.
    #[allow(clippy::too_many_arguments)]
    pub fn check_block_secret(
        &self,
        block_id: u32,
        word: u32,
        not_before: i64,
        not_after: i64,
        secret: &[u8; 32],
        sig: Option<&str>,
        now: i64,
        overlap: i64,
    ) -> Result<(), String> {
        if self.is_legacy() {
            return Ok(());
        }
        let gen = creds::word_gen(word);
        let pin = self
            .pin(gen)
            .ok_or_else(|| format!("generation {gen} is not trusted"))?;
        let sig = sig.ok_or("the row is not signed")?;
        let msg = block_secret_message(block_id, word, not_before, not_after, secret);
        ed::verify_b64(&pin.pubkey, &msg, sig)
            .map_err(|_| format!("the signature does not verify under generation {gen}"))?;
        if !self.accepts(gen, now, overlap) {
            return Err(format!("generation {gen} is retired"));
        }
        Ok(())
    }

    /// A signed row ([`crate::rowsig`]): signed by a trusted generation that is not retired. Legacy
    /// trust takes every row.
    pub fn check_row(
        &self,
        msg: &[u8],
        sig: Option<&str>,
        now: i64,
        overlap: i64,
    ) -> Result<(), String> {
        if self.is_legacy() {
            return Ok(());
        }
        let sig = sig.ok_or("the row is not signed")?;
        let mut retired = false;
        for p in &self.trusted {
            if ed::verify_b64(&p.pubkey, msg, sig).is_ok() {
                if self.accepts(p.gen, now, overlap) {
                    return Ok(());
                }
                retired = true;
            }
        }
        Err(if retired {
            "signed by a retired generation".to_string()
        } else {
            "no trusted generation signed it".to_string()
        })
    }

    /// An `access_keys` row: signed by a trusted generation that is not retired. Legacy trust takes
    /// every row.
    pub fn check_access_key(
        &self,
        row: &AccessKeyFields<'_>,
        sig: Option<&str>,
        now: i64,
        overlap: i64,
    ) -> Result<(), String> {
        if self.is_legacy() {
            return Ok(());
        }
        let sig = sig.ok_or("the key is not signed")?;
        let msg = access_key_message(row);
        let mut retired = false;
        for p in &self.trusted {
            if ed::verify_b64(&p.pubkey, &msg, sig).is_ok() {
                if self.accepts(p.gen, now, overlap) {
                    return Ok(());
                }
                retired = true;
            }
        }
        Err(if retired {
            "signed by a retired generation".to_string()
        } else {
            "no trusted generation signed it".to_string()
        })
    }
}

/// The generation rows a node evaluates (RCONTROL17 RC4): Turso's `rows` plus every row it
/// trusted before (`remembered`, persisted next to its control cache), so deleting a newer
/// generation's row from Turso cannot bring back an older, retired (perhaps leaked) one. For a
/// generation in both, the remembered row wins; [`evaluate`] still checks the whole chain from
/// the anchors, so a remembered row trusts nothing a new anchor does not vouch for.
pub fn merge_remembered(
    remembered: &[GenerationRow],
    rows: &[GenerationRow],
) -> Vec<GenerationRow> {
    let mut out: Vec<GenerationRow> = remembered.to_vec();
    for r in rows {
        if !out.iter().any(|m| m.gen == r.gen) {
            out.push(r.clone());
        }
    }
    out.sort_by_key(|r| r.gen);
    out
}

/// `g<N>:<rest>` -> `(N, rest)`; `None` without the prefix.
fn split_gen(s: &str) -> Option<(u32, &str)> {
    let rest = s.strip_prefix(GEN_TAG)?;
    let (n, value) = rest.split_once(':')?;
    Some((n.parse().ok()?, value))
}

fn bytes32(s: &str) -> Option<[u8; 32]> {
    crate::keys::bytes32(s).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creds::{new_principal, parse_access_key_id, word_epoch, word_gen, Perms};

    const T0: i64 = 1_759_900_000;
    const HOUR: i64 = 3600;
    const OV: i64 = DEFAULT_OVERLAP_SECS.to_i64();

    fn master(gen: u32, fill: u8) -> MasterKey {
        MasterKey::new(gen, [fill; 32])
    }

    fn pin_of(m: &MasterKey, activated_at: i64) -> Pin {
        Pin {
            gen: m.gen,
            pubkey: m.public_b64(),
            activated_at,
        }
    }

    fn gens(t: &Trust) -> Vec<u32> {
        t.trusted.iter().map(|p| p.gen).collect()
    }

    fn refused(t: &Trust) -> Vec<u32> {
        t.refused.iter().map(|r| r.gen).collect()
    }

    /// Generation 0 (root at T0) and 1 (vouched by 0, activated an hour later).
    fn chain() -> (MasterKey, MasterKey, Vec<GenerationRow>) {
        let (m0, m1) = (master(0, 1), master(1, 2));
        let rows = vec![
            GenerationRow::root(&m0, T0),
            GenerationRow::vouched(&m0, &m1, T0 + HOUR),
        ];
        (m0, m1, rows)
    }

    #[test]
    fn an_entry_names_its_generation_and_a_bare_key_is_generation_zero() {
        let m = master(3, 7);
        assert!(m.entry().starts_with("g3:"), "{}", m.entry());
        assert_eq!(MasterKey::parse(&m.entry()).unwrap(), m);
        let bare = b64(&[9u8; 32]);
        assert_eq!(MasterKey::parse(&bare).unwrap(), master(0, 9));
        let both = format!("{}, {}", master(0, 1).entry(), master(1, 2).entry());
        let list = MasterKey::parse_list(&both).unwrap();
        let order: Vec<u32> = list.iter().map(|k| k.gen).collect();
        assert_eq!(order, vec![1, 0], "newest first");
        let again = MasterKey::list_string(&list);
        assert_eq!(MasterKey::parse_list(&again).unwrap(), list);
        assert!(MasterKey::parse("g1:c2hvcnQ=").is_err(), "not 32 bytes");
        assert!(MasterKey::parse("gx:AAAA").is_err());
        let twice = format!("{},{}", master(1, 1).entry(), master(1, 2).entry());
        assert!(MasterKey::parse_list(&twice).is_err(), "one per generation");
        let shown = format!("{m:?}");
        assert!(
            !shown.contains(&b64(m.key.expose())),
            "Debug never shows the key"
        );
        assert!(!shown.contains("7, 7, 7"), "nor its bytes: {shown}");
    }

    #[test]
    fn generation_zero_keeps_the_derivation_from_before_and_a_new_one_derives_its_own() {
        let m0 = master(0, 5);
        assert_eq!(m0.word(9), 9);
        let before = creds::derive_block_secret(m0.key.expose(), 1, 9);
        assert_eq!(m0.block_secret(1, 9), before);
        let m1 = MasterKey::new(1, *m0.key.expose());
        assert_eq!(word_gen(m1.word(9)), 1);
        assert_eq!(word_epoch(m1.word(9)), 9);
        assert_ne!(m1.block_secret(1, 9), before, "the word keys it");
        assert_ne!(master(1, 6).public_b64(), master(1, 5).public_b64());
        let anchor = Pin::parse_anchor(&m1.anchor()).unwrap();
        assert_eq!(anchor, pin_of(&m1, 0));
        assert!(Pin::parse_anchor("g1:short").is_err());
        assert_eq!(key_id(&m1.public_b64()).len(), 8);
    }

    #[test]
    fn credentials_are_minted_in_the_masters_generation_and_verify_only_there() {
        let (m0, m1) = (master(0, 1), master(1, 2));
        let p = new_principal(4, T0, "d_x", "d-x", Perms::Rw, None, None);
        let c1 = m1.issue(p.clone());
        let (block, word, _) = parse_access_key_id(&c1.access_key_id).unwrap();
        assert_eq!((block, word_gen(word)), (4, 1));
        let (akid, token) = (&c1.access_key_id, c1.session_token.expose());
        let s1 = m1.block_secret(4, word_epoch(word));
        assert!(creds::verify(&s1, akid, token, T0 + 1).is_ok());
        let s0 = m0.block_secret(4, word_epoch(word));
        assert!(creds::verify(&s0, akid, token, T0 + 1).is_err());
        let c0 = m0.issue(p);
        let (_, word0, _) = parse_access_key_id(&c0.access_key_id).unwrap();
        assert_eq!(word0, creds::epoch_of(T0), "generation 0: the epoch");
    }

    #[test]
    fn a_vouch_by_the_old_generation_verifies_and_a_forged_or_altered_one_does_not() {
        let (m0, m1) = (master(0, 1), master(1, 2));
        let key0 = m0.public_b64();
        let row = GenerationRow::vouched(&m0, &m1, T0);
        assert_eq!((row.gen, row.vouched_by), (1, Some(0)));
        assert_eq!(row.pubkey, m1.public_b64());
        assert!(row.vouch_verifies(&key0));
        assert!(!row.vouch_verifies(&m1.public_b64()), "not its own key");
        // a Turso writer without the master signs with a key of its own
        let forged = GenerationRow::vouched(&master(0, 66), &m1, T0);
        assert!(!forged.vouch_verifies(&key0));
        let mut later = row.clone();
        later.activated_at += 1;
        assert!(!later.vouch_verifies(&key0), "the activation is signed");
        let mut swapped = row.clone();
        swapped.pubkey = master(1, 77).public_b64();
        assert!(!swapped.vouch_verifies(&key0), "the key is signed");
        let mut renumbered = row;
        renumbered.gen = 2;
        assert!(!renumbered.vouch_verifies(&key0), "the number is signed");
        let root = GenerationRow::root(&m0, T0);
        assert!(!root.vouch_verifies(&key0), "a root has no vouch");
    }

    #[test]
    fn a_node_follows_the_chain_from_its_anchor_and_refuses_what_is_not_vouched_for() {
        let (m0, m1, mut rows) = chain();
        let m2 = master(2, 3);
        rows.push(GenerationRow::vouched(&m1, &m2, T0 + 2 * HOUR));
        let t = evaluate(&[pin_of(&m0, 0)], &[], &rows);
        assert_eq!(t.mode, TrustMode::Anchored);
        assert_eq!(gens(&t), vec![0, 1, 2]);
        assert_eq!(t.newest(), Some(2));
        let vouched_at = t.pin(1).map(|p| p.activated_at);
        assert_eq!(vouched_at, Some(T0 + HOUR), "the vouched time");
        assert!(t.refused.is_empty(), "{:?}", t.refused);

        // a generation made by someone without the master
        let forged = vec![
            GenerationRow::root(&m0, T0),
            GenerationRow::vouched(&master(0, 66), &master(1, 67), T0 + HOUR),
        ];
        let t = evaluate(&[pin_of(&m0, 0)], &[], &forged);
        assert_eq!((gens(&t), refused(&t)), (vec![0], vec![1]));

        // an old master, rotated away, cannot start a branch
        let (_, _, mut branch) = chain();
        branch.push(GenerationRow::vouched(&m0, &master(2, 99), T0 + 2 * HOUR));
        let t = evaluate(&[pin_of(&m0, 0)], &[], &branch);
        assert_eq!((gens(&t), refused(&t)), (vec![0, 1], vec![2]));

        // a swapped key for a trusted generation
        let swapped = vec![GenerationRow::root(&master(0, 42), T0)];
        let t = evaluate(&[pin_of(&m0, 0)], &[], &swapped);
        assert_eq!(t.trusted, vec![pin_of(&m0, 0)]);
        assert_eq!(refused(&t), vec![0]);

        // an anchor at a later generation starts there
        let t = evaluate(&[pin_of(&m1, 0)], &[], &rows);
        assert_eq!(gens(&t), vec![1, 2]);
    }

    #[test]
    fn without_an_anchor_the_node_pins_the_oldest_generation_once_and_without_any_it_is_legacy() {
        let t = evaluate(&[], &[], &[]);
        assert_eq!(t.mode, TrustMode::Legacy);
        assert!(t.is_legacy());
        let (m0, m1, rows) = chain();
        let t = evaluate(&[], &[], &rows);
        assert_eq!(t.mode, TrustMode::Tofu);
        assert_eq!(gens(&t), vec![0, 1]);
        // once pinned, a new root in Turso changes nothing
        let other_root = vec![GenerationRow::root(&master(0, 13), T0)];
        let t = evaluate(&[], &[pin_of(&m0, T0)], &other_root);
        assert_eq!(t.mode, TrustMode::Pinned);
        assert_eq!(t.trusted, vec![pin_of(&m0, T0)]);
        assert_eq!(refused(&t), vec![0]);
        // anchors win over pins
        let t = evaluate(&[pin_of(&m1, 0)], &[pin_of(&m0, T0)], &rows);
        assert_eq!((t.mode, gens(&t)), (TrustMode::Anchored, vec![1]));
    }

    #[test]
    fn a_node_that_may_not_trust_on_first_use_trusts_nothing_until_it_is_anchored() {
        let (m0, m1, rows) = chain();
        let t = evaluate_with(&[], &[], &rows, false);
        assert_eq!(t.mode, TrustMode::Unanchored);
        assert!(t.trusted.is_empty() && !t.is_legacy());
        let msg = b"a row".to_vec();
        let sig = m0.sign_row(&msg);
        let signed = t.check_row(&msg, Some(&sig), T0, OV);
        assert!(signed.is_err(), "nothing is trusted");
        let unsigned = t.check_row(&msg, None, T0, OV);
        assert!(unsigned.is_err(), "not legacy either");
        // a database without generations: still nothing, never the unsigned rows of legacy
        let empty = evaluate_with(&[], &[], &[], false);
        assert_eq!(empty.mode, TrustMode::Unanchored);
        assert!(empty.check_row(&msg, None, T0, OV).is_err());
        // an anchor or an earlier pin is not a first use
        let anchored = evaluate_with(&[pin_of(&m0, 0)], &[], &rows, false);
        assert_eq!(anchored.mode, TrustMode::Anchored);
        assert_eq!(gens(&anchored), vec![0, 1]);
        let pinned = evaluate_with(&[], &[pin_of(&m0, T0)], &rows, false);
        assert_eq!(pinned.mode, TrustMode::Pinned);
        // where it is allowed (dev builds), as before
        assert_eq!(evaluate_with(&[], &[], &rows, true).mode, TrustMode::Tofu);
        assert_eq!(evaluate_with(&[], &[], &[], true).mode, TrustMode::Legacy);
        let before = evaluate(&[], &[], &rows);
        assert_eq!(before, evaluate_with(&[], &[], &rows, true));
        let _ = m1;
    }

    #[test]
    fn the_old_generation_works_for_the_overlap_after_the_new_ones_activation_then_not() {
        let longest = creds::TEMP_LIFETIME_SECS.to_i64();
        assert!(OV >= longest + HOUR, "covers the longest credential");
        let (m0, _, rows) = chain();
        let t = evaluate(&[pin_of(&m0, 0)], &[], &rows);
        let end = T0 + HOUR + OV;
        assert_eq!(t.retires_at(0, OV), Some(end));
        assert_eq!(t.retires_at(1, OV), None);
        assert!(t.accepts(0, end - 1, OV));
        assert!(!t.accepts(0, end, OV));
        assert!(t.accepts(1, T0 + 100 * HOUR, OV));
        assert!(t.accepts(0, T0 + HOUR + 19, 20), "a dev overlap of 20 s");
        assert!(!t.accepts(0, T0 + HOUR + 20, 20));
        assert!(!t.accepts(7, T0, OV), "unknown generation");
    }

    #[test]
    fn block_secret_rows_count_only_signed_by_a_trusted_generation_that_is_not_retired() {
        let (m0, m1, rows) = chain();
        let t = evaluate(&[pin_of(&m0, 0)], &[], &rows);
        let (nb, na) = (T0 - 86_400, T0 + 60 * 86_400);
        let late = T0 + 2 * HOUR;
        let check = |w: u32, b: u32, na: i64, s: &[u8; 32], sig: Option<&str>, now: i64| {
            t.check_block_secret(b, w, nb, na, s, sig, now, OV)
        };
        let (w1, s1) = (m1.word(9), m1.block_secret(3, 9));
        let sig = m1.sign_block_secret(3, w1, nb, na, &s1);
        assert_eq!(check(w1, 3, na, &s1, Some(&sig), late), Ok(()));
        assert!(check(w1, 3, na, &s1, None, late).is_err(), "unsigned");
        // a secret a Turso writer sealed and signed with a key of its own
        let planted = [0xEE; 32];
        let wrong = master(1, 99).sign_block_secret(3, w1, nb, na, &planted);
        assert!(check(w1, 3, na, &planted, Some(&wrong), late).is_err());
        let stretched = na + 86_400;
        assert!(check(w1, 3, stretched, &s1, Some(&sig), late).is_err());
        assert!(check(w1, 4, na, &s1, Some(&sig), late).is_err(), "block");
        let (w0, s0) = (m0.word(9), m0.block_secret(3, 9));
        let sig0 = m0.sign_block_secret(3, w0, nb, na, &s0);
        assert_eq!(check(w0, 3, na, &s0, Some(&sig0), late), Ok(()));
        let retired = T0 + HOUR + OV;
        assert!(check(w0, 3, na, &s0, Some(&sig0), retired).is_err());
        let w5 = master(5, 5).word(9);
        assert!(check(w5, 3, na, &s1, Some(&sig), late).is_err());
        let legacy = evaluate(&[], &[], &[]);
        let any = legacy.check_block_secret(3, 9, nb, na, &s0, None, T0, OV);
        assert_eq!(any, Ok(()), "legacy takes every row");
    }

    #[test]
    fn long_lived_keys_count_only_signed_by_a_live_trusted_generation() {
        let (m0, m1, rows) = chain();
        let t = evaluate(&[pin_of(&m0, 0)], &[], &rows);
        let row = AccessKeyFields {
            id: "AZKABC",
            bucket: "d-x",
            perms: "rw",
            created_at: T0,
            expires_at: T0 + 86_400,
            secret_sealed: "c2VhbGVk",
        };
        let late = T0 + 2 * HOUR;
        let sig1 = m1.sign_access_key(&row);
        assert_eq!(t.check_access_key(&row, Some(&sig1), late, OV), Ok(()));
        assert!(t.check_access_key(&row, None, late, OV).is_err());
        let other = AccessKeyFields {
            bucket: "d-y",
            ..row
        };
        assert!(t.check_access_key(&other, Some(&sig1), late, OV).is_err());
        let sig0 = m0.sign_access_key(&row);
        assert_eq!(t.check_access_key(&row, Some(&sig0), late, OV), Ok(()));
        let retired = T0 + HOUR + OV;
        let old = t.check_access_key(&row, Some(&sig0), retired, OV);
        assert!(old.is_err(), "signed by a retired generation");
        let forged = master(1, 99).sign_access_key(&row);
        assert!(t.check_access_key(&row, Some(&forged), late, OV).is_err());
        let legacy = evaluate(&[], &[], &[]);
        assert_eq!(legacy.check_access_key(&row, None, T0, OV), Ok(()));
    }

    /// TESTREVIEW27 (master.rs:968): only the bucket was changed under a signature. A key signed
    /// read-only and presented read-write, one whose expiry was stretched, one renamed, one whose
    /// creation moved and one whose sealed secret was swapped are each refused.
    #[test]
    fn every_field_of_a_long_lived_key_is_signed() {
        let (_m0, m1, rows) = chain();
        let t = evaluate(&[pin_of(&_m0, 0)], &[], &rows);
        let late = T0 + 2 * HOUR;
        let ro = AccessKeyFields {
            id: "AZKABC",
            bucket: "d-x",
            perms: "ro",
            created_at: T0,
            expires_at: T0 + 86_400,
            secret_sealed: "c2VhbGVk",
        };
        let sig = m1.sign_access_key(&ro);
        assert_eq!(
            t.check_access_key(&ro, Some(&sig), late, OV),
            Ok(()),
            "as signed"
        );
        for (what, changed) in [
            ("read-write", AccessKeyFields { perms: "rw", ..ro }),
            (
                "a stretched expiry",
                AccessKeyFields {
                    expires_at: T0 + 365 * 86_400,
                    ..ro
                },
            ),
            ("another id", AccessKeyFields { id: "AZKABD", ..ro }),
            (
                "another creation",
                AccessKeyFields {
                    created_at: T0 - 1,
                    ..ro
                },
            ),
            (
                "another secret",
                AccessKeyFields {
                    secret_sealed: "b3RoZXI=",
                    ..ro
                },
            ),
        ] {
            assert!(
                t.check_access_key(&changed, Some(&sig), late, OV).is_err(),
                "{what} under the read-only key's signature"
            );
        }
    }

    /// Mixed versions: what a node from before the folder rights checks is the message of the first
    /// domain. Rebuilt here byte for byte, it is the message of `rw` and `ro` rows still (their keys
    /// work everywhere) and never the one a `wo` or a folder key was signed over (they work nowhere
    /// but on a node that knows them). No change of the text gets a signature it does not have.
    #[test]
    fn a_right_an_old_node_does_not_know_is_no_key_there() {
        let (m0, m1, rows) = chain();
        let t = evaluate(&[pin_of(&m0, 0)], &[], &rows);
        let late = T0 + 2 * HOUR;
        let row = |perms: &'static str| AccessKeyFields {
            id: "AZKABC",
            bucket: "d-x",
            perms,
            created_at: T0,
            expires_at: T0 + 86_400,
            secret_sealed: "c2VhbGVk",
        };
        let old_node = |r: &AccessKeyFields<'_>| {
            let mut m = b"azlin-access-key-row-v1".to_vec();
            for s in [r.id, r.bucket, r.perms] {
                m.extend_from_slice(&(s.len() as u32).to_be_bytes());
                m.extend_from_slice(s.as_bytes());
            }
            m.extend_from_slice(&r.created_at.to_be_bytes());
            m.extend_from_slice(&r.expires_at.to_be_bytes());
            m.extend_from_slice(&sha256(r.secret_sealed.as_bytes()));
            m
        };
        let takes = |r: &AccessKeyFields<'_>, sig: &str| {
            ed::verify_b64(&m1.public_b64(), &old_node(r), sig).is_ok()
        };
        for plain in ["rw", "ro"] {
            let r = row(plain);
            assert!(takes(&r, &m1.sign_access_key(&r)), "{plain}: as before");
        }
        for perms in ["wo:backups/", "wo:backups/web1/", "ro:docs/", "rw:docs/"] {
            let r = row(perms);
            let sig = m1.sign_access_key(&r);
            assert!(!takes(&r, &sig), "{perms}: an old node takes the key");
            assert_eq!(
                t.check_access_key(&r, Some(&sig), late, OV),
                Ok(()),
                "{perms}"
            );
            // a writer of the database takes the folder off, turns the right, or widens the folder
            for other in ["rw", "ro", "rw:backups/", "wo:b/", "wo:backups/web2/"] {
                let changed = row(other);
                assert!(
                    t.check_access_key(&changed, Some(&sig), late, OV).is_err(),
                    "{perms} signed, {other} shown"
                );
                assert!(
                    !takes(&changed, &sig),
                    "{perms} signed, {other} shown to an old node"
                );
            }
        }
    }

    #[test]
    fn a_generation_once_trusted_stays_trusted_when_its_row_is_deleted() {
        let (m0, _m1, rows) = chain();
        let anchors = [pin_of(&m0, 0)];
        let t = evaluate(&anchors, &[], &rows);
        assert_eq!(gens(&t), vec![0, 1]);
        let remembered = t.rows_to_remember(&rows);
        assert_eq!(
            remembered,
            vec![rows[1].clone()],
            "generation 1's row, vouch included"
        );
        // a Turso writer deletes generation 1's row: the node still knows it, so 0 stays retired
        let turso = vec![rows[0].clone()];
        let later = T0 + HOUR + 2 * OV;
        let t = evaluate(&anchors, &[], &merge_remembered(&remembered, &turso));
        assert_eq!(gens(&t), vec![0, 1]);
        assert!(!t.accepts(0, later, OV), "generation 0 stays retired");
        assert!(t.accepts(1, later, OV));
        // without the memory generation 0 would count again
        let forgetful = evaluate(&anchors, &[], &turso);
        assert!(
            forgetful.accepts(0, later, OV),
            "the attack the memory stops"
        );
    }

    #[test]
    fn a_remembered_generation_wins_over_another_row_for_it_and_proves_nothing_by_itself() {
        let (m0, m1, rows) = chain();
        let anchors = [pin_of(&m0, 0)];
        let remembered = evaluate(&anchors, &[], &rows).rows_to_remember(&rows);
        // Turso now lists another generation 1 (a writer holding generation 0's leaked master)
        let other = GenerationRow::vouched(&m0, &master(1, 99), T0 + 2 * HOUR);
        let turso = vec![rows[0].clone(), other];
        let t = evaluate(&anchors, &[], &merge_remembered(&remembered, &turso));
        assert_eq!(t.pin(1).map(|p| p.pubkey.clone()), Some(m1.public_b64()));
        // a remembered row whose vouch does not verify is refused like any other
        let mut bad = rows[1].clone();
        bad.vouch = Some(ed::sign_b64(&master(0, 50).signing_key(), b"no"));
        let t = evaluate(&anchors, &[], &merge_remembered(&[bad], &[rows[0].clone()]));
        assert_eq!(gens(&t), vec![0]);
        assert_eq!(refused(&t), vec![1]);
    }
}

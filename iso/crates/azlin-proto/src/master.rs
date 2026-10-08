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
use crate::{b64, b64_decode, sha256};

/// How long a superseded generation keeps working: the longest credential (12 h: temporary
/// credentials, access-link credentials and the nodes' own; a presigned URL ends with its credential)
/// plus an hour for clocks and the token server's switch.
pub const DEFAULT_OVERLAP_SECS: i64 = creds::TEMP_LIFETIME_SECS + 3600;

/// The prefix of a generation in the entry and anchor formats (`g3:...`).
const GEN_TAG: char = 'g';

/// A token master and its generation. Never printed: `Debug` shows the generation only.
#[derive(Clone, PartialEq, Eq)]
pub struct MasterKey {
    pub gen: u32,
    pub key: [u8; 32],
}

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MasterKey(generation {})", self.gen)
    }
}

impl MasterKey {
    pub fn new(gen: u32, key: [u8; 32]) -> MasterKey {
        MasterKey { gen, key }
    }

    /// A fresh random master of generation `gen`.
    pub fn generate(gen: u32) -> MasterKey {
        todo!("MasterKey::generate({gen})")
    }

    /// One entry: `g<N>:<base64>`, or a bare base64 key (generation 0: the format from before).
    pub fn parse(s: &str) -> Result<MasterKey, String> {
        todo!("MasterKey::parse({})", s.len())
    }

    /// Entries separated by commas or white space, newest generation first; no two of one generation.
    pub fn parse_list(s: &str) -> Result<Vec<MasterKey>, String> {
        todo!("MasterKey::parse_list({})", s.len())
    }

    /// `g<N>:<base64>`.
    pub fn entry(&self) -> String {
        todo!("MasterKey::entry")
    }

    /// The entries of `keys`, newest first, comma-separated (what the token server's secret holds).
    pub fn list_string(keys: &[MasterKey]) -> String {
        todo!("MasterKey::list_string({})", keys.len())
    }

    /// The generation's Ed25519 key: `blake3::derive_key("azlin token master signing v1", master)`.
    pub fn signing_key(&self) -> ed25519_dalek::SigningKey {
        todo!("MasterKey::signing_key")
    }

    /// The public half of [`MasterKey::signing_key`], base64 (`master_generations.pubkey`).
    pub fn public_b64(&self) -> String {
        todo!("MasterKey::public_b64")
    }

    /// The anchor of this generation for node.toml's `master_keys`: `g<N>:<base64 public key>`.
    pub fn anchor(&self) -> String {
        todo!("MasterKey::anchor")
    }

    /// The epoch word of `epoch` in this generation.
    pub fn word(&self, epoch: u32) -> u32 {
        todo!("MasterKey::word({epoch})")
    }

    /// The block secret of `(block, epoch)` in this generation: X3's derivation, keyed by the word.
    pub fn block_secret(&self, block_id: u32, epoch: u32) -> [u8; 32] {
        todo!("MasterKey::block_secret({block_id}, {epoch})")
    }

    /// Credentials for `principal` in this generation (its word carries the generation).
    pub fn issue(&self, principal: Principal) -> Credentials {
        todo!("MasterKey::issue({})", principal.drive)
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
        todo!("MasterKey::sign_block_secret({block_id}, {word}, {not_before}, {not_after}, {})", secret.len())
    }

    /// The signature of an `access_keys` row (see [`access_key_message`]).
    pub fn sign_access_key(&self, row: &AccessKeyFields<'_>) -> String {
        todo!("MasterKey::sign_access_key({})", row.id)
    }
}

/// A long-lived key's row as it is signed: everything but `revoked_at`.
#[derive(Debug, Clone, Copy)]
pub struct AccessKeyFields<'a> {
    pub id: &'a str,
    pub bucket: &'a str,
    pub perms: &'a str,
    pub created_at: i64,
    pub expires_at: i64,
    /// The sealed secret as stored (base64); the signature covers its SHA-256.
    pub secret_sealed: &'a str,
}

/// What a `block_secrets` row's signature covers: block, word, validity window, SHA-256 of the secret.
pub fn block_secret_message(
    block_id: u32,
    word: u32,
    not_before: i64,
    not_after: i64,
    secret: &[u8; 32],
) -> Vec<u8> {
    todo!("block_secret_message({block_id}, {word}, {not_before}, {not_after}, {})", secret.len())
}

/// What an `access_keys` row's signature covers.
pub fn access_key_message(row: &AccessKeyFields<'_>) -> Vec<u8> {
    todo!("access_key_message({})", row.id)
}

/// What a vouch covers: the new generation, its public key, the voucher, the activation time.
pub fn vouch_message(gen: u32, pubkey_b64: &str, vouched_by: u32, activated_at: i64) -> Vec<u8> {
    todo!("vouch_message({gen}, {}, {vouched_by}, {activated_at})", pubkey_b64.len())
}

/// The first 8 hex characters of SHA-256 of a public key (`secrets status`' `key_id`).
pub fn key_id(pubkey_b64: &str) -> String {
    todo!("key_id({})", pubkey_b64.len())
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
        todo!("GenerationRow::root({}, {activated_at})", master.gen)
    }

    /// `next`'s row, vouched for by `prev` (the previous generation).
    pub fn vouched(prev: &MasterKey, next: &MasterKey, activated_at: i64) -> GenerationRow {
        todo!("GenerationRow::vouched({}, {}, {activated_at})", prev.gen, next.gen)
    }

    /// Whether the vouch verifies under the voucher's public key (false for a root).
    pub fn vouch_verifies(&self, voucher_pubkey_b64: &str) -> bool {
        todo!("GenerationRow::vouch_verifies({})", voucher_pubkey_b64.len())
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
        todo!("Pin::parse_anchor({})", s.len())
    }

    /// `g<N>:<base64 public key>`.
    pub fn anchor(&self) -> String {
        todo!("Pin::anchor({})", self.gen)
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

/// Which generations to trust: the `anchors` (node.toml), else the `pins` (the pinned file), else the
/// oldest row (trust on first use), then every newer row vouched for by the newest trusted generation,
/// in order. Rows that conflict with a trusted key, or whose vouch is wrong or not by the newest
/// trusted generation, are refused.
pub fn evaluate(anchors: &[Pin], pins: &[Pin], rows: &[GenerationRow]) -> Trust {
    todo!(
        "evaluate({}, {}, {})",
        anchors.len(),
        pins.len(),
        rows.len()
    )
}

impl Trust {
    /// Nothing known: every row is accepted as before generations.
    pub fn is_legacy(&self) -> bool {
        todo!("Trust::is_legacy")
    }

    pub fn pin(&self, gen: u32) -> Option<&Pin> {
        todo!("Trust::pin({gen})")
    }

    /// The newest trusted generation.
    pub fn newest(&self) -> Option<u32> {
        todo!("Trust::newest")
    }

    /// When `gen` stops being accepted: the next trusted generation's activation plus `overlap`;
    /// `None` while it is the newest.
    pub fn retires_at(&self, gen: u32, overlap: i64) -> Option<i64> {
        todo!("Trust::retires_at({gen}, {overlap})")
    }

    /// `gen` is trusted and not retired at `now`.
    pub fn accepts(&self, gen: u32, now: i64, overlap: i64) -> bool {
        todo!("Trust::accepts({gen}, {now}, {overlap})")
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
        todo!(
            "Trust::check_block_secret({block_id}, {word}, {not_before}, {not_after}, {}, {:?}, {now}, {overlap})",
            secret.len(),
            sig
        )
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
        todo!("Trust::check_access_key({}, {:?}, {now}, {overlap})", row.id, sig)
    }
}

/// `g<N>:<rest>` -> `(N, rest)`; `None` without the prefix.
fn split_gen(s: &str) -> Option<(u32, &str)> {
    let rest = s.strip_prefix(GEN_TAG)?;
    let (n, value) = rest.split_once(':')?;
    Some((n.parse().ok()?, value))
}

fn bytes32(s: &str) -> Option<[u8; 32]> {
    b64_decode(s.trim())?.try_into().ok()
}

#[allow(dead_code)]
fn sha(data: &[u8]) -> [u8; 32] {
    sha256(data)
}

#[allow(dead_code)]
fn sign(key: &ed25519_dalek::SigningKey, msg: &[u8]) -> String {
    ed::sign_b64(key, msg)
}

#[allow(dead_code)]
fn encode(bytes: &[u8]) -> String {
    b64(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creds::{new_principal, parse_access_key_id, word_epoch, word_gen, Perms};

    const T0: i64 = 1_759_900_000;
    const HOUR: i64 = 3600;
    const OV: i64 = DEFAULT_OVERLAP_SECS;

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
        assert!(!shown.contains(&b64(&m.key)), "Debug never shows the key");
    }

    #[test]
    fn generation_zero_keeps_the_derivation_from_before_and_a_new_one_derives_its_own() {
        let m0 = master(0, 5);
        assert_eq!(m0.word(9), 9);
        let before = creds::derive_block_secret(&m0.key, 1, 9);
        assert_eq!(m0.block_secret(1, 9), before);
        let m1 = MasterKey::new(1, m0.key);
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
        let (akid, token) = (&c1.access_key_id, &c1.session_token);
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
    fn the_old_generation_works_for_the_overlap_after_the_new_ones_activation_then_not() {
        let longest = creds::TEMP_LIFETIME_SECS;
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
}

//! Temporary S3 credentials verified statelessly against block-secret epochs (§4.9, D25).
//!
//! - The access key ID carries the block, the epoch and a nonce: `AZT` + base32.
//! - The secret is `HMAC(block_secret[epoch], access_key_id)`, so a node needs no per-key lookup.
//! - The session token (`x-amz-security-token`) carries the signed payload: drive, bucket, perms, prefix,
//!   expiry, member, issue time, and a MAC under the same epoch secret, bound to the access key ID.
//!
//! Nodes accept the current and the previous epoch. Long-lived keys for third-party tools (`AZK...`) are
//! looked up in the cached `access_keys` rows instead (sealed secret, unsealed with the block key).
//!
//! The "epoch" in a key ID, a token and a `block_secrets` row is an epoch WORD: the epoch plus the
//! token-master generation above bit 20 ([`epoch_word`], §4.9 "Generations"). Generation 0 leaves it
//! equal to the epoch; [`crate::master`] mints and verifies the newer generations.

use serde::{Deserialize, Serialize};

use crate::secret::Secret;
use crate::units::{Clock, Secs, UnixSecs};

use crate::{b64url, b64url_decode, ct_eq, hmac_sha256};

pub const TEMP_PREFIX: &str = "AZT";
pub const LONG_LIVED_PREFIX: &str = "AZK";
/// Temporary credentials live 12 h (§4.9).
pub const TEMP_LIFETIME_SECS: crate::units::Secs = crate::units::Secs::new(12 * 3600);
/// A block-secret epoch lasts 30 days; the next is created 7 days ahead.
pub const EPOCH_SECS: crate::units::Secs = crate::units::Secs::new(30 * 86_400);
pub const EPOCH_LEAD_SECS: crate::units::Secs = crate::units::Secs::new(7 * 86_400);

/// What a key may do with the objects of its bucket. The order is the wire's (a session token
/// carries the variant's number): a new right goes to the end, and a node from before it refuses the
/// token as malformed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Perms {
    /// Everything.
    Rw,
    /// Reads and lists.
    Ro,
    /// Adds new objects and nothing else: no read, no listing, no copy, no delete, and no write over
    /// an object that is there. For a server that makes backups: who breaks into it cannot read,
    /// replace or remove one ([`KeyRights`] adds the folder it is held to).
    Wo,
}

impl Perms {
    pub fn as_str(self) -> &'static str {
        match self {
            Perms::Rw => "rw",
            Perms::Ro => "ro",
            Perms::Wo => "wo",
        }
    }
    pub fn parse(s: &str) -> Option<Perms> {
        match s {
            "rw" => Some(Perms::Rw),
            "ro" => Some(Perms::Ro),
            "wo" => Some(Perms::Wo),
            _ => None,
        }
    }
    /// Whether the key writes as an owner does: over what is there, and deletes. A key that only
    /// adds does not ([`Perms::only_adds`]).
    pub fn can_write(self) -> bool {
        self == Perms::Rw
    }
    /// Whether the key adds new objects and does nothing else.
    pub fn only_adds(self) -> bool {
        self == Perms::Wo
    }
}

/// The folder a key that only adds gets when nobody names one.
pub const BACKUPS_PREFIX: &str = "backups/";
/// The longest key prefix a long-lived key is held to, in bytes.
pub const KEY_PREFIX_MAX: usize = 256;
/// Where a drive keeps its own objects: the index and the keys (`.azlin/`), and the content of an
/// encrypted drive (`data/`). A key that only adds never writes there: a planted index object or a
/// planted content object would change what the owner's devices read.
pub const DRIVE_OWN_PREFIXES: [&str; 2] = [".azlin/", "data/"];

/// Whether `path` is a plain relative path: no empty, `.` or `..` part, no control character, no
/// backslash. A restore writes such a name below the folder it was asked to, on every system.
fn plain_path(path: &str) -> bool {
    !path.is_empty()
        && !path.chars().any(|c| c.is_control() || c == '\\')
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// Whether a key that only adds may name the object `key`: a plain path outside the drive's own
/// folders ([`DRIVE_OWN_PREFIXES`]).
pub fn addable_key(key: &str) -> bool {
    plain_path(key) && !DRIVE_OWN_PREFIXES.iter().any(|own| key.starts_with(own))
}

/// What a long-lived key may do and where: the text of an `access_keys` row's `perms`, which the
/// row's signature covers. `rw` and `ro` are a whole bucket's, as ever; a key held to a folder says
/// so in the same word (`wo:backups/web1/`), so that no reader can take the right and miss the
/// folder. A key that only adds always has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRights {
    pub perms: Perms,
    /// The folder, ending in `/`; `None` for the whole bucket.
    pub prefix: Option<String>,
}

impl KeyRights {
    /// The right `perms` on `prefix` (`None`: the whole bucket; for a key that only adds,
    /// [`BACKUPS_PREFIX`]). A missing `/` at the end is added.
    ///
    /// # Errors
    ///
    /// What is wrong with the prefix, for the caller to show.
    pub fn new(perms: Perms, prefix: Option<&str>) -> Result<KeyRights, &'static str> {
        let prefix = match prefix.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None if perms.only_adds() => BACKUPS_PREFIX,
            None => {
                return Ok(KeyRights {
                    perms,
                    prefix: None,
                })
            }
        };
        let folder = prefix.strip_suffix('/').unwrap_or(prefix);
        if !plain_path(folder) {
            return Err("prefix: a plain folder such as backups/web1/");
        }
        let prefix = format!("{folder}/");
        if prefix.len() > KEY_PREFIX_MAX {
            return Err("prefix: at most 256 bytes");
        }
        if perms.only_adds() && !addable_key(&format!("{prefix}x")) {
            return Err("prefix: .azlin/ and data/ are the drive's own");
        }
        Ok(KeyRights {
            perms,
            prefix: Some(prefix),
        })
    }

    /// The text a row stores and signs.
    pub fn text(&self) -> String {
        match &self.prefix {
            Some(prefix) => format!("{}:{prefix}", self.perms.as_str()),
            None => self.perms.as_str().to_string(),
        }
    }

    /// The rights a row's text names; `None` for a text this build does not know, which grants
    /// nothing: read as anything else it would grant what nobody signed.
    pub fn parse(text: &str) -> Option<KeyRights> {
        let (perms, prefix) = match text.split_once(':') {
            Some((perms, prefix)) => (Perms::parse(perms)?, Some(prefix)),
            None => (Perms::parse(text)?, None),
        };
        let rights = KeyRights::new(perms, prefix).ok()?;
        // only the one form that is written: `wo` alone, `rw:` or `rw:docs` are nobody's row
        (rights.text() == text).then_some(rights)
    }

    /// Whether every build that checks signatures knows this text (`rw`, `ro`): its row is signed
    /// as it always was. Any other is signed under a domain of its own
    /// ([`crate::master::access_key_message`]), so that a node from before it refuses the key,
    /// where it would have read an unknown right as `ro`.
    pub fn plain(text: &str) -> bool {
        matches!(text, "rw" | "ro")
    }
}

/// What a credential is allowed to do: the signed part of the session token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub v: u8,
    pub drive: String,
    pub bucket: String,
    pub perms: Perms,
    /// A key prefix the credential is limited to (access links), or `None` for the whole bucket.
    pub prefix: Option<String>,
    /// Device / member this credential was issued to (revocations by member).
    pub member: Option<String>,
    pub issued_at: i64,
    pub expires_at: i64,
    pub block_id: u32,
    pub epoch: u32,
    /// Random, also part of the access key ID; binds the token to the key.
    pub nonce: [u8; 8],
}

/// A drive's S3 credentials. The secret key and the session token are [`Secret`]s: `Debug` shows
/// neither, and an answer that carries them writes them through `secret::exposed` (ARCH27 RF10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credentials {
    pub access_key_id: String,
    #[serde(serialize_with = "crate::secret::exposed")]
    pub secret_access_key: Secret<String>,
    #[serde(serialize_with = "crate::secret::exposed")]
    pub session_token: Secret<String>,
    pub expires_at: i64,
}

/// A block secret of one epoch, unsealed in memory. `Debug` shows the epoch and its window only.
#[derive(Debug, Clone)]
pub struct EpochSecret {
    pub epoch: u32,
    pub secret: Secret<[u8; 32]>,
    pub not_before: i64,
    pub not_after: i64,
}

/// The block secret of one epoch, derived from the token master secret, so the token server and `ctl`
/// agree without a push per epoch: `HMAC(master, "azlin-block-secret-v1" || block_id || epoch)`.
pub fn derive_block_secret(master: &[u8; 32], block_id: u32, epoch: u32) -> [u8; 32] {
    let mut msg = b"azlin-block-secret-v1".to_vec();
    msg.extend_from_slice(&block_id.to_be_bytes());
    msg.extend_from_slice(&epoch.to_be_bytes());
    hmac_sha256(master, &msg)
}

/// The epoch number of a unix time (30-day windows since 2026-01-01).
pub fn epoch_of(now: i64) -> u32 {
    const BASE: i64 = 1_767_225_600; // 2026-01-01T00:00:00Z
    ((now - BASE).max(0) / EPOCH_SECS.to_i64()) as u32
}

pub fn epoch_window(epoch: u32) -> (i64, i64) {
    const BASE: i64 = 1_767_225_600;
    let start = BASE + epoch as i64 * EPOCH_SECS.to_i64();
    (start, start + EPOCH_SECS.to_i64())
}

/// The epoch word (§4.9 "Generations", X25) of a key ID, a session token and a `block_secrets` row:
/// the epoch in the low 20 bits, the token-master generation in the high 12. Generation 0 leaves the
/// word equal to the epoch, so every key, token and row from before generations is unchanged.
pub const GEN_SHIFT: u32 = 20;
/// The epoch bits of a word (2^20 epochs of 30 days: about 86,000 years).
pub const EPOCH_MASK: u32 = (1 << GEN_SHIFT) - 1;
/// The largest generation a word holds (4095 rotations).
pub const MAX_GEN: u32 = u32::MAX >> GEN_SHIFT;

/// The word of `epoch` in generation `gen`.
pub fn epoch_word(epoch: u32, gen: u32) -> u32 {
    (gen.min(MAX_GEN) << GEN_SHIFT) | (epoch & EPOCH_MASK)
}

/// The epoch of a word.
pub fn word_epoch(word: u32) -> u32 {
    word & EPOCH_MASK
}

/// The token-master generation of a word.
pub fn word_gen(word: u32) -> u32 {
    word >> GEN_SHIFT
}

impl Principal {
    /// The token-master generation the credential was minted in.
    pub fn gen(&self) -> u32 {
        word_gen(self.epoch)
    }

    /// The same principal in generation `gen` (its word re-made from its epoch).
    pub fn with_gen(mut self, gen: u32) -> Principal {
        self.epoch = epoch_word(word_epoch(self.epoch), gen);
        self
    }
}

impl EpochSecret {
    /// The row's generation (from its word).
    pub fn gen(&self) -> u32 {
        word_gen(self.epoch)
    }

    /// The row's epoch (from its word).
    pub fn epoch_number(&self) -> u32 {
        word_epoch(self.epoch)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CredError {
    #[error("malformed credential")]
    Malformed,
    #[error("unknown key")]
    UnknownKey,
    #[error("unknown or expired epoch")]
    Epoch,
    #[error("bad token signature")]
    Signature,
    #[error("credential expired")]
    Expired,
    #[error("credential revoked")]
    Revoked,
}

fn access_key_id(block_id: u32, epoch: u32, nonce: &[u8; 8]) -> String {
    let mut raw = Vec::with_capacity(16);
    raw.extend_from_slice(&block_id.to_be_bytes());
    raw.extend_from_slice(&epoch.to_be_bytes());
    raw.extend_from_slice(nonce);
    format!("{TEMP_PREFIX}{}", data_encoding::BASE32_NOPAD.encode(&raw))
}

/// `(block_id, epoch, nonce)` from an `AZT...` access key ID.
pub fn parse_access_key_id(akid: &str) -> Result<(u32, u32, [u8; 8]), CredError> {
    let rest = akid.strip_prefix(TEMP_PREFIX).ok_or(CredError::Malformed)?;
    let raw = data_encoding::BASE32_NOPAD
        .decode(rest.as_bytes())
        .map_err(|_| CredError::Malformed)?;
    let raw: [u8; 16] = raw.try_into().map_err(|_| CredError::Malformed)?;
    let [b0, b1, b2, b3, e0, e1, e2, e3, n0, n1, n2, n3, n4, n5, n6, n7] = raw;
    let block_id = u32::from_be_bytes([b0, b1, b2, b3]);
    let epoch = u32::from_be_bytes([e0, e1, e2, e3]);
    Ok((block_id, epoch, [n0, n1, n2, n3, n4, n5, n6, n7]))
}

pub fn secret_for(epoch_secret: &[u8; 32], akid: &str) -> String {
    let mut msg = b"azlin-secret-v1".to_vec();
    msg.extend_from_slice(akid.as_bytes());
    b64url(&hmac_sha256(epoch_secret, &msg))
}

fn token_mac(epoch_secret: &[u8; 32], akid: &str, payload: &[u8]) -> [u8; 32] {
    let mut msg = b"azlin-token-v1".to_vec();
    msg.extend_from_slice(akid.as_bytes());
    msg.push(0);
    msg.extend_from_slice(payload);
    hmac_sha256(epoch_secret, &msg)
}

/// Issues credentials for `principal` (whose `nonce`, `epoch` and `block_id` must match the key).
pub fn issue(epoch_secret: &[u8; 32], principal: &Principal) -> Credentials {
    let akid = access_key_id(principal.block_id, principal.epoch, &principal.nonce);
    // a derived Serialize into a Vec fails only without memory; an empty payload then makes a
    // token no node verifies (Malformed), never a panic
    let payload = postcard::to_allocvec(principal).unwrap_or_default();
    let mac = token_mac(epoch_secret, &akid, &payload);
    Credentials {
        access_key_id: akid.clone(),
        secret_access_key: secret_for(epoch_secret, &akid).into(),
        session_token: format!("v1.{}.{}", b64url(&payload), b64url(&mac)).into(),
        expires_at: principal.expires_at,
    }
}

/// Builds a principal for a new credential set: random nonce, the current epoch, 12 h validity.
pub fn new_principal(
    block_id: u32,
    now: i64,
    drive: &str,
    bucket: &str,
    perms: Perms,
    prefix: Option<String>,
    member: Option<String>,
) -> Principal {
    let mut nonce = [0u8; 8];
    crate::random_bytes(&mut nonce);
    Principal {
        v: 1,
        drive: drive.into(),
        bucket: bucket.into(),
        perms,
        prefix,
        member,
        issued_at: now,
        expires_at: now + TEMP_LIFETIME_SECS.to_i64(),
        block_id,
        epoch: epoch_of(now),
        nonce,
    }
}

/// Looks up the epoch secret a key was issued under; accepts epochs that are valid at `now`
/// (current and previous, since each row's window overlaps).
pub fn find_epoch(secrets: &[EpochSecret], epoch: u32, now: i64) -> Option<&EpochSecret> {
    secrets
        .iter()
        .find(|s| s.epoch == epoch && s.not_before <= now && now < s.not_after)
}

/// Verifies a session token against its access key ID and the epoch secret. Checks the MAC, the
/// binding to the key, and expiry; revocations are the caller's (they need the control snapshot).
pub fn verify(
    epoch_secret: &[u8; 32],
    akid: &str,
    session_token: &str,
    now: i64,
) -> Result<Principal, CredError> {
    let mut parts = session_token.split('.');
    if parts.next() != Some("v1") {
        return Err(CredError::Malformed);
    }
    let payload = parts
        .next()
        .and_then(b64url_decode)
        .ok_or(CredError::Malformed)?;
    let mac = parts
        .next()
        .and_then(b64url_decode)
        .ok_or(CredError::Malformed)?;
    if parts.next().is_some() {
        return Err(CredError::Malformed);
    }
    if !ct_eq(&token_mac(epoch_secret, akid, &payload), &mac) {
        return Err(CredError::Signature);
    }
    let principal: Principal = postcard::from_bytes(&payload).map_err(|_| CredError::Malformed)?;
    let (block_id, epoch, nonce) = parse_access_key_id(akid)?;
    if principal.block_id != block_id || principal.epoch != epoch || principal.nonce != nonce {
        return Err(CredError::Signature);
    }
    if now >= principal.expires_at {
        return Err(CredError::Expired);
    }
    Ok(principal)
}

/// How far past the second a request that cuts credentials off BEGAN its revocation's `not_before`
/// lies (X-DELTA-EDGE-1, E12 of the audit of the owner's edge cases). A credential refresh whose
/// rotation commits before the revocation does mints credentials issued at the second ITS request
/// began, and that can be later than the second the revoking request began in - a device in a
/// refresh loop, a Worker whose clock is a second ahead, a request that ran for a while between its
/// start and its commit. A node refuses only credentials issued at or before `not_before`
/// ([`is_revoked`]), so a row stamped with the revoking request's own second left them covered by
/// nothing: the removed device kept them for their 12 h ([`TEMP_LIFETIME_SECS`]). The lead bounds
/// that gap. It is an ASSUMPTION about request timing, inferred and not measured: a request takes a
/// handful of calls to the control database between its start and its commit, each a fraction of a
/// second and none longer than the token server's own limit for one (`DB_TIMEOUT_SECS`, 10 s: a
/// test of the token server keeps this lead at or above it). A refresh that began more than the lead
/// after the revoking request and committed first is not covered.
pub const REVOCATION_LEAD_SECS: Secs = Secs::new(10);

/// The revocation a request that began at `at` writes to cut off `member` of `drive` (none: every
/// member): its `not_before` leads the request by [`REVOCATION_LEAD_SECS`], its `created_at` is the
/// request's own second (nodes poll the rows by it). The one constructor of the row: every
/// writer of a revocation (the token server's removals, reuses, lockdowns, hand-overs, bans and
/// share cuts, and the operator's `azctl revoke` and incident cuts) makes it here.
pub fn revocation_at<C: Clock>(
    drive: &str,
    member: Option<&str>,
    at: UnixSecs<C>,
) -> crate::control::Revocation {
    crate::control::Revocation {
        drive: drive.to_string(),
        member: member.map(String::from),
        not_before: at.plus(REVOCATION_LEAD_SECS).get(),
        created_at: at.get(),
    }
}

/// The second the credentials a revoking request hands out itself are issued at - the new device a
/// lockdown makes, the owner a hand-over's refresh mints them for: one past the `not_before` of the
/// row the request wrote ([`revocation_at`]), so that row does not cut them off. Credentials issued
/// up to `not_before` are cut off; the ones after are the device's own.
pub fn issued_after_revocation<C: Clock>(at: UnixSecs<C>) -> UnixSecs<C> {
    at.plus(REVOCATION_LEAD_SECS).plus(Secs::new(1))
}

/// A revocation applies when it names the drive (and the member, if any) and the credential was issued
/// at or before its `not_before` (whole seconds; [`revocation_at`] leads the request that writes it by
/// [`REVOCATION_LEAD_SECS`], and the credentials that request hands out itself are issued after it,
/// [`issued_after_revocation`]).
/// A revoked drive is revoked on its bucket too: a credential for the drive's bucket minted under
/// another drive id (`azctl creds --bucket`, whose `--drive` is `d_ctl`) ends with it.
pub fn is_revoked(principal: &Principal, revocations: &[crate::control::Revocation]) -> bool {
    revocations.iter().any(|r| {
        (r.drive == principal.drive
            || crate::control::drive_bucket(&r.drive).as_deref() == Some(principal.bucket.as_str()))
            && principal.issued_at <= r.not_before
            && r.member
                .as_ref()
                .map(|m| Some(m) == principal.member.as_ref())
                .unwrap_or(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> [u8; 32] {
        [7u8; 32]
    }

    #[test]
    fn issue_and_verify() {
        let now = 1_759_719_600;
        let p = new_principal(1, now, "d_x", "d-x", Perms::Rw, None, Some("dev1".into()));
        let c = issue(&secret(), &p);
        assert!(c.access_key_id.starts_with("AZT"));
        assert_eq!(
            parse_access_key_id(&c.access_key_id).unwrap().1,
            epoch_of(now)
        );
        let back = verify(
            &secret(),
            &c.access_key_id,
            c.session_token.expose(),
            now + 10,
        )
        .unwrap();
        assert_eq!(back, p);
        assert_eq!(
            &secret_for(&secret(), &c.access_key_id),
            c.secret_access_key.expose()
        );
        assert_eq!(
            verify(
                &secret(),
                &c.access_key_id,
                c.session_token.expose(),
                now + TEMP_LIFETIME_SECS.to_i64()
            ),
            Err(CredError::Expired)
        );
        assert_eq!(
            verify(&[8u8; 32], &c.access_key_id, c.session_token.expose(), now),
            Err(CredError::Signature)
        );
        let other = issue(
            &secret(),
            &new_principal(1, now, "d_y", "d-y", Perms::Ro, None, None),
        );
        assert_eq!(
            verify(
                &secret(),
                &other.access_key_id,
                c.session_token.expose(),
                now
            ),
            Err(CredError::Signature)
        );
        let mut tampered = c.session_token.expose_owned();
        tampered.replace_range(3..4, if &tampered[3..4] == "A" { "B" } else { "A" });
        assert!(verify(&secret(), &c.access_key_id, &tampered, now).is_err());
    }

    /// ARCH27 RF10 (PATTERN creds.rs:71-75, s3req.rs:18-27): `Credentials`, the S3 client made
    /// of them and an epoch's block secret derived `Debug` over the secret key, the session token
    /// and the secret. None of them shows now; an answer that carries the credentials still writes
    /// them (`secret::exposed`) and reads them back.
    #[test]
    fn k11_credentials_their_client_and_an_epoch_secret_show_no_secret() {
        let now = 1_759_719_600;
        let p = new_principal(1, now, "d_x", "d-x", Perms::Rw, None, None);
        let c = issue(&secret(), &p);
        let (sk, tok) = (
            c.secret_access_key.expose_owned(),
            c.session_token.expose_owned(),
        );
        assert!(sk.len() > 16 && tok.len() > 16, "real values: {sk} {tok}");
        let client = crate::s3req::S3Client::new("http://127.0.0.1:9000", "d-x", &c);
        let es = EpochSecret {
            epoch: 5,
            secret: [0x5a; 32].into(),
            not_before: 0,
            not_after: 1,
        };
        let shown = format!("{c:?} {client:?} {es:?}");
        assert!(!shown.contains(&sk), "{shown}");
        assert!(!shown.contains(&tok), "{shown}");
        assert!(
            !shown.contains("90, 90"),
            "the epoch secret's bytes: {shown}"
        );
        assert!(
            shown.contains(&c.access_key_id),
            "the key id shows: {shown}"
        );
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains(&sk) && json.contains(&tok), "{json}");
        let back: Credentials = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
        // the client still signs with them
        let r = client.get_object(now, "k", None, vec![]);
        assert!(r
            .headers
            .iter()
            .any(|(k, v)| k == "x-amz-security-token" && v == &tok));
    }

    /// The rights' one written form each way, and what is nobody's: a text a node cannot read grants
    /// nothing, so a right of a later build is never read as another.
    #[test]
    fn a_key_s_rights_have_one_written_form() {
        for (perms, prefix, text) in [
            (Perms::Rw, None, "rw"),
            (Perms::Ro, None, "ro"),
            (Perms::Rw, Some(""), "rw"),
            (Perms::Ro, Some("docs"), "ro:docs/"),
            (Perms::Wo, None, "wo:backups/"),
            (Perms::Wo, Some("backups/web1"), "wo:backups/web1/"),
            (Perms::Wo, Some("Sicherung Büro/"), "wo:Sicherung Büro/"),
        ] {
            let rights = KeyRights::new(perms, prefix).unwrap();
            assert_eq!(rights.text(), text);
            assert_eq!(KeyRights::parse(text), Some(rights), "{text}");
        }
        for text in [
            "",
            "wo",
            "w",
            "RW",
            "rw ",
            "rw:",
            "wo:",
            "wo:backups",
            "wo:/",
            "wo:/etc/",
            "wo:a//b/",
            "wo:a/../b/",
            "wo:./",
            "wo:.azlin/",
            "wo:.azlin/meta/",
            "wo:data/",
            "wo:data/ab/",
            "wo:a\\b/",
            "wo:a\n/",
            "xo:backups/",
            "admin",
        ] {
            assert_eq!(KeyRights::parse(text), None, "{text:?}");
        }
        assert!(KeyRights::new(Perms::Wo, Some(&"x".repeat(KEY_PREFIX_MAX))).is_err());
        assert!(
            KeyRights::new(Perms::Ro, Some("data/")).is_ok(),
            "a reader may be held to any folder"
        );
        assert!(!Perms::Wo.can_write() && Perms::Wo.only_adds() && !Perms::Rw.only_adds());
    }

    #[test]
    fn a_key_that_only_adds_names_plain_paths_outside_the_drive_s_own_folders() {
        for key in [
            "backups/web1/shop.sql",
            "a",
            "backups/2026-12-22T01:00:00Z.azb",
            "data.txt",
            "x/data/y",
        ] {
            assert!(addable_key(key), "{key}");
        }
        for key in [
            "",
            "/a",
            "a/",
            "a//b",
            "../a",
            "backups/../data/x",
            "backups/./x",
            "backups/..",
            "a\\b",
            "a\u{0}b",
            "a\nb",
            ".azlin/meta/manifest",
            ".azlin/keys/_drop.key",
            "data/ab/abcd",
        ] {
            assert!(!addable_key(key), "{key:?}");
        }
    }

    /// A node from before `wo` holds the enum with two variants: the token that names the third does
    /// not decode there, so the credential is refused and never read as `ro`.
    #[test]
    fn a_token_that_only_adds_does_not_decode_on_a_node_from_before_it() {
        #[derive(Debug, Serialize, Deserialize, PartialEq)]
        enum Before {
            Rw,
            Ro,
        }
        let bytes = |p: Perms| postcard::to_allocvec(&p).unwrap();
        assert_eq!(
            postcard::from_bytes::<Before>(&bytes(Perms::Rw)),
            Ok(Before::Rw)
        );
        assert_eq!(
            postcard::from_bytes::<Before>(&bytes(Perms::Ro)),
            Ok(Before::Ro)
        );
        assert!(postcard::from_bytes::<Before>(&bytes(Perms::Wo)).is_err());
    }

    #[test]
    fn epoch_rollover() {
        let (start, end) = epoch_window(5);
        assert_eq!(epoch_of(start), 5);
        assert_eq!(epoch_of(end - 1), 5);
        assert_eq!(epoch_of(end), 6);
        let secrets = vec![
            EpochSecret {
                epoch: 5,
                secret: [1; 32].into(),
                not_before: start,
                not_after: end + EPOCH_SECS.to_i64(),
            },
            EpochSecret {
                epoch: 6,
                secret: [2; 32].into(),
                not_before: end - EPOCH_LEAD_SECS.to_i64(),
                not_after: end + 2 * EPOCH_SECS.to_i64(),
            },
        ];
        assert!(
            find_epoch(&secrets, 5, end + 100).is_some(),
            "previous epoch still accepted"
        );
        assert!(
            find_epoch(&secrets, 6, end - 100).is_some(),
            "next epoch valid 7 days ahead"
        );
        assert!(
            find_epoch(&secrets, 5, end + EPOCH_SECS.to_i64() + 1).is_none(),
            "two epochs back is gone"
        );
    }

    #[test]
    fn the_epoch_word_keeps_generation_zero_and_carries_the_generation_above_the_epoch() {
        assert_eq!(epoch_word(9, 0), 9, "generation 0: the word is the epoch");
        let w = epoch_word(9, 3);
        assert_eq!((word_epoch(w), word_gen(w)), (9, 3));
        assert_eq!(epoch_word(EPOCH_MASK, MAX_GEN), u32::MAX);
        assert_eq!(word_gen(epoch_word(1, MAX_GEN + 5)), MAX_GEN, "clamped");
        let now = 1_759_719_600;
        let p = new_principal(1, now, "d_x", "d-x", Perms::Rw, None, None);
        assert_eq!(p.gen(), 0);
        let old_akid = issue(&secret(), &p).access_key_id;
        let p2 = p.clone().with_gen(2);
        assert_eq!((p2.gen(), word_epoch(p2.epoch)), (2, epoch_of(now)));
        assert_eq!(p2.clone().with_gen(0), p, "back to generation 0");
        let c2 = issue(&secret(), &p2);
        assert_ne!(c2.access_key_id, old_akid);
        assert_eq!(c2.access_key_id.len(), old_akid.len(), "same key format");
        assert_eq!(parse_access_key_id(&c2.access_key_id).unwrap().1, p2.epoch);
        let es = EpochSecret {
            epoch: epoch_word(7, 1),
            secret: [0; 32].into(),
            not_before: 0,
            not_after: 1,
        };
        assert_eq!((es.gen(), es.epoch_number()), (1, 7));
    }

    #[test]
    fn revocation_rules() {
        let now = 1_000_000;
        let p = new_principal(1, now, "d_x", "d-x", Perms::Rw, None, Some("m1".into()));
        let rev = |member: Option<&str>, not_before| crate::control::Revocation {
            drive: "d_x".into(),
            member: member.map(String::from),
            not_before,
            created_at: 0,
        };
        assert!(is_revoked(&p, &[rev(None, now + 1)]));
        assert!(
            is_revoked(&p, &[rev(None, now)]),
            "same second counts as revoked"
        );
        assert!(
            !is_revoked(&p, &[rev(None, now - 1)]),
            "issued after the revocation"
        );
        assert!(is_revoked(&p, &[rev(Some("m1"), now + 1)]));
        assert!(!is_revoked(&p, &[rev(Some("m2"), now + 1)]));
    }

    /// X-DELTA-EDGE-1: a revocation leads the request that writes it, and the credentials that
    /// request hands out itself follow it. A refresh that began after the revoking request did and
    /// rotated first is covered up to the lead; the first second past it is the device's own.
    #[test]
    fn a_revocation_leads_its_request_and_what_the_request_hands_out_follows_it() {
        use crate::units::WorkerClock;
        let at = UnixSecs::<WorkerClock>::new(1_000_000);
        let row = revocation_at("d_x", Some("m1"), at);
        assert_eq!(
            (row.drive.as_str(), row.member.as_deref(), row.created_at),
            ("d_x", Some("m1"), 1_000_000)
        );
        assert_eq!(row.not_before, 1_000_000 + REVOCATION_LEAD_SECS.to_i64());
        let issued = |t: i64| new_principal(1, t, "d_x", "d-x", Perms::Rw, None, Some("m1".into()));
        assert!(
            is_revoked(&issued(1_000_000), std::slice::from_ref(&row)),
            "the second it began"
        );
        assert!(
            is_revoked(&issued(1_000_001), std::slice::from_ref(&row)),
            "a refresh a second later that rotated first"
        );
        assert!(
            is_revoked(&issued(row.not_before), std::slice::from_ref(&row)),
            "the lead's last second"
        );
        let own = issued_after_revocation(at);
        assert_eq!(own.get(), row.not_before + 1);
        assert!(!is_revoked(&issued(own.get()), std::slice::from_ref(&row)));
        assert!(!is_revoked(&issued(own.get() + 60), &[row]));
        assert_eq!(
            revocation_at("d_x", None, at).member,
            None,
            "the whole drive"
        );
    }

    /// A drive's revocation ends every credential for its bucket, also one minted under another
    /// drive id: `azctl creds --bucket d-x` mints under `--drive d_ctl` by default, and the nodes
    /// matched revocations by the drive alone, so revoking `d_x` left the operator's 12 h
    /// read-write credentials on `d-x` working (ENTERPRISE27 n24).
    #[test]
    fn a_drive_s_revocation_ends_every_credential_for_its_bucket() {
        let now = 1_000_000;
        let mint = |at: i64, drive: &str, bucket: &str, member: &str| {
            new_principal(1, at, drive, bucket, Perms::Rw, None, Some(member.into()))
        };
        let rev = |drive: &str, member: Option<&str>| crate::control::Revocation {
            drive: drive.into(),
            member: member.map(String::from),
            not_before: now + 1,
            created_at: now + 1,
        };
        let op = mint(now, "d_ctl", "d-x", "ctl:alice");
        assert!(
            is_revoked(&op, &[rev("d_x", None)]),
            "the revoked drive's bucket"
        );
        assert!(
            !is_revoked(&op, &[rev("d_x", Some("m1"))]),
            "a device of the drive was removed, not the operator"
        );
        assert!(
            !is_revoked(&op, &[rev("d_y", None)]),
            "another drive's revocation"
        );
        let later = mint(now + 2, "d_ctl", "d-x", "ctl:alice");
        assert!(
            !is_revoked(&later, &[rev("d_x", None)]),
            "minted after the revocation"
        );
        let elsewhere = mint(now, "d_ctl", "d-y", "ctl:alice");
        assert!(
            !is_revoked(&elsewhere, &[rev("d_x", None)]),
            "a credential for another bucket"
        );
        assert!(
            !is_revoked(&mint(now, "d_ctl", "s3t-x", "ctl"), &[rev("ctl", None)]),
            "a drive id without the d_ prefix names no bucket"
        );
    }
}

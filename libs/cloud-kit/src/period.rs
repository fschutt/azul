//! A paid checkout's period tokens (AZLINSEC17 F24): the months it pays for, as blind-signed
//! tokens the drive redeems one per month - the token server signs them without seeing them,
//! so a redemption names no payment. A prepay's months are issued one a month (the contract's
//! `IssueSchedule`), so a refund stops the months not issued yet.
//!
//! RFC 9474 RSABSSA-SHA384-PSS-Randomized, as the token server's `blind-rsa-signatures` does
//! it: one issuer key per tier and year (`GET /v1/tokens/keys`, SPKI PEM, 2048 to 4096 bits).
//! A token's message is `azlin-period-v1:<tier>:<year>:<32 random bytes, hex>`; the app
//!
//! 1. prepares it with a fresh 32-byte randomizer in front (what is signed is
//!    `randomizer || message`) and EMSA-PSS-encodes that (SHA-384, MGF1-SHA-384, a 48-byte
//!    salt) into `m`;
//! 2. blinds `m` with a random `r` coprime to the modulus: `m * r^e mod n`, as many bytes as
//!    the modulus, standard base64 - what `POST /v1/tokens/issue` takes, with the sealed
//!    sign-up's issue key and the id of the key it was blinded for ([`issue_next`]); the
//!    request is kept ([`IssueRequest`], in the drive's vaults) before it is sent: the token
//!    server answers the same request with the same signatures, counted once, so a lost answer
//!    is asked for again - by any device of the drive;
//! 3. finalizes each blind signature `z` into `z * r^-1 mod n` and checks it as an RSASSA-PSS
//!    signature of `randomizer || message` ([`Issuer::finalize`]);
//! 4. keeps the token in the drive's vaults ([`crate::vault`]: this computer's and the
//!    drive's own) until `POST /v1/drives/{id}/redeem` takes it
//!    ([`TokenServer::redeem_period_token`]) - a week before the period ends, from whichever
//!    device looks first ([`look_at_drive`]).
//!
//! The token server counts what it signed: tokens that do not verify are months the app does
//! not get (support: a voucher).

use std::{
    collections::BTreeMap,
    fmt::{self, Write as _},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azul_crypto::hash::{blake3_256, hash_parts, HashAlg};
use base64::{engine::general_purpose::STANDARD, Engine};
use num_bigint_dig::{BigUint, ModInverse};
use rsa::{
    pkcs1::DecodeRsaPublicKey, pkcs8::DecodePublicKey, traits::PublicKeyParts, PublicKey,
};
use serde::{Deserialize, Serialize};

use azlin_contract::{DeadlineKind, IssueRefusal, IssueSchedule, RedeemRefusal, REMIND_BEFORE_DAYS};

use crate::{
    answer::Spent,
    error::{CloudError, CloudResult, Context},
    shared::SharedKeyring,
    state::{create_private_dir, read_json, write_json},
    token::{check_id, Doubt, DriveStatus, IssueAnswer, TokenError, TokenServer, MAX_BLINDED},
    vault::{DriveTokens, LocalVault, NoVault, TokenVault, VaultGrant, VaultState},
};

/// What every token message starts with.
pub const TOKEN_PREFIX: &str = "azlin-period-v1";
/// A token's nonce: random bytes, hex in the message.
const NONCE_BYTES: usize = 32;
/// The randomizer in front of the message (RFC 9474's randomized variant).
const RANDOMIZER_BYTES: usize = 32;
/// SHA-384's length: the PSS salt's too.
const HASH_BYTES: usize = 48;

/// The message of a token of `tier` and `year` with the nonce `nonce_hex`.
#[must_use]
pub fn token_message(tier: &str, year: u32, nonce_hex: &str) -> String {
    format!("{TOKEN_PREFIX}:{tier}:{year}:{nonce_hex}")
}

/// An issuer key as `GET /v1/tokens/keys` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuerKey {
    /// `100GB`.
    pub tier: String,
    pub year: u32,
    /// `<tier>/<year>`.
    pub key_id: String,
    /// SPKI PEM.
    pub public_key_pem: String,
}

/// A finished period token: what buys its drive a month, once. Anyone who has it can redeem it
/// for a drive of its tier - `Debug` shows neither the signature nor the randomizer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeriodToken {
    pub tier: String,
    pub year: u32,
    /// 32 random bytes, hex.
    pub nonce: String,
    /// The RSASSA-PSS signature, standard base64.
    pub signature: String,
    /// The 32-byte randomizer signed in front of the message, standard base64.
    pub randomizer: String,
}

impl PeriodToken {
    /// The token's message ([`token_message`]).
    #[must_use]
    pub fn message(&self) -> String {
        token_message(&self.tier, self.year, &self.nonce)
    }
}

impl fmt::Debug for PeriodToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeriodToken")
            .field("tier", &self.tier)
            .field("year", &self.year)
            .field("nonce", &self.nonce)
            .field("signature", &"<hidden>")
            .field("randomizer", &"<hidden>")
            .finish()
    }
}

/// A token message blinded for an issuer: what the token server signs, and what the app needs
/// to finalize its signature (the randomizer and `r^-1`, which nobody else may learn: they link
/// the token to this request). `Debug` shows only the blinded message.
pub struct Blinded {
    nonce: String,
    randomizer: [u8; RANDOMIZER_BYTES],
    inverse: BigUint,
    message: String,
}

impl Blinded {
    /// The blinded message, standard base64: one entry of `POST /v1/tokens/issue`'s `blinded`.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Debug for Blinded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Blinded")
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

/// The issuer key of a tier and year: blinds token messages for it, finalizes and checks what
/// it signed.
pub struct Issuer {
    tier: String,
    year: u32,
    /// The modulus and the public exponent.
    n: BigUint,
    e: BigUint,
    /// The modulus' length in bytes.
    size: usize,
}

impl fmt::Debug for Issuer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Issuer")
            .field("key_id", &self.key_id())
            .field("bits", &self.n.bits())
            .finish()
    }
}

impl Issuer {
    /// The issuer of `tier`'s tokens of `year` with the public key `public_key_pem` (SPKI, or
    /// PKCS#1); refused unless it is an RSA key of 2048 to 4096 bits with the exponent 3 or
    /// 65537 (what the token server's crate accepts).
    pub fn new(tier: &str, year: u32, public_key_pem: &str) -> Result<Issuer, TokenError> {
        let tier = tier.trim();
        if tier.is_empty() {
            return Err(TokenError::Config(String::from(
                "A period token's issuer names its tier.",
            )));
        }
        let pem = public_key_pem.trim();
        let not_a_key = || {
            TokenError::Protocol(format!(
                "the issuer key of {tier}/{year} is no RSA public key of 2048 to 4096 bits"
            ))
        };
        let key = PublicKey::from_public_key_pem(pem)
            .or_else(|_| PublicKey::from_pkcs1_pem(pem))
            .map_err(|_| not_a_key())?;
        let n = BigUint::from_bytes_be(&key.n_bytes());
        let e = BigUint::from_bytes_be(&key.e_bytes());
        let size = key.size();
        let exponent_ok = e == BigUint::from(3_u32) || e == BigUint::from(65_537_u32);
        if !(2048..=4096).contains(&(size * 8)) || !exponent_ok {
            return Err(not_a_key());
        }
        Ok(Issuer {
            tier: tier.to_string(),
            year,
            n,
            e,
            size,
        })
    }

    #[must_use]
    pub fn tier(&self) -> &str {
        &self.tier
    }

    #[must_use]
    pub fn year(&self) -> u32 {
        self.year
    }

    /// `<tier>/<year>`: the key's name at the token server.
    #[must_use]
    pub fn key_id(&self) -> String {
        format!("{}/{}", self.tier, self.year)
    }

    /// A fresh token message (a new nonce), blinded for this key.
    ///
    /// # Errors
    ///
    /// The OS random source failed; an encoding that shares a factor with the modulus (never
    /// for a real key).
    pub fn blind(&self) -> Result<Blinded, TokenError> {
        let nonce = hex(&random::<NONCE_BYTES>()?);
        let randomizer = random::<RANDOMIZER_BYTES>()?;
        let salt = random::<HASH_BYTES>()?;
        let message = token_message(&self.tier, self.year, &nonce);
        let n = &self.n;
        let encoded = emsa_pss_encode(&prepared_hash(&randomizer, &message), n.bits() - 1, &salt)?;
        let m = BigUint::from_bytes_be(&encoded);
        if inverse(&m, n).is_none() {
            return Err(TokenError::Protocol(String::from(
                "the issuer key's modulus shares a factor with a token: it is no RSA key",
            )));
        }
        let (r, r_inverse) = loop {
            let r = random_below(n)?;
            if let Some(r_inverse) = inverse(&r, n) {
                break (r, r_inverse);
            }
        };
        let blinded = (m * r.modpow(&self.e, n)) % n;
        Ok(Blinded {
            nonce,
            randomizer,
            inverse: r_inverse,
            message: STANDARD.encode(pad(&blinded, self.size)),
        })
    }

    /// The token `blind_signature` (standard base64, the token server's answer to
    /// `blinded`) finalizes into, checked.
    ///
    /// # Errors
    ///
    /// [`TokenError::Protocol`] for a signature that is no base64, not as long as the modulus,
    /// or does not verify (another key signed it, or another message).
    pub fn finalize(
        &self,
        blinded: &Blinded,
        blind_signature: &str,
    ) -> Result<PeriodToken, TokenError> {
        let bad = |why: &str| {
            TokenError::Protocol(format!(
                "the blind signature of a period token of {} {why}",
                self.key_id()
            ))
        };
        let raw = STANDARD
            .decode(blind_signature.trim())
            .map_err(|_| bad("is not base64"))?;
        let size = self.size;
        if raw.len() != size {
            return Err(bad(&format!("has {} bytes, not {size}", raw.len())));
        }
        let n = &self.n;
        let z = BigUint::from_bytes_be(&raw);
        if z >= *n {
            return Err(bad("is not below the key's modulus"));
        }
        let signature = (z * &blinded.inverse) % n;
        let token = PeriodToken {
            tier: self.tier.clone(),
            year: self.year,
            nonce: blinded.nonce.clone(),
            signature: STANDARD.encode(pad(&signature, size)),
            randomizer: STANDARD.encode(blinded.randomizer),
        };
        self.verify(&token)
            .map_err(|_| bad("does not verify under the issuer key"))?;
        Ok(token)
    }

    /// Whether `token` is this key's signature of its message.
    ///
    /// # Errors
    ///
    /// [`TokenError::Protocol`]: another tier or year, or no valid signature.
    pub fn verify(&self, token: &PeriodToken) -> Result<(), TokenError> {
        if token.tier != self.tier || token.year != self.year {
            return Err(TokenError::Protocol(format!(
                "the period token is one of {}/{}, not of {}",
                token.tier,
                token.year,
                self.key_id()
            )));
        }
        let refused = || {
            TokenError::Protocol(format!(
                "the period token does not verify under the issuer key {}",
                self.key_id()
            ))
        };
        let randomizer = STANDARD
            .decode(token.randomizer.trim())
            .map_err(|_| refused())?;
        if randomizer.len() != RANDOMIZER_BYTES {
            return Err(refused());
        }
        let signature = STANDARD
            .decode(token.signature.trim())
            .map_err(|_| refused())?;
        let m_hash = prepared_hash(&randomizer, &token.message());
        if self.pss_verifies(&m_hash, &signature) {
            Ok(())
        } else {
            Err(refused())
        }
    }

    /// RSASSA-PSS-VERIFY (RFC 8017 section 8.1.2) of `signature` over the hash `m_hash`, with
    /// SHA-384 and a salt of 48 bytes. The salt is the last 48 bytes of the unmasked data block.
    /// The check encodes `m_hash` again with that salt: the one encoded message this hash and
    /// salt allow. Every other layout (the trailer, the zero bits, the padding, the marker, the
    /// hash) differs from it.
    fn pss_verifies(&self, m_hash: &[u8], signature: &[u8]) -> bool {
        let n = &self.n;
        if signature.len() != self.size {
            return false;
        }
        let signature = BigUint::from_bytes_be(signature);
        if signature >= *n {
            return false;
        }
        let em_bits = n.bits() - 1;
        let em = pad(&signature.modpow(&self.e, n), em_bits.div_ceil(8));
        let Some(salt) = pss_salt(&em, em_bits) else {
            return false;
        };
        emsa_pss_encode(m_hash, em_bits, &salt).is_ok_and(|expected| expected == em)
    }
}

/// One blinded message of a kept [`IssueRequest`]: everything its finalization needs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KeptBlinding {
    nonce: String,
    /// Standard base64.
    randomizer: String,
    /// `r^-1 mod n`, big-endian, standard base64.
    inverse: String,
    /// The blinded message as sent.
    message: String,
}

impl Blinded {
    fn kept(&self) -> KeptBlinding {
        KeptBlinding {
            nonce: self.nonce.clone(),
            randomizer: STANDARD.encode(self.randomizer),
            inverse: STANDARD.encode(self.inverse.to_bytes_be()),
            message: self.message.clone(),
        }
    }

    fn from_kept(kept: &KeptBlinding) -> Result<Blinded, TokenError> {
        let unreadable =
            || TokenError::Protocol(String::from("a kept issue request is unreadable"));
        let randomizer: [u8; RANDOMIZER_BYTES] = STANDARD
            .decode(&kept.randomizer)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(unreadable)?;
        let inverse = STANDARD.decode(&kept.inverse).map_err(|_| unreadable())?;
        Ok(Blinded {
            nonce: kept.nonce.clone(),
            randomizer,
            inverse: BigUint::from_bytes_be(&inverse),
            message: kept.message.clone(),
        })
    }
}

/// The format of a kept issue request.
const ISSUE_REQUEST_FORMAT: u32 = 1;

/// A `POST /v1/tokens/issue` request of a checkout - its issuer key and its blinded messages,
/// with what finalizes their signatures - kept (0600, [`PeriodTokenStore`]) from before it is
/// sent until its tokens are: the token server answers the same request (same key, messages and
/// order) with the same signatures, counted once, so a lost answer is asked for again with it
/// (AZDRIVE-INTEGRATION §4). `Debug` shows no blinding.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRequest {
    format: u32,
    checkout_id: String,
    tier: String,
    year: u32,
    key_id: String,
    public_key_pem: String,
    blindings: Vec<KeptBlinding>,
    /// How often the token server refused THIS request as one it cannot take - `bad_request`, no
    /// issue key, no issuer key: it signed and counted nothing - by the word of the refusal. A
    /// word that reaches [`REFUSALS_BEFORE_A_NEW_REQUEST`] ends the request, and the next look
    /// blinds a new one (X-DELTA-MONEY2-10). Kept with the request, in every vault; joined as the
    /// larger count of each word ([`IssueRequest::join_sends`]); not part of
    /// [`IssueRequest::id`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    refusals: BTreeMap<String, u32>,
    /// A send of THIS request ended without an answer of the token server's - a connection that
    /// dropped, a busy or failing server, an answer that did not read - or was never accounted for
    /// (a look cut after the request was kept, nothing recorded of its send): the token server may
    /// have signed and counted it all the same, and the answer is all that was lost. No number of
    /// refusals that say it could not take the request - a proxy that empties a POST body makes
    /// them - proves it never counted one it may have counted: such a request is never given up
    /// ([`IssueRequest::may_have_been_counted`], X-DELTA-MONEY5-8). Joined as an OR in every vault.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unanswered: bool,
    /// How many sends of THIS request were begun, as the largest count any vault holds: recorded in
    /// the vaults BEFORE each send goes out ([`begin_send`]) - a request kept for its first send
    /// counts that send. Every begun send ends with an outcome that is recorded too: a refusal
    /// counted in [`IssueRequest::refusals`], a note that it counted nothing
    /// ([`IssueRequest::not_sent`]), the mark of a lost answer
    /// ([`IssueRequest::unanswered`]), or the tokens (the request is done). A send whose outcome was
    /// never recorded - the process died after the POST, or the write of the mark failed - shows as
    /// more sends begun than refusals counted, with no mark: the token server may have counted it,
    /// and the request is marked before it is sent again ([`unaccounted_for`], X-MONEY5A-4). `0`: a
    /// request an older build kept, judged by the older rule (no refusal counted at all).
    #[serde(default, skip_serializing_if = "is_zero_count")]
    sends: u32,
    /// How many of the begun sends are known to have counted NOTHING at the token server - the request
    /// could not be built, or the server answered that it did nothing (its rate limit,
    /// `"spent": false`): an outcome on record that is neither a refusal of the request
    /// ([`IssueRequest::refusals`]) nor a lost answer ([`IssueRequest::unanswered`]). Without it such
    /// a send shows as one that was cut, and the next look marks the request as one the server may
    /// have counted (X-DELTA-MONEY7-7). The 503 words of the contract (`unavailable`, `try_again`,
    /// `issuer_key_missing`) are not recorded here: the contract says nothing was counted, but a server
    /// whose database answered with an error cannot prove its commit did not happen - the doubt stays.
    /// Joined as the larger count in every vault.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    not_sent: u32,
}

fn is_zero_count(n: &u32) -> bool {
    *n == 0
}

/// How many identical refusals of one kept issue request - the token server could not take it,
/// signed and counted nothing - end the request: three looks (an hour apart after a failure), long
/// enough for a proxy that empties a POST body for a while to recover, short enough that a request
/// the server can never sign does not stand in the way of every later month. A request that may
/// have been counted by an earlier send whose answer was lost ([`IssueRequest::may_have_been_counted`])
/// is not ended by them: it stays open for its replay, and the next request is blinded beside it.
pub const REFUSALS_BEFORE_A_NEW_REQUEST: u32 = 3;

impl fmt::Debug for IssueRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssueRequest")
            .field("checkout_id", &self.checkout_id)
            .field("key_id", &self.key_id)
            .field("messages", &self.blindings.len())
            .field("refusals", &self.refusals)
            .field("sends", &self.sends)
            .field("not_sent", &self.not_sent)
            .finish_non_exhaustive()
    }
}

impl IssueRequest {
    /// `months` fresh token messages of the checkout `checkout_id`, blinded for `key`.
    ///
    /// # Errors
    ///
    /// A key that is no RSA public key; the OS random source failed.
    pub fn new(
        key: &IssuerKey,
        checkout_id: &str,
        months: usize,
    ) -> Result<IssueRequest, TokenError> {
        let issuer = Issuer::new(&key.tier, key.year, &key.public_key_pem)?;
        let blindings = (0..months)
            .map(|_| issuer.blind().map(|blinded| blinded.kept()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(IssueRequest {
            format: ISSUE_REQUEST_FORMAT,
            checkout_id: checkout_id.trim().to_string(),
            tier: issuer.tier().to_string(),
            year: key.year,
            key_id: key.key_id.clone(),
            public_key_pem: key.public_key_pem.clone(),
            blindings,
            refusals: BTreeMap::new(),
            unanswered: false,
            // kept in the vaults before its first send: that send is begun with the keep
            sends: 1,
            not_sent: 0,
        })
    }

    /// This request with the next send of it begun: one more than the sends whose outcome is on
    /// record, so the send that goes out now is the one outcome that is missing until it is
    /// recorded ([`IssueRequest::has_send_without_outcome`]).
    #[must_use]
    fn with_send_begun(&self) -> IssueRequest {
        let mut begun = self.clone();
        begun.sends = self.sends.max(self.accounted()).saturating_add(1);
        begun
    }

    /// Whether a send of this request was begun and no outcome of it is on record - more sends
    /// were begun than refusals counted or sends known to have counted nothing - and none is marked
    /// as lost ([`IssueRequest::unanswered`] says so for every send at once): the look that kept it
    /// was cut, or the write of the mark failed. A request an older build kept has no journal: it is
    /// judged by the older rule, no refusal counted at all.
    #[must_use]
    fn has_send_without_outcome(&self) -> bool {
        if self.sends == 0 {
            self.refusals.is_empty()
        } else {
            self.sends > self.accounted()
        }
    }

    /// How many sends have an outcome on record: refused as a request the server cannot take
    /// ([`IssueRequest::refusals_total`]) or known to have counted nothing
    /// ([`IssueRequest::not_sent`]).
    #[must_use]
    fn accounted(&self) -> u32 {
        self.refusals_total().saturating_add(self.not_sent)
    }

    /// This request with the send that went out last recorded as one that counted nothing - when it
    /// is one whose outcome was missing (a request an older build kept has no journal to record in).
    #[must_use]
    fn with_send_not_sent(&self) -> IssueRequest {
        let mut recorded = self.clone();
        if recorded.sends > recorded.accounted() {
            recorded.not_sent = recorded.not_sent.saturating_add(1);
        }
        recorded
    }

    /// How often the token server refused it as one it cannot take, with any word: each answered
    /// send is one of them.
    #[must_use]
    fn refusals_total(&self) -> u32 {
        self.refusals
            .values()
            .fold(0_u32, |total, count| total.saturating_add(*count))
    }

    /// The sends begun, as the vaults hold the count: what a test reads to see the journal.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn sends(&self) -> u32 {
        self.sends
    }

    /// The sends known to have counted nothing, as the vaults hold the count: what a test reads.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn not_sent(&self) -> u32 {
        self.not_sent
    }

    /// This request, marked: a send of it ended without an answer.
    #[must_use]
    pub(crate) fn with_unanswered_send(&self) -> IssueRequest {
        let mut marked = self.clone();
        marked.unanswered = true;
        marked
    }

    /// Whether the token server may have signed and counted this request: one of its sends ended
    /// without an answer ([`IssueRequest::unanswered`]), so a refusal that says the server could
    /// not take it is no proof that it never did (X-DELTA-MONEY5-8).
    #[must_use]
    pub fn may_have_been_counted(&self) -> bool {
        self.unanswered
    }

    /// This request refused once more with `word` (`bad_request`): a copy whose count of that
    /// word is one higher - "identical" refusals are what end a request, whatever came between.
    #[must_use]
    fn refused_with_word(&self, word: &str) -> IssueRequest {
        let mut counted = self.clone();
        let count = counted.refusals.entry(word.to_string()).or_insert(0);
        *count = count.saturating_add(1);
        counted
    }

    /// The most often the token server refused it as one it cannot take with one and the same
    /// word.
    #[must_use]
    pub fn refusals(&self) -> u32 {
        self.refusals.values().copied().max().unwrap_or(0)
    }

    /// How often it was refused with `word`.
    #[must_use]
    fn refused_as(&self, word: &str) -> u32 {
        self.refusals.get(word).copied().unwrap_or(0)
    }

    /// What `other` knows of the sends of the same request (as another vault holds it) joined in:
    /// the larger count of each refusal's word stands - a count only grows - and a send that went
    /// unanswered is known to every vault ([`IssueRequest::may_have_been_counted`]).
    pub(crate) fn join_sends(&mut self, other: &IssueRequest) {
        for (word, count) in &other.refusals {
            let kept = self.refusals.entry(word.clone()).or_insert(0);
            *kept = (*kept).max(*count);
        }
        self.unanswered |= other.unanswered;
        self.sends = self.sends.max(other.sends);
        self.not_sent = self.not_sent.max(other.not_sent);
    }

    #[must_use]
    pub fn checkout_id(&self) -> &str {
        &self.checkout_id
    }

    /// What names the request across devices: a hash of its checkout, its key and its blinded
    /// messages in order - what the token server keeps its answer by.
    #[must_use]
    pub fn id(&self) -> String {
        let what = format!("{}\n{}\n{}", self.checkout_id, self.key_id, self.messages().join(","));
        hex(&blake3_256(what.as_bytes()))
    }

    /// The issuer key the messages are blinded for (`<tier>/<year>`).
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// The blinded messages, in the order they are sent.
    #[must_use]
    pub fn messages(&self) -> Vec<String> {
        self.blindings.iter().map(|b| b.message.clone()).collect()
    }

    /// The tokens `signatures` (the answer's, in the order of the messages) finalize into,
    /// every one checked.
    ///
    /// # Errors
    ///
    /// [`TokenError::Protocol`]: another number of signatures, or one that does not verify.
    pub fn finalize(&self, signatures: &[String]) -> Result<Vec<PeriodToken>, TokenError> {
        if signatures.len() != self.blindings.len() {
            return Err(TokenError::Protocol(format!(
                "{} blind signatures for {} blinded messages",
                signatures.len(),
                self.blindings.len()
            )));
        }
        let issuer = Issuer::new(&self.tier, self.year, &self.public_key_pem)?;
        self.blindings
            .iter()
            .zip(signatures)
            .map(|(kept, signature)| issuer.finalize(&Blinded::from_kept(kept)?, signature))
            .collect()
    }
}

/// How often one issue follows a changed issuer key before it gives up.
const KEY_CHANGES: usize = 3;

/// What [`issue_next`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issued {
    /// The next month's token, checked and kept in the drive's vaults (with the grant's new
    /// schedule).
    Tokens(Vec<PeriodToken>),
    /// Nothing is due: the grant's next month comes from `next_issue_at` on (seconds since 1970;
    /// `None`: every month is issued, or the grant ended).
    NotDue { next_issue_at: Option<u64> },
    /// The token server will never issue the rest (a reversed payment, a wrong issue key, every
    /// month issued elsewhere, a plan whose months nobody fetched): why, to be said once. The grant is marked ended in the vaults.
    Ended(String),
}

/// What a final refusal of an issue means for the months not issued yet, in the user's words.
#[must_use]
pub fn ended_words(refusal: &IssueRefusal) -> String {
    match refusal {
        IssueRefusal::NotPaid => String::from(
            "its payment was taken back (a refund or a chargeback): the months not issued yet \
             end with it",
        ),
        IssueRefusal::MandateStopped => String::from(
            "its payment mandate was stopped after payments went back: no more months come from it",
        ),
        IssueRefusal::AlreadyIssued => String::from(
            "every month it paid for was issued already, to a request this computer does not \
             hold - support can help",
        ),
        IssueRefusal::NobodyFetched => String::from(
            "no device of the account fetched its month for 25 days, so the monthly plan has ended and the money for that month goes back: \
             nothing is charged again, and you can pay again now",
        ),
        IssueRefusal::IssueKeyWrong => String::from(
            "the token server takes no issue key of this checkout (one from before period \
             tokens): support can help with its months",
        ),
        IssueRefusal::NoSuchCheckout => {
            String::from("the token server no longer knows its checkout: support can help")
        }
        other => format!(
            "the token server refuses its months ({}): support can help",
            other.as_str()
        ),
    }
}

/// The next month of the grant of `checkout_id` kept in `tokens` (its drive's vaults), issued
/// at `server` and kept there: an issue request of the grant kept in a vault - by this device or
/// another one whose answer was lost, however long ago - is sent again as it is first (the
/// token server answers it with the same signatures, counted once) - also when the grant has
/// ended meanwhile, so a month the token server counted is never lost to another device's end
/// (an end its restore lifts, a payment taken back or a mandate stopped, asks it on the weekly
/// gate of that end instead, and keeps it through the refusals: `kept_for_the_restore`);
/// else, when the grant's next month is due at `now`, one token message is blinded for the
/// tier's issuer key, the request kept in the vaults BEFORE it is sent, and sent. A key that
/// changed since the keys were read (`key_changed`, the year turned) gets the message blinded
/// anew; `not_due` moves the grant's schedule; a final refusal ends the grant
/// ([`Issued::Ended`]).
///
/// # Errors
///
/// No answer, a busy server, an answer that does not verify (the request stays kept for the
/// next try); the vaults could not keep the request or the tokens ([`TokenError::Config`]);
/// no such grant, or no issuer key named for its tier ([`TokenError::Protocol`]).
pub fn issue_next(
    server: &TokenServer<'_>,
    tokens: &DriveTokens,
    checkout_id: &str,
    now: u64,
) -> Result<Issued, TokenError> {
    let state = tokens.state().map_err(not_kept)?;
    let Some(grant) = state.grant(checkout_id).cloned() else {
        return Err(TokenError::Protocol(format!(
            "the drive {} keeps no grant of the checkout {checkout_id}",
            tokens.drive_id()
        )));
    };
    // A request kept before its answer came: sent again as it is, whatever the schedule says -
    // and whether or not the grant ended. Another device's "every month was issued already" may
    // be the token server's answer to THIS device's counted request, whose own answer was lost:
    // the end is in every vault by then, and only the replay (answered with the same signatures,
    // counted once) brings that last month back (AZ-P17). The first end stands. One exception to
    // "whatever the schedule says": an end the token server's restore lifts (a payment taken back,
    // a mandate stopped) is asked again once a week, and so is the request of it that waits - not at
    // every look: the token server answers `not_paid` before it replays, so the replay of a counted
    // request is refused for as long as the reversal stands, and the request stays kept for the
    // restore (X-DELTA-MONEY7-2, [`answered`]).
    for kept in state.open_issues(checkout_id) {
        if grant.waits_for_next_ask(now) {
            continue;
        }
        let kept = unaccounted_for(tokens, kept);
        match send_kept(server, tokens, &grant, &kept, now)? {
            Sent::Tokens(tokens) => return Ok(Issued::Tokens(tokens)),
            Sent::Ended(why) => return Ok(Issued::Ended(grant.ended.clone().unwrap_or(why))),
            // never signed (not due, a key that changed, refused for good as unreadable): given
            // up, a fresh one below - and one the token server may have counted stays open for
            // its replay, with a fresh one beside it
            Sent::NotDue | Sent::KeyChanged { .. } | Sent::GivenUp(_) | Sent::Parked(_) => {}
        }
    }
    let grant = tokens.state().map_err(not_kept)?.grant(checkout_id).cloned().unwrap_or(grant);
    // A payment taken back may be put back - the token server's restore of a wrong reversal
    // approves the checkout again and lifts the stop it put on its mandate -, so a grant ended for
    // either is asked again, a week apart, for 90 days after its end ([`VaultGrant::revive_due`]);
    // every other end is final for good (X-DELTA-MONEY3-1, X-DELTA-MONEY6-1).
    let reviving = grant.revive_due(now);
    if let Some(why) = &grant.ended {
        if !reviving {
            return Ok(Issued::Ended(why.clone()));
        }
    }
    if !reviving && !grant.may_ask(now) {
        return Ok(Issued::NotDue {
            next_issue_at: grant.is_open().then_some(grant.next_issue_at).flatten(),
        });
    }
    let mut key = issuer_key(server, &grant.tier, None)?;
    for _ in 0..KEY_CHANGES {
        let request = IssueRequest::new(&key, checkout_id, 1)?;
        let keep = VaultState {
            issues: vec![request.clone()],
            ..VaultState::default()
        };
        tokens.join(&keep).map_err(not_kept)?;
        let answer = match server.issue_period_tokens(
            checkout_id,
            &grant.issue_key,
            request.key_id(),
            &request.messages(),
        ) {
            Ok(answer) => answer,
            Err(e) => return Err(lost_answer(tokens, &request, e)),
        };
        match answered(tokens, &grant, &request, answer, now)? {
            Sent::Tokens(issued) => return Ok(Issued::Tokens(issued)),
            Sent::Ended(why) => return Ok(Issued::Ended(why)),
            Sent::NotDue => {
                let moved = tokens.state().map_err(not_kept)?;
                let moved = moved.grant(checkout_id).unwrap_or(&grant);
                return Ok(Issued::NotDue {
                    next_issue_at: moved.is_open().then_some(moved.next_issue_at).flatten(),
                });
            }
            Sent::KeyChanged { key_id, key: named } => {
                key = match named {
                    Some(named) => named,
                    None => issuer_key(server, &grant.tier, Some(&key_id))?,
                };
            }
            // A request just made, refused for good: said as the refusal it is, the grant stays
            // as it is, and the next look blinds another.
            Sent::GivenUp(why) | Sent::Parked(why) => return Err(TokenError::Protocol(why)),
        }
    }
    Err(TokenError::Protocol(format!(
        "the token server's issuer key for {} changed {KEY_CHANGES} times in one issue",
        grant.tier
    )))
}

/// What one sent issue request came to.
enum Sent {
    Tokens(Vec<PeriodToken>),
    Ended(String),
    /// Not signed, nothing counted: the month is not due (the grant's schedule moved on).
    NotDue,
    /// Not signed: the messages must be blinded for the key `key_id` (`key`: with its public
    /// key, when the token server sent it).
    KeyChanged { key_id: String, key: Option<IssuerKey> },
    /// The token server refused the request as one it cannot take, [`REFUSALS_BEFORE_A_NEW_REQUEST`]
    /// times in a row with the same word: it signed and counted nothing, the request is marked
    /// done, and a new one is blinded (X-DELTA-MONEY2-10).
    GivenUp(String),
    /// The same refusals of a request that may have been counted by an earlier send whose answer
    /// was lost ([`IssueRequest::may_have_been_counted`]): it is NOT marked done - the token
    /// server would still answer it with its signatures the day its body arrives intact - and a
    /// new request is blinded beside it (X-DELTA-MONEY5-8).
    Parked(String),
}

/// The kept issue request `kept` of `grant` sent again as it is.
fn send_kept(
    server: &TokenServer<'_>,
    tokens: &DriveTokens,
    grant: &VaultGrant,
    kept: &IssueRequest,
    now: u64,
) -> Result<Sent, TokenError> {
    // The send is recorded BEFORE it goes out: a look cut between the POST and what is recorded of
    // its answer leaves a begun send with no outcome, which the next look marks - the token server
    // may have counted it (X-MONEY5A-4). A send that cannot be recorded is not made.
    let kept = begin_send(tokens, kept)?;
    let answer = match server.issue_period_tokens(
        &grant.checkout_id,
        &grant.issue_key,
        kept.key_id(),
        &kept.messages(),
    ) {
        Ok(answer) => answer,
        Err(e) => return Err(lost_answer(tokens, &kept, e)),
    };
    answered(tokens, grant, &kept, answer, now)
}

/// The next send of `kept` is begun in every vault before it goes out: the request as the send
/// counts it. A request that may have been counted already ([`IssueRequest::may_have_been_counted`])
/// needs no journal - the mark says more than a count can - and is sent as it is.
///
/// # Errors
///
/// The vaults could not keep the begun send: nothing is sent.
fn begin_send(tokens: &DriveTokens, kept: &IssueRequest) -> Result<IssueRequest, TokenError> {
    if kept.may_have_been_counted() {
        return Ok(kept.clone());
    }
    let begun = kept.with_send_begun();
    tokens
        .join(&VaultState {
            issues: vec![begun.clone()],
            ..VaultState::default()
        })
        .map_err(not_kept)?;
    Ok(begun)
}

/// Whether a send that ended with `e`, no answer of the token server's, may have reached it and been
/// counted: every failure but those that sent nothing (a request that could not be built) and a
/// busy server that says it did nothing (its rate limit, `"spent": false`).
#[must_use]
pub(crate) fn send_may_have_been_counted(e: &TokenError) -> bool {
    match e {
        TokenError::Config(_)
        | TokenError::Busy {
            spent: Spent::Nothing,
            ..
        } => false,
        TokenError::Busy { .. }
        | TokenError::Connect(_)
        | TokenError::Protocol(_)
        | TokenError::Refused { .. }
        | TokenError::SignIn(_) => true,
    }
}

/// The send of `request` ended with `e` and no answer: when it may have been counted, the request
/// says so in every vault before the error goes on - a later `bad_request` is then no proof it
/// was never counted (X-DELTA-MONEY5-8) - and when it certainly counted nothing (the request was not
/// built, a busy server says it did nothing) that is the send's outcome, on record
/// ([`record_not_sent`], X-DELTA-MONEY7-7). The error is the caller's, whatever happens here.
fn lost_answer(tokens: &DriveTokens, request: &IssueRequest, e: TokenError) -> TokenError {
    if send_may_have_been_counted(&e) {
        if !request.may_have_been_counted() {
            // collapse-ok: the mark that cannot be written now is written by the next look that
            // finds the request open with no outcome recorded ([`unaccounted_for`]); the error is
            // what the caller needs
            let _ = tokens.join(&VaultState {
                issues: vec![request.with_unanswered_send()],
                ..VaultState::default()
            });
        }
    } else if !request.may_have_been_counted() {
        record_not_sent(tokens, request);
    }
    e
}

/// The send of `request` that just ended counted nothing at the token server: its outcome is on record
/// in every vault, so the next look does not take it for a send that was cut and does not mark the
/// request as one the server may have counted - a request refused for good three times as
/// `bad_request` after such a send is then given up, not kept for ever (X-DELTA-MONEY7-7).
fn record_not_sent(tokens: &DriveTokens, request: &IssueRequest) {
    // collapse-ok: a note that is not written leaves the send without an outcome, which the next
    // look marks - the doubt the note removes, never a month lost
    let _ = tokens.join(&VaultState {
        issues: vec![request.with_send_not_sent()],
        ..VaultState::default()
    });
}

/// A request found open at the start of a look with a send that has no outcome recorded - more
/// sends begun than refusals counted, and no unanswered send marked - was cut before the answer of
/// that send was recorded (or never sent): whether the token server counted it is not known, so it
/// is marked before it is sent again. That holds for a request refused before too: a re-send of it
/// that reached the token server and was cut before its mark was recorded is the one
/// [`IssueRequest::refusals`] alone could not tell (X-MONEY5A-4). The request as the look sends it.
fn unaccounted_for(tokens: &DriveTokens, kept: &IssueRequest) -> IssueRequest {
    if kept.may_have_been_counted() || !kept.has_send_without_outcome() {
        return kept.clone();
    }
    let marked = kept.with_unanswered_send();
    // collapse-ok: the look decides by the marked copy in hand; a mark that is not written is made
    // again by the next look that finds the request open
    let _ = tokens.join(&VaultState {
        issues: vec![marked.clone()],
        ..VaultState::default()
    });
    marked
}

/// Acts on `answer` to `request` of `grant` at `now` (seconds since 1970): the tokens finalized,
/// checked and kept with the grant's new schedule and the request marked done; a refusal recorded
/// (`not_due` moves the schedule, a final one ends the grant, an unsigned request is marked done);
/// a busy server keeps the request for the next try (an error). An answer only a PAID checkout is
/// given - tokens, `not_due`, `key_changed` - clears an end the grant has (the token server
/// approved the checkout again: its restore of a wrong reversal): the grant is revived, and the
/// sentence that said the payment was taken back goes with its end (X-DELTA-MONEY3-1). A final
/// refusal marks the request done too - but for one the token server may have counted that a restore
/// lifts, which stays open ([`kept_for_the_restore`], X-DELTA-MONEY7-2).
fn answered(
    tokens: &DriveTokens,
    grant: &VaultGrant,
    request: &IssueRequest,
    answer: IssueAnswer,
    now: u64,
) -> Result<Sent, TokenError> {
    let done = |grant: Option<VaultGrant>| VaultState {
        grants: grant.into_iter().collect(),
        done: vec![request.id()],
        ..VaultState::default()
    };
    // the grant as the answer of a paid checkout leaves it: its end, when it had one, cleared
    let paid = || {
        let mut revived = grant.clone();
        revived.revive().then_some(revived)
    };
    let scheduled = |schedule: &IssueSchedule| {
        let mut moved = grant.clone();
        moved.revive();
        moved.issued = schedule.issued;
        moved.months = schedule.months;
        moved.next_issue_at = schedule
            .next_issue_at
            .as_ref()
            .and_then(|at| u64::try_from(at.unix()).ok());
        moved
    };
    match answer {
        IssueAnswer::Signed(signed) => {
            if signed.key_id != request.key_id() {
                return Err(TokenError::Protocol(format!(
                    "the token server signed the period tokens with the issuer key {}, not with \
                     {} they were blinded for",
                    signed.key_id,
                    request.key_id()
                )));
            }
            let issued = request.finalize(&signed.signatures)?;
            let mut change = done(Some(scheduled(&signed.schedule)));
            change.tokens.clone_from(&issued);
            tokens.join(&change).map_err(not_kept)?;
            Ok(Sent::Tokens(issued))
        }
        IssueAnswer::Refused(IssueRefusal::NotDue { schedule }) => {
            tokens.join(&done(Some(scheduled(&schedule)))).map_err(not_kept)?;
            Ok(Sent::NotDue)
        }
        IssueAnswer::Refused(IssueRefusal::KeyChanged {
            key_id,
            public_key_pem,
        }) => {
            tokens.join(&done(paid())).map_err(not_kept)?;
            let key = public_key_pem
                .map(|pem| issuer_key_named(&grant.tier, &key_id, pem))
                .transpose()?;
            Ok(Sent::KeyChanged { key_id, key })
        }
        IssueAnswer::Refused(refusal) if refusal.is_final() => {
            let why = ended_words(&refusal);
            let mut ended = grant.clone();
            if !ended.is_ended() {
                // the first end of a grant that lived: a payment taken back and a mandate stopped
                // are asked again later ([`IssueRefusal::is_revivable`])
                ended.end(why.clone(), refusal.is_revivable(), now);
            } else if refusal.is_revivable() {
                // a revivable end asked again and refused again: the next ask is a week on
                ended.asked_again(now);
            } else {
                // asked again, and the token server says a final word no restore lifts (a wrong
                // key, a checkout gone, every month issued): the end is final from now on - a new
                // end, which wins over the one every vault holds
                ended.revive();
                ended.end(why.clone(), false, now);
            }
            // The request is closed with the answer - unless the token server may have counted it
            // and the refusal is one its restore lifts: then it stays kept, with its blindings, for
            // the restore's replay (X-DELTA-MONEY7-2).
            let change = if kept_for_the_restore(&refusal, request, &ended, now) {
                VaultState {
                    grants: vec![ended],
                    ..VaultState::default()
                }
            } else {
                done(Some(ended))
            };
            tokens.join(&change).map_err(not_kept)?;
            Ok(Sent::Ended(why))
        }
        // About the request, not the checkout (a proxy that empties a POST body, a server that
        // fails inside its signing): the grant stays as it is, its issue key and the kept request
        // with it, and the same request goes again at the next look (X-DELTA-AZDRIVE-MONEY-4) -
        // [`REFUSALS_BEFORE_A_NEW_REQUEST`] times in a row with the same word: then the request is
        // given up, the token server having signed and counted nothing, and the next look blinds a
        // new one (X-DELTA-MONEY2-10). The count is the request's, kept in every vault.
        IssueAnswer::Refused(refusal) if refusal.is_about_the_request() => {
            let counted = request.refused_with_word(refusal.as_str());
            let times = counted.refused_as(refusal.as_str());
            if times >= REFUSALS_BEFORE_A_NEW_REQUEST {
                // An earlier send of it ended without an answer: the token server may have signed
                // and counted it, and a refusal of a mangled body proves nothing of the one that
                // arrived intact. Not given up - kept open for its replay, sent once per look -
                // and nothing to write: what is known of it is in the vaults (X-DELTA-MONEY5-8).
                if counted.may_have_been_counted() {
                    return Ok(Sent::Parked(format!(
                        "the token server refused the request {times} times as {}, but an earlier \
                         try of it may have been counted: it is kept for its replay and a new one \
                         is blinded beside it",
                        refusal.as_str()
                    )));
                }
                tokens.join(&done(None)).map_err(not_kept)?;
                return Ok(Sent::GivenUp(format!(
                    "the token server refused the request {times} times as {}: a new one is \
                     blinded",
                    refusal.as_str()
                )));
            }
            let mut asked = grant.clone();
            if asked.is_ended() {
                // an end asked again counts as asked: the next ask is a week on
                asked.asked_again(now);
            }
            tokens
                .join(&VaultState {
                    grants: if asked.is_ended() {
                        vec![asked]
                    } else {
                        Vec::new()
                    },
                    issues: vec![counted],
                    ..VaultState::default()
                })
                .map_err(not_kept)?;
            Err(TokenError::answered(
                refusal.status(),
                refusal.as_str(),
                "the token server did not take the request for the month: the months stay kept \
                 and the request goes again at the next look - update the app if this goes on",
                None,
                None,
            ))
        }
        IssueAnswer::Refused(refusal) => Err(TokenError::answered(
            refusal.status(),
            refusal.as_str(),
            "the token server could not issue the month now",
            None,
            None,
        )),
    }
}

/// Whether the request that drew the final refusal `refusal` stays kept - not marked done - with
/// the grant `ended` as the refusal leaves it, at `now`: the refusal is one the token server's
/// restore lifts ([`IssueRefusal::is_revivable`]), the token server may have counted the request
/// ([`IssueRequest::may_have_been_counted`]: an earlier send of it ended without an answer, or
/// without an outcome on record) and the end's window is still open
/// ([`VaultGrant::revive_pending`]).
///
/// The token server answers `not_paid` BEFORE it looks for an earlier answer to the same request
/// (the replay), so the refusal says nothing about a request it counted: the signatures are held
/// under the request's hash, and no other request can fetch them - a fresh request for the month
/// is `already_issued` once the restore comes. Closing the request on the refusal, as every final
/// refusal of an uncounted one does, lost the month it counted (X-DELTA-MONEY7-2). The request is
/// asked again on the weekly gate of the end ([`VaultGrant::waits_for_next_ask`]) and closed by the
/// answer of the first ask after the window - the signatures, when the restore came, or the
/// refusal, once more; its blindings are in the vaults until then and nothing else removes them
/// ([`VaultState::join`] drops a request only when its id is in `done`). A request the token server
/// cannot have counted - one made and sent once, refused - is closed as before.
#[must_use]
fn kept_for_the_restore(
    refusal: &IssueRefusal,
    request: &IssueRequest,
    ended: &VaultGrant,
    now: u64,
) -> bool {
    refusal.is_revivable() && request.may_have_been_counted() && ended.revive_pending(now)
}

/// A request or tokens the vaults did not keep.
fn not_kept(e: CloudError) -> TokenError {
    TokenError::Config(format!(
        "The period tokens' issue request or tokens could not be kept: {e}"
    ))
}

/// The issuer key of `tier` the token server lists (`key_id`, when one is named).
fn issuer_key(
    server: &TokenServer<'_>,
    tier: &str,
    key_id: Option<&str>,
) -> Result<IssuerKey, TokenError> {
    server
        .issuer_keys()?
        .into_iter()
        .find(|key| key.tier == tier && key_id.is_none_or(|id| key.key_id == id))
        .ok_or_else(|| {
            TokenError::Protocol(format!(
                "the token server names no issuer key {} for {tier}",
                key_id.unwrap_or_default()
            ))
        })
}

/// The issuer key `key_id` (`<tier>/<year>`) of `tier` with `public_key_pem`, as a
/// `key_changed` answer names it.
fn issuer_key_named(
    tier: &str,
    key_id: &str,
    public_key_pem: String,
) -> Result<IssuerKey, TokenError> {
    let year = key_id
        .rsplit_once('/')
        .filter(|(named, _)| *named == tier)
        .and_then(|(_, year)| year.parse::<u32>().ok())
        .ok_or_else(|| {
            TokenError::Protocol(format!(
                "the token server named the issuer key {key_id:?}, which is none of {tier}"
            ))
        })?;
    Ok(IssuerKey {
        tier: tier.to_string(),
        year,
        key_id: key_id.to_string(),
        public_key_pem,
    })
}

// ==== Redeeming ====

/// How long before a drive's period ends its next month is bought: a week (a redemption adds
/// 30 days to the end - to tomorrow's start for a lapsed drive - so nothing is lost by it).
pub const REDEEM_AHEAD_SECS: u64 = 7 * 86_400;

/// The least a drive's first look waits after its payment was claimed: ten minutes.
pub const FIRST_LOOK_MIN_SECS: u64 = 600;
/// The most it waits: six hours (the period is looked at a week ahead, and a drive stays
/// writable for two weeks past its end, so nothing is lost by it).
pub const FIRST_LOOK_MAX_SECS: u64 = 6 * 3600;

/// The wait before the first look at a drive whose payment was just claimed: `random` (any 64
/// bits) spread over [`FIRST_LOOK_MIN_SECS`] to [`FIRST_LOOK_MAX_SECS`].
///
/// The checkout's polls and its issue come from the buyer's address in the very second the
/// payment is claimed; a look at the DRIVE (its status, a redemption) from the same address in
/// the next second would tie the payer to the drive by timing, although the tokens are blind
/// (ENT27 n50). A random wait takes the tie away.
#[must_use]
pub fn first_look_delay_from(random: u64) -> u64 {
    FIRST_LOOK_MIN_SECS + random % (FIRST_LOOK_MAX_SECS - FIRST_LOOK_MIN_SECS + 1)
}

/// [`first_look_delay_from`] the OS random source; the longest wait when it gives none (a wait
/// that is too short ties the payer to the drive, one that is too long costs nothing).
#[must_use]
pub fn first_look_delay() -> u64 {
    let mut bytes = [0_u8; 8];
    match getrandom::getrandom(&mut bytes) {
        Ok(()) => first_look_delay_from(u64::from_le_bytes(bytes)),
        Err(_) => FIRST_LOOK_MAX_SECS,
    }
}

/// The most tokens one look redeems and the most months it issues: more than any period needs
/// at once (a lapsed drive is bought a month from tomorrow, one token at a time).
pub(crate) const MAX_ROUNDS: usize = 2 * MAX_BLINDED + 2;

/// What [`redeem_due`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redeemed {
    /// No period token of the drive's tier is kept for it, and no grant has a month due.
    Nothing,
    /// The period ends more than [`REDEEM_AHEAD_SECS`] from now (or the token server named no
    /// end, in seconds since 1970): the tokens wait.
    NotDue { period_until: Option<u64> },
    /// `count` tokens bought a month each (used or useless ones were spent on the way); the
    /// period now ends at `period_until`.
    Extended {
        count: usize,
        period_until: Option<u64>,
    },
    /// The drive is banned: it cannot use a month, so none is bought (the tokens stay).
    Banned,
    /// Nothing bought this time: why (no answer, a refusal, no session of the drive, the
    /// vaults). The tokens stay for the next try.
    Kept(String),
}

/// The drive is in good standing as its status says: the only state a month is bought in. A
/// banned drive has none ([`Active::of`]).
#[derive(Debug, Clone, Copy)]
pub struct Active<'a> {
    status: &'a DriveStatus,
}

impl<'a> Active<'a> {
    /// `status` when the drive is not banned.
    #[must_use]
    pub fn of(status: &'a DriveStatus) -> Option<Active<'a>> {
        status.ban.is_none().then_some(Active { status })
    }

    /// Its tier (`100GB`; empty when the token server named none).
    #[must_use]
    pub fn tier(&self) -> &'a str {
        self.status.tier.as_deref().unwrap_or_default()
    }

    /// Paid until, in seconds since 1970.
    #[must_use]
    pub fn period_until(&self) -> Option<u64> {
        self.status.period_until
    }
}

/// Buys `tokens`' drive its next month when its period nears its end: under the drive's lock,
/// with its newest drive token ([`SharedKeyring::with_drive_token`]), the period's end is asked
/// (`GET /v1/drives/{id}`) and, within [`REDEEM_AHEAD_SECS`] of `now`, the oldest kept token of
/// the drive's tier redeemed (`POST /v1/drives/{id}/redeem`) and spent in the vaults - again
/// until the end is far enough. A drive that holds no token then gets the next month of a grant
/// whose month is due ([`issue_next`]). A token the server calls used or useless is spent and
/// the next one tried. Asks nothing when nothing is kept for the drive.
#[must_use]
pub fn redeem_due(
    server: &TokenServer<'_>,
    shared: &SharedKeyring,
    tokens: &DriveTokens,
    now: u64,
) -> Redeemed {
    let kept = match tokens.state() {
        Ok(kept) => kept,
        Err(e) => return Redeemed::Kept(e.to_string()),
    };
    if !holds_months(&kept) && !asks_again(&kept, now) {
        return Redeemed::Nothing;
    }
    let drive_id = tokens.drive_id();
    shared
        .with_drive_token(drive_id, |token| match server.drive_status(drive_id, token) {
            Ok(status) => match Active::of(&status) {
                Some(active) => redeem_with(server, tokens, token, active, now),
                None => Redeemed::Banned,
            },
            Err(e) => Redeemed::Kept(e.to_string()),
        })
        .unwrap_or_else(|e| Redeemed::Kept(e.to_string()))
}

/// Whether a vault holds anything a month can come from: a token, or a grant a month can still
/// come from ([`brings_months`]).
pub(crate) fn holds_months(state: &VaultState) -> bool {
    !state.tokens.is_empty() || state.grants.iter().any(|g| brings_months(state, g))
}

/// Whether a grant of `state` was ended because a payment was taken back (or the mandate it rides
/// on stopped for it) and is due to be asked again at `now` ([`VaultGrant::revive_due`]): the token
/// server's restore of a wrong reversal approves the checkout again, and this is how a look learns
/// it (X-DELTA-MONEY3-1, X-DELTA-MONEY6-1). Not a month held: the reminders of an unpaid drive go
/// on until one comes.
pub(crate) fn asks_again(state: &VaultState, now: u64) -> bool {
    state
        .grants
        .iter()
        .any(|g| g.revive_due(now) || waits_for_its_last_ask(state, g, now))
}

/// Whether the window of `grant`'s revivable end is over and a request of it is still open: the one
/// the token server may have counted, which a refusal at the weekly asks kept for the restore
/// ([`kept_for_the_restore`]). The first look after the window asks it once more and its answer
/// closes it - the signatures, if the restore came after the last ask, or the refusal -, so a request
/// does not outlive the window for ever (X-DELTA-MONEY7-2).
fn waits_for_its_last_ask(state: &VaultState, grant: &VaultGrant, now: u64) -> bool {
    grant.waits_for_restore()
        && !grant.revive_pending(now)
        && !state.open_issues(&grant.checkout_id).is_empty()
}

/// Whether a month can still come from `grant`: it is open, or a request of it waits for its
/// answer - also when another device ended the grant meanwhile (AZ-P17, see [`issue_next`]). Not
/// when the end is one a restore lifts: the grant waits for the restore, its open request with it
/// ([`kept_for_the_restore`]), and no month is on its way before it - a drive's reminders go on
/// ([`asks_again`] is the weekly look that finds the restore).
fn brings_months(state: &VaultState, grant: &VaultGrant) -> bool {
    grant.is_open()
        || (!grant.waits_for_restore() && !state.open_issues(&grant.checkout_id).is_empty())
}

/// The grant a month buys was changed by the token server (a redemption, a voucher): the
/// drive's credentials may be read-only ones from before. [`crate::AzlinAccount::apply`] takes it
/// and refreshes them before the next request; nothing else can make it, so a month bought is
/// never followed by writes the node refuses.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "the drive must refresh its credentials: AzlinAccount::apply"]
pub struct GrantChanged {
    drive_id: String,
}

impl GrantChanged {
    /// The grant of `drive_id` changed (a voucher's answer, a redemption).
    pub(crate) fn of(drive_id: &str) -> GrantChanged {
        GrantChanged {
            drive_id: drive_id.to_string(),
        }
    }

    #[must_use]
    pub fn drive_id(&self) -> &str {
        &self.drive_id
    }
}

/// A voucher `code` on `drive_id` (`POST /v1/vouchers/redeem`): under the drive's lock with its
/// newest drive token, named by an idempotency key the keyring's outbox keeps until a final
/// answer came - a lost answer is asked again with the same key and answers the same days, not
/// "not valid". The outbox names the code only by its hash (the code is a bearer secret). The
/// answer's [`GrantChanged`] goes to the drive.
///
/// # Errors
///
/// The outer one: the drive's lock or its session in the keyring; the inner one: the token
/// server's answer.
pub fn redeem_voucher_on_drive(
    server: &TokenServer<'_>,
    shared: &SharedKeyring,
    drive_id: &str,
    code: &str,
) -> CloudResult<Result<crate::token::VoucherRedeemed, TokenError>> {
    let named = hex(&blake3_256(code.trim().as_bytes())[..8]);
    shared.with_drive_token(drive_id, |token| {
        shared.outbox().send(
            azlin_contract::IdempotentScope::Voucher,
            drive_id,
            &named,
            |key| server.redeem_voucher(code, Some((drive_id, token)), "", key),
        )
    })
}

/// A voucher's answer for a new drive, and the outbox call that asked for it, still OPEN: the
/// call is closed by [`VoucherAnswer::stored`] once the caller has the answer's drive - its first
/// drive token - in the keyring. Until then a repeat carries the same key and gets the same drive
/// again (its token rotated once more): a keyring that refused the write, or a process that died
/// between the answer and the write, loses neither the voucher nor the drive (AZ-P15; a
/// pick-up's claim keeps its call open the same way).
#[derive(Debug)]
#[must_use = "the call stays open until the drive is stored: close it with `stored`"]
pub struct VoucherAnswer {
    redeemed: crate::token::VoucherRedeemed,
    call: Option<crate::outbox::OpenCall>,
}

impl VoucherAnswer {
    /// What the token server answered.
    #[must_use]
    pub fn redeemed(&self) -> &crate::token::VoucherRedeemed {
        &self.redeemed
    }

    /// The drive is in the keyring: the call is closed, and the answer is the caller's.
    pub fn stored(self) -> crate::token::VoucherRedeemed {
        if let Some(call) = self.call {
            call.close();
        }
        self.redeemed
    }

    /// The answer, the call left open: the drive is not stored (yet), and a repeat of the same
    /// voucher asks for it again.
    pub fn unstored(self) -> crate::token::VoucherRedeemed {
        self.redeemed
    }
}

/// A voucher `code` that makes a new drive of `tier` (`POST /v1/vouchers/redeem` without a
/// drive), named by an idempotency key the keyring's outbox keeps until the drive is STORED
/// ([`VoucherAnswer::stored`]), not merely answered: a lost answer - or one the keyring did not
/// take - is asked again with the same key and answers the same drive (its token rotated once
/// more), not "not valid" - the voucher is spent by then. A refusal that will not change closes
/// the call; an answer that holds days and no drive needs no storing and closes it too. The
/// outbox names the code only by its hash.
///
/// # Errors
///
/// The token server's refusal, no answer, or no random source for a new key.
pub fn redeem_voucher_for_new_drive(
    server: &TokenServer<'_>,
    shared: &SharedKeyring,
    code: &str,
    tier: &str,
) -> Result<VoucherAnswer, TokenError> {
    let hash = voucher_hash(code);
    let outbox = shared.outbox();
    let scope = azlin_contract::IdempotentScope::Voucher;
    // One note per voucher, named by its code alone: a second voucher does not take its note away, and one
    // whose answer was lost is asked again with its key, whatever size the dialog shows by now. The token
    // server knows the request by the key and the code: a drive it made already is answered whatever size is
    // asked for, and a request that never reached it makes the one chosen now.
    let old = outbox.pending(scope, NEW_DRIVE).map(|(_, words)| words);
    let call = match old.filter(|words| words.split(' ').next() == Some(hash.as_str())) {
        // The one note for every voucher that versions before kept: `<hash> <tier>`.
        Some(words) => outbox.open(scope, NEW_DRIVE, &words)?,
        None => outbox.open(scope, &voucher_note(code), "")?,
    };
    if let Err(why) = call.kept() {
        return Err(TokenError::Config(format!(
            "The voucher is not sent: the note that would keep its key for a retry could not be written \
             ({why}), and a retry with another key would find it spent."
        )));
    }
    match server.redeem_voucher(code, None, tier, call.key()) {
        Ok(redeemed @ crate::token::VoucherRedeemed::NewDrive(_)) => Ok(VoucherAnswer {
            redeemed,
            call: Some(call),
        }),
        // Days, no drive: nothing to store.
        Ok(redeemed) => {
            call.close();
            Ok(VoucherAnswer {
                redeemed,
                call: None,
            })
        }
        Err(e) => {
            if crate::outbox::is_final_error(&e) {
                call.close();
            }
            Err(e)
        }
    }
}

/// A voucher as the outbox names it: never the code itself.
fn voucher_hash(code: &str) -> String {
    hex(&blake3_256(code.trim().as_bytes())[..8])
}

/// The outbox's note of the voucher `code` that makes a new drive.
pub(crate) fn voucher_note(code: &str) -> String {
    format!("{NEW_DRIVE}-{}", voucher_hash(code))
}

/// The outbox's name for the drive a call makes (a voucher's new drive): no drive id exists yet.
const NEW_DRIVE: &str = "new-drive";

/// What a look at a drive found ([`look_at_drive`]).
#[derive(Debug, PartialEq, Eq)]
pub struct Look {
    /// The drive as the token server keeps it (after a redemption: with the new end); `None`
    /// when it could not be asked.
    pub status: Option<DriveStatus>,
    pub redeemed: Redeemed,
    /// The drive's members this device had not seen at its last look (D42: a new device, or
    /// [`crate::token::RECOVERY_MEMBER`] for a use of the recovery code), never itself; none at
    /// the first look, which learns them ([`PeriodTokenStore::see_members`]).
    pub new_members: Vec<String>,
    /// A month was bought: the drive's credentials must follow ([`crate::AzlinAccount::apply`]).
    pub grant_changed: Option<GrantChanged>,
}

/// A look at `tokens`' drive: under the drive's lock with its newest drive token, its status
/// (`GET /v1/drives/{id}`: the period, a pending recovery-key lockdown, the members, a ban)
/// whether or not anything is kept for it, the members it had not seen (kept in `store`), and -
/// with tokens or a grant kept, the period due and the drive in good standing - [`redeem_due`]'s
/// redemption in the same look.
#[must_use]
pub fn look_at_drive(
    server: &TokenServer<'_>,
    shared: &SharedKeyring,
    store: &PeriodTokenStore,
    tokens: &DriveTokens,
    now: u64,
) -> Look {
    let drive_id = tokens.drive_id();
    let kept = tokens.state();
    let looked = shared.with_drive_token(drive_id, |token| {
        let mut status = match server.drive_status(drive_id, token) {
            Ok(status) => status,
            Err(e) => {
                return Look {
                    status: None,
                    redeemed: Redeemed::Kept(e.to_string()),
                    new_members: Vec::new(),
                    grant_changed: None,
                }
            }
        };
        let redeemed = match (&kept, Active::of(&status)) {
            (Err(e), _) => Redeemed::Kept(e.to_string()),
            (Ok(kept), _) if !holds_months(kept) && !asks_again(kept, now) => Redeemed::Nothing,
            (Ok(_), None) => Redeemed::Banned,
            (Ok(_), Some(active)) => redeem_with(server, tokens, token, active, now),
        };
        let grant_changed = match &redeemed {
            Redeemed::Extended { period_until, .. } => {
                if let Some(until) = period_until {
                    status.period_until = Some(*until);
                }
                Some(GrantChanged::of(drive_id))
            }
            _ => None,
        };
        // A members file that cannot be written names them again at the next look.
        let new_members = store.see_members(drive_id, &status).unwrap_or_default();
        Look {
            status: Some(status),
            redeemed,
            new_members,
            grant_changed,
        }
    });
    looked.unwrap_or_else(|e| Look {
        status: None,
        redeemed: Redeemed::Kept(e.to_string()),
        new_members: Vec::new(),
        grant_changed: None,
    })
}

/// How many tokens one look may find refused on a word that may be the server's fault - a lost
/// issuer key, a year set wrong ([`Doubt`]) - before it stops asking: more than that is the
/// server's state, not the tokens', and each question costs a request.
pub(crate) const DOUBTS_PER_LOOK: usize = 3;

/// Whether `token`, refused on the doubt `doubt`, is as expired on this computer's own clock as
/// the token server says: the doubt is the issuer YEAR's (`token_expired`) and the token's year
/// is more than [`azlin_contract::TOKEN_VALID_YEARS`] behind the year `now` (seconds since 1970)
/// is in ([`azlin_contract::token_years_over`], the rule the token server's redeem asks). Two
/// clocks that agree - not a token server whose issuer year is set wrong: the refusal is the
/// token's, and the token may go without another token to show it. A clock that cannot be read as
/// a year (never) says nothing.
pub(crate) fn known_expired(doubt: Doubt, token: &PeriodToken, now: u64) -> bool {
    let this_year = azul_storage::time::iso8601(now)
        .get(..4)
        .and_then(|year| year.parse::<u32>().ok());
    doubt == Doubt::IssuerYear
        && this_year.is_some_and(|year| azlin_contract::token_years_over(token.year, year))
}

/// The tokens of `doubted` - refused on a word that may be the server's fault, and kept - that
/// the server's taking of `redeemed` shows really bad ([`Doubt::is_settled_by`]) are spent in the
/// vaults and leave `doubted`; the rest stay, for the next look.
pub(crate) fn spend_settled(
    tokens: &DriveTokens,
    doubted: &mut Vec<(PeriodToken, Doubt)>,
    redeemed: &PeriodToken,
) {
    let (bad, kept): (Vec<_>, Vec<_>) = std::mem::take(doubted)
        .into_iter()
        .partition(|(token, doubt)| doubt.is_settled_by(token, redeemed));
    *doubted = kept;
    for (token, _) in bad {
        // A token not marked spent is refused again at the next look and settled then.
        let _ = tokens.spend(&token.nonce);
    }
}

/// [`redeem_due`] with the drive token `token` and the drive in good standing `active`, the
/// drive's lock held: while the period is due, the oldest unspent token of the drive's tier is
/// redeemed; with none left, the next month of a grant of the tier whose month is due is issued
/// first. A token refused on a word that may be the server's fault ([`Doubt`]) is NOT spent: the
/// next token is tried, and when the server takes one that shows the fault is not its own the
/// refused ones are given up on (AZ-P16); when it takes none, every one stays for the next look.
fn redeem_with(
    server: &TokenServer<'_>,
    tokens: &DriveTokens,
    token: &str,
    active: Active<'_>,
    now: u64,
) -> Redeemed {
    let drive_id = tokens.drive_id();
    let tier = active.tier();
    let mut period_until = active.period_until();
    // A locked drive comes back only to its owner: before the proof nothing is bought (the
    // token server would refuse it, the tokens stay). After it, months pay the time the drive
    // was kept unpaid, up to the day it was locked; the days beyond start when it is back.
    let locked = active.status.archive.as_ref();
    if locked.is_some_and(|a| !a.proven) {
        return Redeemed::Kept(String::from(
            "the drive is locked: its owner proves it is theirs before a month is bought",
        ));
    }
    let pay_through = locked.and_then(|a| u64::try_from(a.pay_through.unix()).ok());
    let due = |until: Option<u64>| match pay_through {
        Some(through) => until.is_none_or(|at| at < through),
        None => until.is_some_and(|at| at <= now.saturating_add(REDEEM_AHEAD_SECS)),
    };
    let mut count = 0;
    // Refused on a word that may be the server's fault, kept unspent; the tokens it took in this
    // look; what the last of the refusals said.
    let mut doubted: Vec<(PeriodToken, Doubt)> = Vec::new();
    let mut taken: Vec<PeriodToken> = Vec::new();
    let mut last_doubt = String::new();
    let mut banned = false;
    let mut failed: Option<String> = None;
    for _ in 0..MAX_ROUNDS {
        if !due(period_until) {
            break;
        }
        let state = match tokens.state() {
            Ok(state) => state,
            Err(e) => {
                failed = Some(e.to_string());
                break;
            }
        };
        // The drive's tier first; then a token of another tier (left from before a change of
        // tier), which the token server credits at its worth - not one a change waits for.
        let changing: Vec<&str> = state
            .grants
            .iter()
            .filter(|g| g.changes_tier())
            .map(|g| g.tier.as_str())
            .collect();
        let not_doubted = |t: &&PeriodToken| !doubted.iter().any(|(d, _)| d.nonce == t.nonce);
        let candidate = state
            .tokens
            .iter()
            .filter(not_doubted)
            .find(|t| tier.is_empty() || t.tier == tier)
            .or_else(|| {
                state
                    .tokens
                    .iter()
                    .filter(not_doubted)
                    .find(|t| !tier.is_empty() && !changing.contains(&t.tier.as_str()))
            })
            .cloned();
        let Some(candidate) = candidate else {
            // none kept: the next month of a grant of this tier, when one is due
            match issue_for(server, tokens, &state, tier, now) {
                Ok(true) => continue,
                Ok(false) => break,
                Err(e) => {
                    failed = Some(e.to_string());
                    break;
                }
            }
        };
        match server.redeem_period_token(drive_id, token, &candidate) {
            Ok(until) => {
                // A token not marked spent is answered again (the same month) and spent then.
                let _ = tokens.spend(&candidate.nonce);
                count += 1;
                period_until = until;
                // The server takes this issuer's tokens: the ones it refused as bad on a word
                // that could have been its own fault are bad.
                spend_settled(tokens, &mut doubted, &candidate);
                taken.push(candidate);
            }
            // The contract says which refusals mean the token can never buy a month
            // (`RedeemRefusal::is_useless`).
            Err(e) if e.is_useless_token() => match e.token_doubt() {
                // Used, or refused on a word that is surely the token's: spent in the vaults.
                None => {
                    let _ = tokens.spend(&candidate.nonce);
                }
                // A token server that lost an issuer key (or verifies with another, or has its
                // year wrong) refuses every token alike, so the first such refusal gives nothing
                // up: the token is kept. Another token of the same issuer taken in this look
                // shows it is really bad (before or after); else all stay (AZ-P16). A token the
                // server calls expired that this computer's own clock calls expired too is bad
                // without another token to show it, and is not a doubt that counts: three of them
                // ahead of a good token would end the look before it (X-DELTA-MONEY2-11).
                Some(doubt) => {
                    last_doubt = e.said();
                    if known_expired(doubt, &candidate, now)
                        || taken.iter().any(|t| doubt.is_settled_by(&candidate, t))
                    {
                        let _ = tokens.spend(&candidate.nonce);
                    } else {
                        doubted.push((candidate, doubt));
                        if doubted.len() >= DOUBTS_PER_LOOK {
                            break;
                        }
                    }
                }
            },
            // The drive is banned (the contract's word, 403): no month can be bought for it, and
            // the token is not at fault - it stays (ENT27 n51).
            Err(e) if e.is_drive_banned() => {
                banned = true;
                break;
            }
            // A recovery-key lockdown is pending: the months wait for its end, said as such.
            Err(e) if e.is_lockdown_pending() => {
                failed = Some(String::from(
                    "a lockdown by recovery key is pending for the drive: its months wait for \
                     its end or its cancel",
                ));
                break;
            }
            Err(e) => {
                failed = Some(e.to_string());
                break;
            }
        }
    }
    if count == 0 && failed.is_none() && !doubted.is_empty() {
        failed = Some(format!(
            "the token server refused {} of the tokens ({}): all are kept for the next look",
            doubted.len(),
            last_doubt
        ));
    }
    if count > 0 {
        Redeemed::Extended {
            count,
            period_until,
        }
    } else if banned {
        Redeemed::Banned
    } else if let Some(why) = failed {
        Redeemed::Kept(why)
    } else if due(period_until) {
        Redeemed::Nothing
    } else {
        Redeemed::NotDue { period_until }
    }
}

/// What [`change_due`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum TierChanged {
    /// No change of tier is bought for the drive (or it happened already).
    Nothing,
    /// The drive is on `tier` now, paid until `period_until`; `credited_days` the days its
    /// remaining period was worth in the new tier. Its credentials must follow.
    Changed {
        tier: String,
        period_until: Option<u64>,
        credited_days: Option<u32>,
        grant: GrantChanged,
    },
    /// A smaller tier is taken at the period's end: from `from` on (seconds since 1970). The
    /// token waits.
    Waits { from: u64 },
    /// The drive's stored bytes do not fit the smaller tier: free `stored - quota` first. The
    /// token waits.
    DoesNotFit { stored: u64, quota: u64 },
    /// The drive is banned: it changes nothing.
    Banned,
    /// Nothing changed this time: why (no answer, no month issued yet, the vaults). Tried again
    /// at the next look.
    Kept(String),
}

/// Moves `tokens`' drive to the tier a checkout bought for it (decision 5): under the drive's
/// lock with its newest drive token, the drive's status is asked and a token of the change's
/// tier - issued first when none is kept - redeemed as a change of tier, with the node's signed
/// count of the drive's bytes (`usage`, asked only while a change is open: HeadBucket's
/// [`azlin_contract::USAGE_PROOF_HEADER`]). The token server takes a bigger tier at once (the
/// remaining days credited) and a smaller one from [`azlin_contract::CHANGE_AHEAD_SECS`] before
/// the period ends, when the node's count fits; until then the token waits unspent. A change
/// the drive already has is marked done.
#[must_use]
pub fn change_due(
    server: &TokenServer<'_>,
    shared: &SharedKeyring,
    tokens: &DriveTokens,
    usage: impl FnOnce() -> Option<String>,
    now: u64,
) -> TierChanged {
    let state = match tokens.state() {
        Ok(state) => state,
        Err(e) => return TierChanged::Kept(e.to_string()),
    };
    let Some(change) = state.grants.iter().find(|g| g.changes_tier()).cloned() else {
        return TierChanged::Nothing;
    };
    let drive_id = tokens.drive_id();
    // asked before the drive's lock: the HeadBucket may refresh the drive's credentials, which
    // spends the drive token under that same lock
    let usage = usage();
    shared
        .with_drive_token(drive_id, |token| {
            let status = match server.drive_status(drive_id, token) {
                Ok(status) => status,
                Err(e) => return TierChanged::Kept(e.to_string()),
            };
            let Some(active) = Active::of(&status) else {
                return TierChanged::Banned;
            };
            if active.tier() == change.tier {
                return match mark_changed(tokens, &change) {
                    Ok(()) => TierChanged::Nothing,
                    Err(why) => TierChanged::Kept(why),
                };
            }
            change_with(server, tokens, token, &change, usage, now)
        })
        .unwrap_or_else(|e| TierChanged::Kept(e.to_string()))
}

fn mark_changed(tokens: &DriveTokens, change: &VaultGrant) -> Result<(), String> {
    let mut done = change.clone();
    done.changed = true;
    tokens.keep_grant(done).map_err(|e| e.to_string())
}

/// [`change_due`] with the drive token `token`, the drive's lock held.
fn change_with(
    server: &TokenServer<'_>,
    tokens: &DriveTokens,
    token: &str,
    change: &VaultGrant,
    usage: Option<String>,
    now: u64,
) -> TierChanged {
    let drive_id = tokens.drive_id();
    // Refused on a word that may be the server's fault, kept unspent (see [`redeem_with`]).
    let mut doubted: Vec<(PeriodToken, Doubt)> = Vec::new();
    for _ in 0..MAX_ROUNDS {
        let candidate = match tokens.unspent(&change.tier) {
            Ok(kept) => kept
                .into_iter()
                .find(|t| !doubted.iter().any(|(d, _)| d.nonce == t.nonce)),
            Err(e) => return TierChanged::Kept(e.to_string()),
        };
        let Some(candidate) = candidate else {
            match issue_next(server, tokens, &change.checkout_id, now) {
                Ok(Issued::Tokens(issued)) if !issued.is_empty() => continue,
                Ok(Issued::Tokens(_) | Issued::NotDue { .. }) if !doubted.is_empty() => {
                    return TierChanged::Kept(format!(
                        "the token server refused the new tier's {} token(s) on a word that may \
                         be its own fault: they are kept for the next look",
                        doubted.len()
                    ))
                }
                Ok(Issued::Tokens(_) | Issued::NotDue { .. }) => {
                    return TierChanged::Kept(String::from("the new tier's first month is not issued yet"))
                }
                Ok(Issued::Ended(why)) => return TierChanged::Kept(why),
                Err(e) => return TierChanged::Kept(e.to_string()),
            }
        };
        match server.redeem_as(drive_id, token, &candidate, Some(usage.clone())) {
            Ok(Ok(answer)) => {
                let _ = tokens.spend(&candidate.nonce);
                spend_settled(tokens, &mut doubted, &candidate);
                if let Err(why) = mark_changed(tokens, change) {
                    return TierChanged::Kept(why);
                }
                return TierChanged::Changed {
                    tier: answer.tier.unwrap_or_else(|| change.tier.clone()),
                    period_until: u64::try_from(answer.period_until.unix()).ok(),
                    credited_days: answer.credited_days,
                    grant: GrantChanged::of(drive_id),
                };
            }
            Ok(Err(RedeemRefusal::ChangeNotDue { from })) => {
                return TierChanged::Waits {
                    from: u64::try_from(from.unix()).unwrap_or(0),
                }
            }
            Ok(Err(RedeemRefusal::DoesNotFit { stored, quota })) => {
                return TierChanged::DoesNotFit {
                    stored: stored.0,
                    quota: quota.0,
                }
            }
            Ok(Err(refused)) if refused.is_useless() => match Doubt::of(&refused) {
                None => {
                    let _ = tokens.spend(&candidate.nonce);
                }
                // Kept: the server may have lost the key of every token of the tier (AZ-P16) -
                // unless this computer's own clock calls the token as expired as the server does.
                Some(doubt) if known_expired(doubt, &candidate, now) => {
                    let _ = tokens.spend(&candidate.nonce);
                }
                Some(doubt) => {
                    doubted.push((candidate, doubt));
                    if doubted.len() >= DOUBTS_PER_LOOK {
                        return TierChanged::Kept(format!(
                            "the token server refused the new tier's tokens as {}: they are \
                             kept for the next look",
                            refused.as_str()
                        ));
                    }
                }
            },
            Ok(Err(RedeemRefusal::StoredBytesRequired)) => {
                return TierChanged::Kept(String::from(
                    "the node's count of the drive's bytes is not known yet: a smaller tier needs it",
                ))
            }
            Ok(Err(refused)) => return TierChanged::Kept(refused.as_str().to_string()),
            // The drive is banned: it changes nothing (the contract's word, ENT27 n51).
            Err(e) if e.is_drive_banned() => return TierChanged::Banned,
            Err(e) if e.is_lockdown_pending() => {
                return TierChanged::Kept(String::from(
                    "a lockdown by recovery key is pending for the drive: the change waits for \
                     its end or its cancel",
                ))
            }
            Err(e) => return TierChanged::Kept(e.to_string()),
        }
    }
    TierChanged::Kept(String::from("no token of the new tier could be redeemed"))
}

/// A reminder of what ends at `at` (seconds since 1970), `days_before` days (or less) ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reminder {
    pub kind: DeadlineKind,
    pub at: u64,
    pub days_before: i64,
}

impl Reminder {
    /// What names it among the reminders said: its deadline and its step.
    fn key(&self) -> String {
        format!("{:?}/{}/{}", self.kind, self.at, self.days_before)
    }
}

/// The reminder due for a drive with `status` at `now`: of the deadlines an unpaid drive meets
/// ([`azlin_contract::expiry`]: the period's end, the drive turning read-only, its lock), the
/// next one within 30, 7 or 1 days, at its nearest step. None while the drive's vaults keep a
/// month for it (`kept`: a token or an open grant - the next look buys it), for a drive without
/// a period, for a banned one (its banner says what ends) and for a locked one (its view says
/// how to get it back).
#[must_use]
pub fn reminder_due(status: &DriveStatus, kept: &VaultState, now: u64) -> Option<Reminder> {
    let until = status.period_until?;
    if holds_months(kept) || status.ban.is_some() || status.locked() {
        return None;
    }
    let now = i64::try_from(now).ok()?;
    let deadline = azlin_contract::expiry(i64::try_from(until).ok()?)
        .into_iter()
        .find(|d| d.at.unix() > now)?;
    let left = deadline.at.unix() - now;
    let days_before = REMIND_BEFORE_DAYS
        .iter()
        .copied()
        .filter(|days| left <= days * 86_400)
        .min()?;
    Some(Reminder {
        kind: deadline.kind,
        at: u64::try_from(deadline.at.unix()).ok()?,
        days_before,
    })
}

/// Issues the next month of the first grant of `tier` (any tier when the server named none)
/// whose month is due or that has a request waiting: whether a token came.
pub(crate) fn issue_for(
    server: &TokenServer<'_>,
    tokens: &DriveTokens,
    state: &VaultState,
    tier: &str,
    now: u64,
) -> Result<bool, TokenError> {
    // A request waiting for its answer is replayed whatever the schedule or an end says.
    let asks = |g: &&VaultGrant| {
        g.may_ask(now) || g.revive_due(now) || !state.open_issues(&g.checkout_id).is_empty()
    };
    let ours = state
        .grants
        .iter()
        .filter(|g| tier.is_empty() || g.tier == tier)
        .filter(asks);
    // A grant of another tier (bought before a change of tier) still brings its months: the
    // token server credits them at their worth. A change's own grant waits for the change.
    let others = state
        .grants
        .iter()
        .filter(|g| !tier.is_empty() && g.tier != tier && !g.changes_tier())
        .filter(asks);
    for grant in ours.chain(others) {
        match issue_next(server, tokens, &grant.checkout_id, now)? {
            Issued::Tokens(issued) if !issued.is_empty() => return Ok(true),
            Issued::Tokens(_) | Issued::NotDue { .. } | Issued::Ended(_) => {}
        }
    }
    Ok(false)
}

// ==== RFC 9474 / RFC 8017 pieces ====

/// SHA-384 of the parts, one after the other (the hash role of azlin-crypto).
fn sha384_parts(parts: &[&[u8]]) -> [u8; HASH_BYTES] {
    let digest = hash_parts(HashAlg::Sha384, parts).bytes;
    let mut hash = [0_u8; HASH_BYTES];
    for (slot, byte) in hash.iter_mut().zip(digest.iter()) {
        *slot = *byte;
    }
    hash
}

/// SHA-384 of the prepared message: the randomizer, then the message.
fn prepared_hash(randomizer: &[u8], message: &str) -> [u8; HASH_BYTES] {
    sha384_parts(&[randomizer, message.as_bytes()])
}

/// MGF1 with SHA-384: `len` bytes of mask from `seed`.
fn mgf1(seed: &[u8], len: usize) -> Vec<u8> {
    let mut mask = Vec::with_capacity(len + HASH_BYTES);
    let mut counter: u32 = 0;
    while mask.len() < len {
        let counter_bytes = counter.to_be_bytes();
        mask.extend_from_slice(&sha384_parts(&[seed, &counter_bytes[..]]));
        counter += 1;
    }
    mask.truncate(len);
    mask
}

/// EMSA-PSS-ENCODE (RFC 8017 §9.1.1) of the hash `m_hash` into `em_bits` bits with `salt`.
fn emsa_pss_encode(m_hash: &[u8], em_bits: usize, salt: &[u8]) -> Result<Vec<u8>, TokenError> {
    let em_len = em_bits.div_ceil(8);
    if em_len < HASH_BYTES + salt.len() + 2 {
        return Err(TokenError::Protocol(String::from(
            "the issuer key is too short for a period token",
        )));
    }
    let zeros = [0_u8; 8];
    let h = sha384_parts(&[&zeros[..], m_hash, salt]);
    let db_len = em_len - HASH_BYTES - 1;
    let mut em = vec![0_u8; db_len];
    em[db_len - salt.len() - 1] = 0x01;
    em[db_len - salt.len()..].copy_from_slice(salt);
    for (byte, mask) in em.iter_mut().zip(mgf1(&h, db_len)) {
        *byte ^= mask;
    }
    em[0] &= 0xff_u8 >> (8 * em_len - em_bits);
    em.extend_from_slice(&h);
    em.push(0xbc);
    Ok(em)
}

/// The salt of the encoded message `em` of `em_bits` bits: the last [`HASH_BYTES`] bytes of its
/// data block once the mask is taken off. `None` for a message that cannot be one (a wrong
/// length, no trailer byte).
fn pss_salt(em: &[u8], em_bits: usize) -> Option<Vec<u8>> {
    let em_len = em_bits.div_ceil(8);
    if em.len() != em_len || em_len < 2 * HASH_BYTES + 2 || em.last() != Some(&0xbc) {
        return None;
    }
    let db_len = em_len - HASH_BYTES - 1;
    let (masked, rest) = em.split_at(db_len);
    let h = rest.get(..HASH_BYTES)?;
    let mut block = masked.to_vec();
    for (byte, mask) in block.iter_mut().zip(mgf1(h, db_len)) {
        *byte ^= mask;
    }
    block.get(db_len - HASH_BYTES..).map(<[u8]>::to_vec)
}

/// `a^-1 mod n`, when `a` and `n` are coprime.
fn inverse(a: &BigUint, n: &BigUint) -> Option<BigUint> {
    a.mod_inverse(n).and_then(|inverse| inverse.to_biguint())
}

/// A random number in `[1, n)` (32 bytes more than `n` reduced: no measurable bias).
fn random_below(n: &BigUint) -> Result<BigUint, TokenError> {
    loop {
        let mut bytes = vec![0_u8; n.bits().div_ceil(8) + 32];
        getrandom::getrandom(&mut bytes).map_err(|_| no_random())?;
        let r = BigUint::from_bytes_be(&bytes) % n;
        if r.bits() > 0 {
            return Ok(r);
        }
    }
}

fn random<const N: usize>() -> Result<[u8; N], TokenError> {
    let mut bytes = [0_u8; N];
    getrandom::getrandom(&mut bytes).map_err(|_| no_random())?;
    Ok(bytes)
}

fn no_random() -> TokenError {
    TokenError::Config(String::from(
        "This computer's random source does not answer: no period token can be made.",
    ))
}

/// `value` big-endian in `size` bytes.
fn pad(value: &BigUint, size: usize) -> Vec<u8> {
    let bytes = value.to_bytes_be();
    let mut out = vec![0_u8; size.saturating_sub(bytes.len())];
    out.extend_from_slice(&bytes);
    out
}

/// Lowercase hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The `N` bytes of hex text (either case); `None` for anything else.
pub(crate) fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.as_bytes();
    if text.len() != N * 2 {
        return None;
    }
    let digit = |c: u8| char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok());
    let mut out = [0u8; N];
    for (byte, pair) in out.iter_mut().zip(text.chunks(2)) {
        *byte = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

// ==== The tokens a device keeps ====

/// The period tokens a device keeps, in one folder (readable by this user only): each drive's
/// vault on this computer (`<dir>/<drive id>.json`, [`LocalVault`]), the members it saw, and -
/// from an older version - the issue requests it kept per checkout (`<dir>/issues/`). A drive's
/// tokens are reached through [`PeriodTokenStore::for_drive`] (here and in the drive) or, for a
/// drive whose key this device does not hold, [`PeriodTokenStore::on_this_device`].
#[derive(Debug, Clone)]
pub struct PeriodTokenStore {
    dir: PathBuf,
    /// What seals each drive's vault files; none: plain JSON ([`PeriodTokenStore::new`]).
    #[cfg(feature = "encryption")]
    seal: Option<crate::vault::VaultSeal>,
}

impl PeriodTokenStore {
    /// The tokens in `dir` (made, 0700 on Unix, on the first write), kept as plain JSON. An app
    /// that ships keeps them sealed ([`PeriodTokenStore::sealed`]).
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> PeriodTokenStore {
        PeriodTokenStore {
            dir: dir.into(),
            #[cfg(feature = "encryption")]
            seal: None,
        }
    }

    /// The tokens in `dir`, each drive's vault SEALED under a random key `keyring` holds (AZ-K13):
    /// the issue keys - bearers for months a customer paid for - and the period tokens are
    /// ciphertext on disk, and a keyring that cannot give the key refuses
    /// ([`CloudError::Keyring`]) instead of the vault being written in the clear. A vault
    /// written before is read as it is and sealed by the next change.
    #[cfg(feature = "encryption")]
    #[must_use]
    pub fn sealed(
        dir: impl Into<PathBuf>,
        keyring: crate::shared::SharedKeyring,
    ) -> PeriodTokenStore {
        PeriodTokenStore {
            dir: dir.into(),
            seal: Some(crate::vault::VaultSeal::new(keyring)),
        }
    }

    /// The same folder through another keyring over the same entries - a background job's, which
    /// never prompts. A store that keeps plain JSON stays as it is.
    #[cfg(feature = "encryption")]
    #[must_use]
    pub fn through(&self, keyring: crate::shared::SharedKeyring) -> PeriodTokenStore {
        PeriodTokenStore {
            dir: self.dir.clone(),
            seal: self.seal.as_ref().map(|seal| seal.through(keyring)),
        }
    }

    /// Whether the vaults of this store are sealed.
    #[cfg(feature = "encryption")]
    #[must_use]
    pub fn is_sealed(&self) -> bool {
        self.seal.is_some()
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file of `drive_id`'s vault on this computer; refused for an id that is no drive id
    /// (it would name another path).
    pub fn path_of(&self, drive_id: &str) -> CloudResult<PathBuf> {
        Ok(self.dir.join(format!("{}.json", check_id(drive_id)?)))
    }

    /// `drive_id`'s vault on this computer.
    pub fn local(&self, drive_id: &str) -> CloudResult<LocalVault> {
        let vault = LocalVault::new(&self.dir, self.path_of(drive_id)?, drive_id);
        #[cfg(feature = "encryption")]
        let vault = match &self.seal {
            Some(seal) => vault.sealed(seal.clone()),
            None => vault,
        };
        Ok(vault)
    }

    /// The file of the members `drive_id`'s status named at the last look.
    fn members_path(&self, drive_id: &str) -> CloudResult<PathBuf> {
        Ok(self
            .dir
            .join(format!("{}.members.json", check_id(drive_id)?)))
    }

    /// The file of the reminders already said for `drive_id`.
    fn reminders_path(&self, drive_id: &str) -> CloudResult<PathBuf> {
        Ok(self
            .dir
            .join(format!("{}.reminders.json", check_id(drive_id)?)))
    }

    /// Everything this computer keeps of `drive_id` in the folder: its vault and the copy of it,
    /// the lock a change of them is made under, the members it saw and the reminders it said.
    /// None for an id that is no drive id. (The issue requests an older version kept per
    /// checkout belong to a checkout, not to a drive, and are not these.)
    #[must_use]
    pub fn files_of(&self, drive_id: &str) -> Vec<PathBuf> {
        let (Ok(local), Ok(members), Ok(reminders)) = (
            self.local(drive_id),
            self.members_path(drive_id),
            self.reminders_path(drive_id),
        ) else {
            return Vec::new();
        };
        let mut files = local.files();
        files.push(members);
        files.push(reminders);
        files
    }

    /// `drive`'s period tokens, kept on this computer and in the drive itself (encrypted with
    /// its key): any device of the drive that holds the key redeems them and issues its next
    /// months, whichever looks first. Tokens this computer kept before are joined into the
    /// drive at the first look.
    ///
    /// # Errors
    ///
    /// An id that is no drive id.
    #[cfg(feature = "encryption")]
    pub fn for_drive(&self, drive: &crate::vault::UnlockedDrive) -> CloudResult<DriveTokens> {
        let local = self.local(drive.drive_id())?;
        let in_drive: std::sync::Arc<dyn TokenVault> =
            std::sync::Arc::new(crate::vault::DriveVault::new(drive));
        Ok(DriveTokens::new(drive.drive_id(), local, Some(in_drive)))
    }

    /// `drive_id`'s period tokens kept on this computer only: for a drive this device holds no
    /// key of (a plain drive, one waiting for its join code). No other device can redeem them -
    /// a drive with its key here goes through [`Self::for_drive`].
    ///
    /// # Errors
    ///
    /// An id that is no drive id.
    pub fn on_this_device(&self, drive_id: &str) -> CloudResult<DriveTokens> {
        Ok(DriveTokens::new(drive_id, self.local(drive_id)?, None))
    }

    /// [`Self::on_this_device`] for a drive whose vault could not be had because `why`: what a
    /// change that is joined says of it ([`crate::vault::Kept`]) - a paid grant waits for the
    /// drive's vault in the keyring instead of being erased on the strength of this computer's.
    ///
    /// # Errors
    ///
    /// An id that is no drive id.
    pub fn on_this_device_because(&self, drive_id: &str, why: NoVault) -> CloudResult<DriveTokens> {
        Ok(DriveTokens::without_drive_vault(
            drive_id,
            self.local(drive_id)?,
            why,
        ))
    }

    /// `drive_id`'s tokens on this computer not spent, oldest first.
    pub fn tokens(&self, drive_id: &str) -> CloudResult<Vec<PeriodToken>> {
        Ok(self.local(drive_id)?.read()?.tokens)
    }

    /// Adds `tokens` to `drive_id`'s on this computer (each nonce once); how many it keeps then.
    pub fn add(&self, drive_id: &str, tokens: &[PeriodToken]) -> CloudResult<usize> {
        let kept = self.local(drive_id)?.join(&VaultState::with_tokens(tokens))?;
        Ok(kept.tokens.len())
    }

    /// Spends `drive_id`'s token with `nonce` on this computer (redeemed, or refused as used);
    /// whether it was kept unspent.
    pub fn remove(&self, drive_id: &str, nonce: &str) -> CloudResult<bool> {
        let local = self.local(drive_id)?;
        let was = local.read()?.tokens.iter().any(|t| t.nonce == nonce);
        local.join(&VaultState::with_spent(nonce))?;
        Ok(was)
    }

    /// Where an older version kept the checkout `checkout_id`'s issue request
    /// (`<dir>/issues/<id>.json`).
    pub fn issue_request_path(&self, checkout_id: &str) -> CloudResult<PathBuf> {
        Ok(self
            .dir
            .join("issues")
            .join(format!("{}.json", check_id(checkout_id)?)))
    }

    /// The issue request an older version kept for the checkout `checkout_id`; none without
    /// one (or of another format). It moves into the drive's vaults when its checkout's grant
    /// does ([`crate::pending::finish`]).
    pub fn issue_request(&self, checkout_id: &str) -> CloudResult<Option<IssueRequest>> {
        let path = self.issue_request_path(checkout_id)?;
        Ok(read_json::<IssueRequest>(&path)?
            .filter(|request| request.format == ISSUE_REQUEST_FORMAT))
    }

    /// Forgets the issue request an older version kept for `checkout_id` (it is in the drive's
    /// vaults now).
    pub fn forget_issue_request(&self, checkout_id: &str) -> CloudResult<()> {
        let path = self.issue_request_path(checkout_id)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context(path.display()),
        }
    }

    /// The members of `status` this device had not seen at its last look at `drive_id`, without
    /// itself (`status.you`); none the first time, which learns them. What it saw is kept in
    /// `<dir>/<drive id>.members.json`, so a restart remembers it.
    pub fn see_members(&self, drive_id: &str, status: &DriveStatus) -> CloudResult<Vec<String>> {
        let path = self.members_path(drive_id)?;
        let seen = read_json::<SeenMembers>(&path)?;
        let new = seen.as_ref().map_or_else(Vec::new, |seen| {
            status
                .members
                .iter()
                .filter(|m| !seen.members.contains(m) && status.you.as_ref() != Some(*m))
                .cloned()
                .collect()
        });
        if seen.is_none_or(|seen| seen.members != status.members) {
            create_private_dir(&self.dir).with_context(|| self.dir.display().to_string())?;
            let members = status.members.clone();
            write_json(&path, &SeenMembers { members }, true)?;
        }
        Ok(new)
    }
}

/// The reminders said for a drive (their keys), so each comes once.
#[derive(Default, Serialize, Deserialize)]
struct SaidReminders {
    #[serde(default)]
    said: Vec<String>,
}

impl PeriodTokenStore {
    /// Whether `reminder` of `drive_id` is to be said now: the first time it comes. What was
    /// said is kept in `<dir>/<drive id>.reminders.json`, so a restart does not say it again.
    pub fn remind_once(&self, drive_id: &str, reminder: &Reminder) -> CloudResult<bool> {
        let path = self.reminders_path(drive_id)?;
        let mut said = read_json::<SaidReminders>(&path)?.unwrap_or_default();
        let key = reminder.key();
        if said.said.contains(&key) {
            return Ok(false);
        }
        said.said.push(key);
        create_private_dir(&self.dir).with_context(|| self.dir.display().to_string())?;
        write_json(&path, &said, true)?;
        Ok(true)
    }
}

/// The members a device saw at its last look at a drive.
#[derive(Serialize, Deserialize)]
struct SeenMembers {
    members: Vec<String>,
}

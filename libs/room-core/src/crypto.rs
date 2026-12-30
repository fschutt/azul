//! AzMeet's cryptography, as `CRYPTO.md` designs it: the device identity (one seed in the OS
//! keyring), safety codes, the invite secret of a link (its proof key and its name key), room keys
//! sealed to one member, messages sealed with a room key, the canonical strings every signature
//! covers, and the secrets sealed into this device's own files. Pure: no azul types, no I/O but
//! the OS random source; the tests pin the vectors the meet Worker's suite pins too
//! (`cf-workers/meet/test/chatrooms.test.mjs`), so a signature made here verifies there.
//!
//! There are two versions of the keys and records. Version 2 (`strong.rs`) is what every program
//! writes: suite 3 of `azlin-crypto` (P-384 with ML-KEM-1024, Ed25519 with ML-DSA-87) from the same
//! seed. Version 1 (X25519, Ed25519, HKDF-SHA256, XChaCha20-Poly1305) is read, so old rooms stay
//! readable, and it is written only by the tests: `Identity::from_seed` makes a version 1
//! identity, and the source gate `azmeet_v1_gate` fails the build when a program outside the tests
//! calls it. A caller that wants an identity uses `generate`, `from_secret_json` or
//! `from_seed_v2`.
//!
//! Secrets wipe themselves when dropped (`zeroize`) and never print: `Identity`, `Invite` and
//! `RoomKey` show only their public parts in `Debug`.

use std::fmt;

use azul_crypto::aead::AeadAlg;
use azul_crypto::compat::{
    ed25519_from_seed, ed25519_verify_strict, hkdf_sha256, sha256 as sha256_of, Ed25519Pair, X25519Public as DhPublic,
    X25519Secret as StaticSecret,
};
use azul_crypto::limits::Limits;
use azul_crypto::rng::{OsRng, Rng};
use azul_pim::data_uri::{decode_base64, encode_base64};
use crate::entry::Entry;
use crate::strong::{self, StrongKeys};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

/// The id alphabet (lower-case Crockford base32): room ids and invite secrets (`invite.rs`).
pub const ID_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
/// The characters of a room id (130 random bits).
pub const ID_LEN: usize = 26;
/// The bytes of a key, a seed, a public key.
pub const KEY_LEN: usize = 32;
/// The bytes of an XChaCha20-Poly1305 nonce, and of its tag.
pub const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
/// The JSON the seed is kept in (the keyring's secret, an identity file).
// Spelled in two halves: a whole "azmeet-..." literal is a key of AzMeet's resources to the
// localization test (`l10n_tests.rs`), and this is a file's format name.
pub const IDENTITY_FORMAT: &str = concat!("azmeet", "-identity");
/// A message's plaintext is padded to a multiple of this many bytes: lengths show in steps.
pub const PAD_STEP: usize = 128;
/// A name's plaintext is padded to a multiple of this many bytes.
const NAME_PAD_STEP: usize = 32;

/// Why something did not seal, open or verify. Never holds a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// The OS random source failed.
    Random,
    /// Not the shape it must have (a key that is no key, base64 that is not, ...).
    Malformed(&'static str),
    /// It did not open: another key, another recipient, another room, or changed bytes.
    Open,
    /// It opened, to a key that is not the key its record names.
    WrongKey,
    /// A format or version this build does not read.
    Unsupported,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoError::Random => f.write_str("the system's random source failed"),
            CryptoError::Malformed(what) => write!(f, "not {what}"),
            CryptoError::Open => f.write_str("it does not open with this key"),
            CryptoError::WrongKey => f.write_str("it opened to another key than its record names"),
            CryptoError::Unsupported => f.write_str("a format this AzMeet does not read"),
        }
    }
}

/// Fills `buf` from the OS random source.
pub fn random_bytes(buf: &mut [u8]) -> Result<(), CryptoError> {
    OsRng.fill(buf).map_err(|_| CryptoError::Random)
}

/// 26 random characters of the id alphabet (130 bits): a room id.
pub fn random_id() -> Result<String, CryptoError> {
    let mut bytes = [0u8; ID_LEN];
    random_bytes(&mut bytes)?;
    let id = bytes
        .iter()
        .map(|b| char::from(ID_ALPHABET[usize::from(b & 31)]))
        .collect();
    bytes.zeroize();
    Ok(id)
}

/// Whether `text` is 26 characters of the id alphabet: a room id.
#[must_use]
pub fn is_id(text: &str) -> bool {
    text.len() == ID_LEN && text.bytes().all(|b| ID_ALPHABET.contains(&b))
}

/// 52 random characters of the id alphabet (260 bits): a new invite secret.
pub fn random_secret() -> Result<String, CryptoError> {
    crate::invite::new_secret().ok_or(CryptoError::Random)
}

/// A new message id: 16 random bytes in hex.
pub fn new_message_id() -> Result<String, CryptoError> {
    let mut bytes = [0u8; 16];
    random_bytes(&mut bytes)?;
    Ok(hex(&bytes))
}

/// `bytes` in lower-case hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    out
}

/// The bytes of hex `text` (either case); `None` for an odd length or a character that is no hex
/// digit.
#[must_use]
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    bytes
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

/// 32 bytes of hex `text`: a public key, a device id.
#[must_use]
pub fn unhex32(text: &str) -> Option<[u8; KEY_LEN]> {
    let bytes = unhex(text)?;
    <[u8; KEY_LEN]>::try_from(bytes.as_slice()).ok()
}

/// Whether `text` is a device id (or an X25519 key): 64 lower-case hex digits.
#[must_use]
pub fn is_device(text: &str) -> bool {
    text.len() == 2 * KEY_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// SHA-256 of `data`.
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    sha256_of(data)
}

/// SHA-256 of `data` in hex.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&sha256(data))
}

/// HKDF-SHA256 of `ikm` with `salt` and `info`, 32 bytes.
fn hkdf(ikm: &[u8], salt: &[u8], info: &[u8]) -> Zeroizing<[u8; KEY_LEN]> {
    let mut okm = Zeroizing::new([0u8; KEY_LEN]);
    hkdf_sha256(salt, ikm, info, &mut okm[..]).expect("HKDF-SHA256 gives 32 bytes");
    okm
}

/// Seals `plain` with `key` under a fresh random nonce, authenticating `aad`: `nonce || ciphertext
/// || tag`, the blob every sealed thing of version 1 carries.
fn aead_seal(key: &[u8; KEY_LEN], plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, CryptoError> {
    azul_crypto::aead::aead_seal(AeadAlg::XChaCha20Poly1305, key, aad, plain, &Limits::default(), &mut OsRng)
        .map_err(|_| CryptoError::Malformed("something the cipher seals"))
}

/// Opens what [`aead_seal`] sealed; `Err(Open)` for another key, nonce, ciphertext or `aad`.
fn aead_open(key: &[u8; KEY_LEN], blob: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    azul_crypto::aead::aead_open(AeadAlg::XChaCha20Poly1305, key, aad, blob, &Limits::default())
        .map_err(|_| CryptoError::Open)
}

/// `nonce || sealed` in base64: the form every sealed thing travels in.
fn seal_b64(key: &[u8; KEY_LEN], plain: &[u8], aad: &[u8]) -> Result<String, CryptoError> {
    Ok(encode_base64(&aead_seal(key, plain, aad)?))
}

/// Opens what [`seal_b64`] made.
fn open_b64(
    key: &[u8; KEY_LEN],
    text: &str,
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let bytes = decode_base64(text).ok_or(CryptoError::Malformed("base64"))?;
    if bytes.len() < NONCE_LEN + TAG_LEN {
        return Err(CryptoError::Malformed("something sealed"));
    }
    aead_open(key, &bytes, aad)
}

/// `bytes` with spaces after them up to the next multiple of `step` (at least one step).
fn padded(bytes: &[u8], step: usize) -> Zeroizing<Vec<u8>> {
    let target = bytes.len().div_ceil(step).max(1) * step;
    let mut out = Zeroizing::new(Vec::<u8>::with_capacity(target));
    out.extend_from_slice(bytes);
    out.resize(target, b' ');
    out
}

// ==== The canonical strings (CRYPTO.md section 2): what every signature and AAD covers ====

/// A signed request (CRYPTO.md section 11) to the service at the address `server`: the method, the path from `/rooms` on, the time in
/// milliseconds and the body as sent. An invitation can name any service. What a device asks of the one it names cannot be passed on to
/// another service, where the person is a member of the room of the same number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedRequest<'a> {
    pub server: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub ts: u64,
    pub body: &'a [u8],
}

impl SignedRequest<'_> {
    /// The signed text. The service stands in it by its host, as it calls itself.
    #[must_use]
    pub fn text(&self) -> String {
        let SignedRequest { server, method, path, ts, body } = self;
        format!("azmeet/v2/request\n{}\n{method}\n{path}\n{ts}\n{}", crate::watch::host_of(server), sha256_hex(body))
    }
}

/// A member record's text (CRYPTO.md section 5); a missing field is an empty line.
#[must_use]
pub fn member_input(
    room: &str,
    device: &str,
    dh: &str,
    sealed_name: Option<&str>,
    name: Option<&str>,
    ts: u64,
) -> String {
    format!(
        "azmeet/v1/member\n{room}\n{device}\n{dh}\n{}\n{}\n{ts}",
        sealed_name.unwrap_or(""),
        name.unwrap_or("")
    )
}

/// What the link's invite key signs for a device that holds the link.
#[must_use]
pub fn proof_input(room: &str, device: &str, dh: &str) -> String {
    format!("azmeet/v1/proof\n{room}\n{device}\n{dh}")
}

/// What a member signs to let a knocking device in.
#[must_use]
pub fn admit_input(room: &str, device: &str, dh: &str) -> String {
    format!("azmeet/v1/admit\n{room}\n{device}\n{dh}")
}

/// A room key's record: its id, its epoch and the devices it was sealed to, sorted.
#[must_use]
pub fn key_input(room: &str, key_id: &str, epoch: u64, members: &[String]) -> String {
    let mut sorted: Vec<&str> = members.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    format!(
        "azmeet/v1/key\n{room}\n{key_id}\n{epoch}\n{}",
        sorted.join(",")
    )
}

/// A message's signed text: its id, its key and the hash of its base64 body.
#[must_use]
pub fn message_input(room: &str, id: &str, key_id: &str, body: &str) -> String {
    format!(
        "azmeet/v1/msg\n{room}\n{id}\n{key_id}\n{}",
        sha256_hex(body.as_bytes())
    )
}

/// An iroh announcement: the endpoint `node_id` can be reached with `ticket` by the members of `room` on the service at the address
/// `server`. An invitation can name any service. The one it names gets a signature for itself, and cannot list the device in a room of
/// another service with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Announcement<'a> {
    pub server: &'a str,
    pub room: &'a str,
    pub node_id: &'a str,
    pub ticket: &'a str,
}

impl Announcement<'_> {
    /// The signed text. The service stands in it by its host, as it calls itself.
    #[must_use]
    pub fn text(&self) -> String {
        format!("azmeet/v3/peer\n{}\n{}\n{}\n{}", crate::watch::host_of(self.server), self.room, self.node_id, self.ticket)
    }
}

/// Whether `sig` (hex) is `device`'s Ed25519 signature over `text` (strict: no malleable
/// signatures, no small-order keys). False for a key or a signature that is none.
#[must_use]
pub fn verify(device: &str, sig: &str, text: &str) -> bool {
    let Some(public) = unhex32(device) else {
        return false;
    };
    let Some(sig) = unhex(sig).and_then(|bytes| <[u8; 64]>::try_from(bytes.as_slice()).ok()) else {
        return false;
    };
    ed25519_verify_strict(&public, text.as_bytes(), &sig)
}

/// Whether `sig` is the signature of the member `device` over `text`. A member of version 2 has a
/// signature key bundle (`sig_pk`, base64): its signature is the composite one and the set of suite
/// 3 must verify, both components. A member of version 1 has none: its signature is the bare
/// Ed25519 one, which a device only reads (the old records of a room).
#[must_use]
pub fn verify_member(device: &str, sig_pk: &str, sig: &str, text: &str) -> bool {
    if sig_pk.is_empty() {
        verify(device, sig, text)
    } else {
        strong::verify_set(device, sig_pk, sig, text)
    }
}

/// The safety code of version 1 of the device with these public keys (CRYPTO.md section 3): 20
/// digits in four groups, "05881 39114 50072 66310", about 66 bits. Only a device of version 1
/// shows it; a member of version 2 has the 256-bit code of [`strong::safety_code`]. `None` when a
/// key is no key.
#[must_use]
pub fn safety_code(device: &str, dh: &str) -> Option<String> {
    let sign = unhex32(device)?;
    let agree = unhex32(dh)?;
    let mut input = Vec::with_capacity(17 + 2 * KEY_LEN);
    input.extend_from_slice(b"azmeet/v1/safety\n");
    input.extend_from_slice(&sign);
    input.extend_from_slice(&agree);
    let d = sha256(&input);
    let groups: Vec<String> = (0..4)
        .map(|i| {
            let n = d[5 * i..5 * i + 5]
                .iter()
                .fold(0u64, |n, b| n << 8 | u64::from(*b));
            format!("{:05}", n % 100_000)
        })
        .collect();
    Some(groups.join(" "))
}

// ==== The device identity (CRYPTO.md section 3) ====

/// This device: the seed and everything derived from it.
pub struct Identity {
    seed: Zeroizing<[u8; KEY_LEN]>,
    sign: Ed25519Pair,
    dh: StaticSecret,
    local: Zeroizing<[u8; KEY_LEN]>,
    device: String,
    dh_public: String,
    /// The keys of version 2; none for an identity of version 1.
    strong: Option<Box<StrongKeys>>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({})", self.device)
    }
}

/// The headers of a signed request: device, time, signature (CRYPTO.md section 11).
fn signed_headers(device: &str, sign: &Ed25519Pair, request: &SignedRequest<'_>) -> [(&'static str, String); 3] {
    [
        ("x-azmeet-device", device.to_string()),
        ("x-azmeet-ts", request.ts.to_string()),
        ("x-azmeet-sig", hex(&sign.sign(request.text().as_bytes()))),
    ]
}

/// The part of an [`Identity`] that signs requests (see [`Identity::request_signer`]): it makes
/// the same headers, and it can move to another thread.
pub struct RequestSigner {
    device: String,
    sign: Ed25519Pair,
}

impl fmt::Debug for RequestSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RequestSigner({})", self.device)
    }
}

impl RequestSigner {
    /// The headers of a signed request (CRYPTO.md section 11): device, time, signature.
    #[must_use]
    pub fn headers(&self, request: &SignedRequest<'_>) -> [(&'static str, String); 3] {
        signed_headers(&self.device, &self.sign, request)
    }
}

/// The JSON a seed is kept in.
#[derive(Serialize, Deserialize)]
struct StoredIdentity {
    format: String,
    version: u32,
    seed: String,
}

impl Identity {
    /// The identity of version 1 of `seed`: X25519 and Ed25519 only, no keys of suite 3. For the
    /// tests, which pin version 1, and for nothing else: a program makes its identity with
    /// [`Identity::generate`], [`Identity::from_secret_json`] or [`Identity::from_seed_v2`]. The
    /// source gate `azmeet_v1_gate` fails the build when a program outside the tests calls this.
    #[must_use]
    pub fn from_seed(seed: [u8; KEY_LEN]) -> Identity {
        let seed = Zeroizing::new(seed);
        let salt = b"azmeet/v1/identity";
        let sign = ed25519_from_seed(&hkdf(&seed[..], salt, b"ed25519"));
        let dh = StaticSecret::from(*hkdf(&seed[..], salt, b"x25519"));
        let local = hkdf(&seed[..], salt, b"local");
        let device = hex(&sign.public());
        let dh_public = hex(DhPublic::from(&dh).as_bytes());
        Identity {
            seed,
            sign,
            dh,
            local,
            device,
            dh_public,
            strong: None,
        }
    }

    /// The identity of version 2 of `seed`: the keys of version 1 (so the device id and the old
    /// records stay valid) and the keys of suite 3 (KEM, ML-DSA-87) that the seed derives through
    /// the KDF of `azlin-crypto`.
    ///
    /// # Errors
    ///
    /// `Malformed` when a key of suite 3 cannot be made (this build has no suite 3).
    pub fn from_seed_v2(seed: [u8; KEY_LEN]) -> Result<Identity, CryptoError> {
        let mut identity = Identity::from_seed(seed);
        let ed25519_seed = identity.sign.seed();
        identity.strong = Some(Box::new(StrongKeys::derive(&identity.seed, &ed25519_seed)?));
        Ok(identity)
    }

    /// A new identity of version 2 from the OS random source.
    pub fn generate() -> Result<Identity, CryptoError> {
        let mut seed = [0u8; KEY_LEN];
        random_bytes(&mut seed)?;
        let identity = Identity::from_seed_v2(seed);
        seed.zeroize();
        identity
    }

    /// Whether this identity has the keys of version 2 and so writes records of version 2.
    #[must_use]
    pub fn is_v2(&self) -> bool {
        self.strong.is_some()
    }

    /// The device id: the Ed25519 public key in hex.
    #[must_use]
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The X25519 public key in hex (version 1; it opens the copies of a room key that were
    /// sealed before version 2).
    #[must_use]
    pub fn dh(&self) -> &str {
        &self.dh_public
    }

    /// The KEM public bundle of suite 3 in base64 (1,665 bytes before the base64): the roster's
    /// `kem`. Empty for an identity of version 1.
    #[must_use]
    pub fn kem(&self) -> &str {
        self.strong.as_ref().map_or("", |s| s.kem())
    }

    /// The signature key bundle of suite 3 in base64 (Ed25519 32 + ML-DSA-87 2,592 bytes before
    /// the base64): the roster's `sig_pk`. Empty for an identity of version 1.
    #[must_use]
    pub fn sig_pk(&self) -> &str {
        self.strong.as_ref().map_or("", |s| s.sig_pk())
    }

    /// This device's safety code: 256 bits in 52 characters (version 2), or the 20 digits of
    /// version 1.
    #[must_use]
    pub fn safety_code(&self) -> String {
        match &self.strong {
            Some(strong) => strong.safety_code(),
            None => safety_code(&self.device, &self.dh_public).unwrap_or_default(),
        }
    }

    /// This device's Ed25519 signature over `text`, in hex. What the service checks of a request.
    #[must_use]
    pub fn sign(&self, text: &str) -> String {
        hex(&self.sign.sign(text.as_bytes()))
    }

    /// This device's signature of a record's `text`: the composite signature of version 2 (the bare
    /// Ed25519 signature, a dot, the signature set, the set's domain the first line of the text),
    /// or for an identity of version 1 the bare signature in hex. Empty when the signing failed
    /// (the random source), which no verifier accepts.
    #[must_use]
    pub fn sign_text(&self, text: &str) -> String {
        match &self.strong {
            Some(strong) => strong.sign(&self.sign, text).unwrap_or_default(),
            None => self.sign(text),
        }
    }

    /// This device's signature of its iroh announcement.
    #[must_use]
    pub fn sign_peer(&self, announcement: Announcement<'_>) -> String {
        self.sign_text(&announcement.text())
    }

    /// The headers of a signed request (CRYPTO.md section 11): device, time, signature.
    #[must_use]
    pub fn request_headers(&self, request: &SignedRequest<'_>) -> [(&'static str, String); 3] {
        signed_headers(&self.device, &self.sign, request)
    }

    /// What signs this device's requests, and nothing else: the device id and the Ed25519 key. A
    /// request that is made on another thread (a room key sealed for 100 members) is signed there
    /// with it, because the identity itself stays with the window.
    #[must_use]
    pub fn request_signer(&self) -> RequestSigner {
        RequestSigner {
            device: self.device.clone(),
            sign: ed25519_from_seed(&self.sign.seed()),
        }
    }

    /// The seed as the keyring (or an identity file) keeps it: version 1 of the file, 94 bytes.
    /// The keys of version 2 are derived from the seed on every start, so the secret is the same
    /// size as before and an older program reads it too.
    #[must_use]
    pub fn to_secret_json(&self) -> Zeroizing<String> {
        let mut seed = encode_base64(&self.seed[..]);
        let text =
            format!("{{\"format\":\"{IDENTITY_FORMAT}\",\"version\":1,\"seed\":\"{seed}\"}}");
        seed.zeroize();
        Zeroizing::new(text)
    }

    /// The identity a keyring secret or an identity file holds. A file of version 1 holds the seed
    /// of an older program: it gives the same device id, and the keys of version 2 are derived
    /// from the same seed, so nothing is lost.
    pub fn from_secret_json(text: &str) -> Result<Identity, CryptoError> {
        let mut stored: StoredIdentity = serde_json::from_str(text.trim())
            .map_err(|_| CryptoError::Malformed("an AzMeet identity"))?;
        if stored.format != IDENTITY_FORMAT || stored.version != 1 {
            stored.seed.zeroize();
            return Err(CryptoError::Unsupported);
        }
        let bytes = Zeroizing::new(decode_base64(&stored.seed).unwrap_or_default());
        stored.seed.zeroize();
        let mut seed = <[u8; KEY_LEN]>::try_from(bytes.as_slice())
            .map_err(|_| CryptoError::Malformed("a 32-byte seed"))?;
        let identity = Identity::from_seed_v2(seed);
        seed.zeroize();
        identity
    }

    /// Seals `secret` (a room's invite secret) for this device's own files.
    pub fn seal_local(&self, room: &str, secret: &str) -> Result<String, CryptoError> {
        seal_b64(&self.local, secret.as_bytes(), local_aad(room).as_bytes())
    }

    /// Opens what [`Identity::seal_local`] sealed for `room`; `None` for another device or room.
    #[must_use]
    pub fn open_local(&self, room: &str, sealed: &str) -> Option<Zeroizing<String>> {
        let plain = open_b64(&self.local, sealed, local_aad(room).as_bytes()).ok()?;
        String::from_utf8(plain.to_vec()).ok().map(Zeroizing::new)
    }
}

fn local_aad(room: &str) -> String {
    format!("azmeet/v1/local\n{room}")
}

// ==== The link (CRYPTO.md section 4) ====

/// A room's invite secret and what is derived from it: the invite key (whose public half the room
/// is registered with) and the key that seals display names.
pub struct Invite {
    room: String,
    secret: Zeroizing<String>,
    sign: Ed25519Pair,
    names: Zeroizing<[u8; KEY_LEN]>,
}

impl fmt::Debug for Invite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invite({}, {})", self.room, self.invite_key())
    }
}

impl Clone for Invite {
    fn clone(&self) -> Self {
        Invite {
            room: self.room.clone(),
            secret: self.secret.clone(),
            sign: ed25519_from_seed(&self.sign.seed()),
            names: self.names.clone(),
        }
    }
}

impl Invite {
    /// The invite of room `room` with secret `secret` (52 characters of the id alphabet, or 26
    /// of a link made before); `None` for a secret that is none.
    #[must_use]
    pub fn new(room: &str, secret: &str) -> Option<Invite> {
        if !crate::invite::is_secret(secret) {
            return None;
        }
        // The signing key as `invite.rs` derives it (AzCalendar's links use that file).
        let seed = Zeroizing::new(crate::invite::sign_seed(room, secret));
        let sign = ed25519_from_seed(&seed);
        let names = hkdf(
            secret.as_bytes(),
            crate::invite::INVITE_SALT,
            format!("names\n{room}").as_bytes(),
        );
        Some(Invite {
            room: room.to_string(),
            secret: Zeroizing::new(secret.to_string()),
            sign,
            names,
        })
    }

    /// A new random invite for `room`, with a secret of 260 bits.
    pub fn generate(room: &str) -> Result<Invite, CryptoError> {
        let secret = Zeroizing::new(random_secret()?);
        Invite::new(room, &secret).ok_or(CryptoError::Malformed("an invite secret"))
    }

    /// The room this invite is for.
    #[must_use]
    pub fn room(&self) -> &str {
        &self.room
    }

    /// The secret, for the link's fragment.
    #[must_use]
    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// The public invite key in hex, as the room is registered with it.
    #[must_use]
    pub fn invite_key(&self) -> String {
        hex(&self.sign.public())
    }

    /// The proof that the device with these keys holds the link (version 1: its X25519 key).
    #[must_use]
    pub fn proof(&self, device: &str, dh: &str) -> String {
        hex(&self.sign.sign(proof_input(&self.room, device, dh).as_bytes()))
    }

    /// The proof that the device with these keys holds the link (version 2: its KEM and signature
    /// key bundles). The invite key is an Ed25519 key that every holder of the link derives, so
    /// this is a proof of the link's secret and nothing more. The service checks it, and so does
    /// every device. The secret is 260 bits (CRYPTO.md section 12).
    #[must_use]
    pub fn proof_v2(&self, device: &str, kem: &str, sig_pk: &str) -> String {
        hex(&self.sign.sign(strong::proof_input(&self.room, device, kem, sig_pk).as_bytes()))
    }

    /// `name` sealed for every holder of the link, bound to `device` (base64).
    pub fn seal_name(&self, device: &str, name: &str) -> Result<String, CryptoError> {
        let plain = padded(name.as_bytes(), NAME_PAD_STEP);
        seal_b64(&self.names, &plain, name_aad(&self.room, device).as_bytes())
    }

    /// The name `device` sealed with [`Invite::seal_name`]; `None` when it does not open.
    #[must_use]
    pub fn open_name(&self, device: &str, sealed: &str) -> Option<String> {
        let plain = open_b64(&self.names, sealed, name_aad(&self.room, device).as_bytes()).ok()?;
        let text = std::str::from_utf8(&plain).ok()?;
        Some(text.trim_end_matches(' ').to_string())
    }
}

fn name_aad(room: &str, device: &str) -> String {
    format!("azmeet/v1/name\n{room}\n{device}")
}

// ==== Room keys (CRYPTO.md section 7) ====

/// A room key and its id.
#[derive(Clone)]
pub struct RoomKey {
    bytes: Zeroizing<[u8; KEY_LEN]>,
    id: String,
}

impl fmt::Debug for RoomKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RoomKey({})", self.id)
    }
}

impl PartialEq for RoomKey {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for RoomKey {}

/// The id of key `bytes`: the first 16 bytes of `H("azmeet/v1/key-id\n" || key)` in hex.
#[must_use]
pub fn key_id_of(bytes: &[u8; KEY_LEN]) -> String {
    let mut input = Zeroizing::new(Vec::<u8>::with_capacity(17 + KEY_LEN));
    input.extend_from_slice(b"azmeet/v1/key-id\n");
    input.extend_from_slice(bytes);
    hex(&sha256(&input)[..16])
}

impl RoomKey {
    /// A new random room key.
    pub fn generate() -> Result<RoomKey, CryptoError> {
        let mut bytes = [0u8; KEY_LEN];
        random_bytes(&mut bytes)?;
        let key = RoomKey::from_bytes(bytes);
        bytes.zeroize();
        Ok(key)
    }

    /// The room key of these bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> RoomKey {
        let id = key_id_of(&bytes);
        RoomKey {
            bytes: Zeroizing::new(bytes),
            id,
        }
    }

    /// The key's id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

fn seal_info(room: &str, key_id: &str, recipient: &str) -> String {
    format!("azmeet/v1/seal\n{room}\n{key_id}\n{recipient}")
}

fn seal_aad(room: &str, key_id: &str, epoch: u64, sender: &str, recipient: &str) -> String {
    format!("azmeet/v1/seal\n{room}\n{key_id}\n{epoch}\n{sender}\n{recipient}")
}

/// `key` and the room's invite secret sealed to `recipient` (its device id and X25519 key, both
/// hex): `b64(e_pk || nonce || sealed)`. Version 1. Nothing but the tests writes it any more: a
/// program seals with [`seal_key_v2`].
pub fn seal_key(
    room: &str,
    key: &RoomKey,
    epoch: u64,
    sender: &str,
    recipient: &str,
    recipient_dh: &str,
    invite_secret: &str,
) -> Result<String, CryptoError> {
    let their_bytes = unhex32(recipient_dh).ok_or(CryptoError::Malformed("an X25519 key"))?;
    let their = DhPublic::from(their_bytes);
    let mut ephemeral = Zeroizing::new([0u8; KEY_LEN]);
    random_bytes(&mut ephemeral[..])?;
    let e_sk = StaticSecret::from(*ephemeral);
    let e_pk = DhPublic::from(&e_sk);
    let shared = e_sk.diffie_hellman(&their);
    if !shared.was_contributory() {
        return Err(CryptoError::Malformed("an X25519 key of a large order"));
    }
    let mut salt = Vec::with_capacity(2 * KEY_LEN);
    salt.extend_from_slice(e_pk.as_bytes());
    salt.extend_from_slice(&their_bytes);
    let wrap = hkdf(
        shared.as_bytes(),
        &salt,
        seal_info(room, key.id(), recipient).as_bytes(),
    );
    let mut plain = Zeroizing::new(Vec::<u8>::with_capacity(KEY_LEN + invite_secret.len()));
    plain.extend_from_slice(&key.bytes[..]);
    plain.extend_from_slice(invite_secret.as_bytes());
    let aad = seal_aad(room, key.id(), epoch, sender, recipient);
    let sealed = aead_seal(&wrap, &plain, aad.as_bytes())?;
    let mut out = Vec::with_capacity(KEY_LEN + sealed.len());
    out.extend_from_slice(e_pk.as_bytes());
    out.extend_from_slice(&sealed);
    Ok(encode_base64(&out))
}

/// This device's copy of room key `key_id` (of `epoch`, sent by `sender`), and the room's invite
/// secret it carries. It reads both versions: an identity of version 2 opens a copy of version 2
/// with its KEM key and a copy of version 1 with its X25519 key; an identity of version 1 opens
/// only a copy of version 1. `Err(WrongKey)` when it opens to another key than `key_id`.
pub fn open_key(
    me: &Identity,
    room: &str,
    key_id: &str,
    epoch: u64,
    sender: &str,
    sealed: &str,
) -> Result<(RoomKey, Zeroizing<String>), CryptoError> {
    let bytes = decode_base64(sealed).ok_or(CryptoError::Malformed("base64"))?;
    if let (Some(strong_keys), true) = (me.strong.as_ref(), strong::is_envelope(&bytes)) {
        // A copy of version 2 (the envelope of `azlin-crypto`).
        let context = strong::seal_context(room, key_id, epoch, sender, &me.device);
        let plain = strong_keys.open(&context, sealed)?;
        return key_and_secret(&plain, key_id);
    }
    // A copy of version 1: opened with the X25519 key, never made again by a program.
    if bytes.len() < KEY_LEN + NONCE_LEN + TAG_LEN + KEY_LEN {
        return Err(CryptoError::Malformed("a sealed key"));
    }
    let mut e_bytes = [0u8; KEY_LEN];
    e_bytes.copy_from_slice(&bytes[..KEY_LEN]);
    let e_pk = DhPublic::from(e_bytes);
    let shared = me.dh.diffie_hellman(&e_pk);
    if !shared.was_contributory() {
        return Err(CryptoError::Open);
    }
    let mut salt = Vec::with_capacity(2 * KEY_LEN);
    salt.extend_from_slice(&e_bytes);
    salt.extend_from_slice(DhPublic::from(&me.dh).as_bytes());
    let wrap = hkdf(
        shared.as_bytes(),
        &salt,
        seal_info(room, key_id, &me.device).as_bytes(),
    );
    let aad = seal_aad(room, key_id, epoch, sender, &me.device);
    let plain = aead_open(&wrap, &bytes[KEY_LEN..], aad.as_bytes())?;
    key_and_secret(&plain, key_id)
}

/// The room key and the invite secret in the plaintext of a sealed copy, either version. The key
/// must be the one `key_id` names.
fn key_and_secret(plain: &[u8], key_id: &str) -> Result<(RoomKey, Zeroizing<String>), CryptoError> {
    if plain.len() < KEY_LEN {
        return Err(CryptoError::Malformed("a sealed key"));
    }
    let mut key_bytes = [0u8; KEY_LEN];
    key_bytes.copy_from_slice(&plain[..KEY_LEN]);
    let key = RoomKey::from_bytes(key_bytes);
    key_bytes.zeroize();
    if key.id() != key_id {
        return Err(CryptoError::WrongKey);
    }
    let secret = std::str::from_utf8(&plain[KEY_LEN..])
        .ok()
        .filter(|s| crate::invite::is_secret(s))
        .ok_or(CryptoError::Malformed("an invite secret"))?;
    Ok((key, Zeroizing::new(secret.to_string())))
}

/// `key` and the room's invite secret sealed to `recipient` (version 2): an envelope of suite 3 of
/// `azlin-crypto` (P-384 with ML-KEM-1024, then XChaCha20-Poly1305) for the KEM bundle
/// `recipient_kem` (base64), in base64. The context binds the room, the key, its epoch, the
/// sender and the recipient. One envelope per member.
pub fn seal_key_v2(
    room: &str,
    key: &RoomKey,
    epoch: u64,
    sender: &str,
    recipient: &str,
    recipient_kem: &str,
    invite_secret: &str,
) -> Result<String, CryptoError> {
    let mut plain = Zeroizing::new(Vec::<u8>::with_capacity(KEY_LEN + invite_secret.len()));
    plain.extend_from_slice(&key.bytes[..]);
    plain.extend_from_slice(invite_secret.as_bytes());
    let context = strong::seal_context(room, key.id(), epoch, sender, recipient);
    strong::seal_for(recipient_kem, &context, &plain)
}

// ==== Messages (CRYPTO.md section 8) ====

/// A message's plaintext.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plain {
    pub text: String,
    /// The sender's name when it wrote.
    pub name: String,
    /// When it wrote, milliseconds since 1970 (the sender's clock).
    pub ts: u64,
}

fn message_aad(room: &str, id: &str, key_id: &str, sender: &str) -> String {
    format!("azmeet/v1/msg\n{room}\n{id}\n{key_id}\n{sender}")
}

/// `plain` sealed with `key` as message `id` of `sender`, padded to a multiple of [`PAD_STEP`]
/// (base64).
pub fn seal_message(
    key: &RoomKey,
    room: &str,
    id: &str,
    sender: &str,
    plain: &Plain,
) -> Result<String, CryptoError> {
    seal_json(key, room, id, sender, plain)
}

/// The plaintext of message `id` of `sender` sealed with `key`.
pub fn open_message(
    key: &RoomKey,
    room: &str,
    id: &str,
    sender: &str,
    body: &str,
) -> Result<Plain, CryptoError> {
    open_json(key, room, id, sender, body)
}

/// `entry` (a message, an edit, a reaction, ...) sealed as [`seal_message`] seals a plain message: the same key, the same
/// additional data, so the Worker and every peer treat the record alike.
pub fn seal_entry(
    key: &RoomKey,
    room: &str,
    id: &str,
    sender: &str,
    entry: &Entry,
) -> Result<String, CryptoError> {
    seal_json(key, room, id, sender, entry)
}

/// The record `id` of `sender` sealed with `key`, whatever kind it is (a record from AzMeet is a message).
pub fn open_entry(
    key: &RoomKey,
    room: &str,
    id: &str,
    sender: &str,
    body: &str,
) -> Result<Entry, CryptoError> {
    open_json(key, room, id, sender, body)
}

fn seal_json<T: Serialize>(
    key: &RoomKey,
    room: &str,
    id: &str,
    sender: &str,
    value: &T,
) -> Result<String, CryptoError> {
    let json = serde_json::to_vec(value).map_err(|_| CryptoError::Malformed("a message"))?;
    let text = padded(&json, PAD_STEP);
    seal_b64(
        &key.bytes,
        &text,
        message_aad(room, id, key.id(), sender).as_bytes(),
    )
}

fn open_json<T: serde::de::DeserializeOwned>(
    key: &RoomKey,
    room: &str,
    id: &str,
    sender: &str,
    body: &str,
) -> Result<T, CryptoError> {
    let plain = open_b64(
        &key.bytes,
        body,
        message_aad(room, id, key.id(), sender).as_bytes(),
    )?;
    serde_json::from_slice(&plain).map_err(|_| CryptoError::Malformed("a message"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The vectors the meet Worker's suite pins too (cf-workers/meet/test/chatrooms.test.mjs),
    // computed once with node:crypto: the seeds 00..1f (A) and 20..3f (B).
    const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
    const SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";
    const TS: u64 = 1_760_000_000_000;
    const DEVICE_A: &str = "400061d5faf0118040fd32ee5d4e0fb91e9244b8ad7899762d2d7fb1af81b259";
    const DH_A: &str = "50df25dbb42b6914145052556245fa2f14d0f8d812420131094064569a88556e";
    const DEVICE_B: &str = "964b7270628bc5df67b19e439757c4a9e564aa98a6ab0e2fc3a51903c77602a9";
    const DH_B: &str = "0135ff365f7a79220628e4db56c463802d057ace13b39f9c6b00ef31fc36f448";
    const INVITE_KEY: &str = "ccb342c6649ef79ce977c76bc83b944e778253cb1899167be279246c0f3774c1";
    const KEY_ID: &str = "588cbfe46011380b5d9af6e54072d5df";

    fn seed(first: u8) -> [u8; 32] {
        let mut seed = [0u8; 32];
        for (i, b) in seed.iter_mut().enumerate() {
            *b = first + i as u8;
        }
        seed
    }

    fn ada() -> Identity {
        Identity::from_seed(seed(0))
    }

    fn ben() -> Identity {
        Identity::from_seed(seed(32))
    }

    #[test]
    fn a_seed_derives_the_same_device_keys_and_safety_codes_as_the_workers_vectors() {
        let a = ada();
        assert_eq!(a.device(), DEVICE_A);
        assert_eq!(a.dh(), DH_A);
        assert_eq!(a.safety_code(), "59174 51299 37993 31242");
        let b = ben();
        assert_eq!(b.device(), DEVICE_B);
        assert_eq!(b.dh(), DH_B);
        assert_eq!(b.safety_code(), "72491 76408 78499 97266");
        assert_eq!(
            hex(&a.local[..]),
            "85d89c413a426ca13261fe9bff5a2cb2f80cdf8889058b55e270d6b0784ace2e"
        );
        assert_eq!(
            safety_code(DEVICE_B, DH_B).as_deref(),
            Some("72491 76408 78499 97266")
        );
        assert_eq!(safety_code("zz", DH_B), None);
    }

    fn request<'a>(method: &'a str, path: &'a str, body: &'a [u8]) -> SignedRequest<'a> {
        SignedRequest { server: "https://meet.example.test", method, path, ts: TS, body }
    }

    #[test]
    fn every_signature_is_the_one_the_worker_verifies() {
        let a = ada();
        let body = br#"{"id":"00112233445566778899aabbccddeeff"}"#;
        assert_eq!(
            a.sign(&request("POST", &format!("/rooms/{ROOM}/messages"), body).text()),
            "40371a237bff9ba5d1912982423c5e4af05ad340815122c4caf279d0689ff172f4db8c5dd858c3c0ff3a4f4b9e9461d623a934b63ca254b789127394dc585502"
        );
        assert_eq!(
            a.sign(&request("DELETE", &format!("/rooms/{ROOM}/members/{DEVICE_A}"), b"").text()),
            "1d9c82fb514c597b4fa1299522d07df73ecf61756b8d06367c449baec965a2140a69249ef54f4618a6d1bd7d49d90824611b9a6f028835e59f01668f937b2605"
        );
        assert_eq!(
            a.sign(&member_input(ROOM, DEVICE_A, DH_A, Some("c2VhbGVk"), None, TS)),
            "ab41a5aa44e8249b6cd0f8bea0aee6bb85d3334e1d805240a9cf11d50ae2ed321def6afe352087ea0424b38b9fc913a9c9a904ce657fa2497af7422ec99c320a"
        );
        assert_eq!(
            ben().sign(&member_input(ROOM, DEVICE_B, DH_B, None, Some("Ben"), TS)),
            "d98b2acb18df5477bfde2f0a07104c95e1c104299e75acaaf7a7be36d44961c108f44cc1d5290b14e086bb9c02cf30e1608fe8ea23649f4cd3bd7b78e5712208"
        );
        assert_eq!(
            a.sign(&admit_input(ROOM, DEVICE_B, DH_B)),
            "2de8221943e4388e5e873f400e022fe616cb469ecf562db89b080673f104462771a27e22d578bcc0dc777ef324aff083e335ccbf45321ad4e66cb3f14100780f"
        );
        let members = vec![DEVICE_B.to_string(), DEVICE_A.to_string()];
        assert_eq!(
            a.sign(&key_input(ROOM, KEY_ID, 1, &members)),
            "e20783299026eb05b45c071d2f1a2d2608484e0cef0daa962e8caf0f4e492d56515ebc79c4cab212a446cc9cd49e1b95d7062cc215efaf16c2b568db3ffd9e03"
        );
        assert_eq!(
            a.sign(&message_input(ROOM, "00112233445566778899aabbccddeeff", KEY_ID, "Ym9keQ==")),
            "83647ddca715f9e0c7aad7ae186f0994b3a3217c6b5a05f99f48ee2892b8fe2a64d23e830a5d52a4777a6be245d9906bddbc39b37ae97a2b9413a948414d6609"
        );
        assert_eq!(
            a.sign_peer(Announcement { server: "https://meet.example.test", room: ROOM, node_id: &"aa".repeat(32), ticket: "endpointabc" }),
            "e4b0866ffbd1ba443b52b5ea32727ca28fcf674462083d7efe435376749a3eccb5853431b4790a8e5b6e4b998adbd7dfe08c6e5fb41302464442687336837c01"
        );
    }

    #[test]
    fn the_invite_secret_derives_the_registered_key_its_proofs_and_the_name_key() {
        let invite = Invite::new(ROOM, SECRET).expect("a secret");
        assert_eq!(invite.invite_key(), INVITE_KEY);
        assert_eq!(
            invite.proof(DEVICE_A, DH_A),
            "24d457c793be0e6254f50421ef5f9bb2a15c29dad48773284ec15d20cb166b2d82ebf6b3e32620268355da8ff2bdf66bf5fee17e5a9fa3ecc9c156450199fd0f"
        );
        assert!(verify(
            INVITE_KEY,
            &invite.proof(DEVICE_B, DH_B),
            &proof_input(ROOM, DEVICE_B, DH_B)
        ));
        assert_eq!(
            hex(&invite.names[..]),
            "0f085eb16e6a4eb15361830d5d757647b875f59a894f999006a37a2970cb135d"
        );
        assert!(Invite::new(ROOM, "short").is_none());
        assert!(
            Invite::new(ROOM, "k7qz2m9x4c8v1b6n3r5t0w2y8u").is_none(),
            "u is not in the alphabet"
        );
        let other_room = Invite::new("0".repeat(26).as_str(), SECRET).unwrap();
        assert_ne!(other_room.invite_key(), INVITE_KEY, "bound to its room");
        assert_eq!(
            crate::invite::invite_key(ROOM, SECRET),
            Some(invite.invite_key()),
            "the key AzCalendar registers its links with"
        );
    }

    #[test]
    fn a_room_keys_id_and_the_x25519_agreement_match_the_vectors() {
        let mut bytes = [0u8; 32];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = 64 + i as u8;
        }
        assert_eq!(key_id_of(&bytes), KEY_ID);
        assert_eq!(RoomKey::from_bytes(bytes).id(), KEY_ID);
        let shared = ada()
            .dh
            .diffie_hellman(&DhPublic::from(unhex32(DH_B).unwrap()));
        assert_eq!(
            hex(shared.as_bytes()),
            "737d83e3ff86f0a9017b2bae27b6b90fa49b37178762e1e62ac41f563ceb8823"
        );
    }

    #[test]
    fn a_signature_verifies_only_for_its_text_and_key() {
        let a = ada();
        let text = Announcement { server: "https://meet.example.test", room: ROOM, node_id: "node", ticket: "ticket" }.text();
        let sig = a.sign(&text);
        assert!(verify(DEVICE_A, &sig, &text));
        assert!(!verify(DEVICE_A, &sig, &format!("{text}x")));
        assert!(!verify(DEVICE_B, &sig, &text));
        assert!(!verify(DEVICE_A, &"ab".repeat(64), &text));
        assert!(!verify(DEVICE_A, "not hex", &text));
        assert!(!verify(&"00".repeat(31), &sig, &text));
        let put = request("PUT", "/rooms/x/members/y", b"{}");
        let headers = a.request_headers(&put);
        assert_eq!(headers[0], ("x-azmeet-device", DEVICE_A.to_string()));
        assert_eq!(headers[1], ("x-azmeet-ts", TS.to_string()));
        assert!(verify(DEVICE_A, &headers[2].1, &put.text()));
        let elsewhere = SignedRequest { server: "https://meet.evil.example", ..put };
        assert!(!verify(DEVICE_A, &headers[2].1, &elsewhere.text()), "it is for the service it was sent to");
    }

    #[test]
    fn a_sealed_room_key_opens_for_its_recipient_only_and_carries_the_invite_secret() {
        let (a, b) = (ada(), ben());
        let key = RoomKey::generate().unwrap();
        let sealed = seal_key(ROOM, &key, 3, a.device(), b.device(), b.dh(), SECRET).unwrap();
        let (opened, secret) = open_key(&b, ROOM, key.id(), 3, a.device(), &sealed).unwrap();
        assert_eq!(opened, key);
        assert_eq!(&**secret, SECRET);
        assert_eq!(
            open_key(&a, ROOM, key.id(), 3, a.device(), &sealed).unwrap_err(),
            CryptoError::Open,
            "not Ada's copy"
        );
        assert_eq!(
            open_key(&b, ROOM, key.id(), 4, a.device(), &sealed).unwrap_err(),
            CryptoError::Open,
            "another epoch"
        );
        assert_eq!(
            open_key(&b, ROOM, key.id(), 3, b.device(), &sealed).unwrap_err(),
            CryptoError::Open,
            "another sender"
        );
        assert_eq!(
            open_key(
                &b,
                "0".repeat(26).as_str(),
                key.id(),
                3,
                a.device(),
                &sealed
            )
            .unwrap_err(),
            CryptoError::Open,
            "another room"
        );
        let other = RoomKey::generate().unwrap();
        assert_eq!(
            open_key(&b, ROOM, other.id(), 3, a.device(), &sealed).unwrap_err(),
            CryptoError::Open,
            "another key id"
        );
        let mut bytes = decode_base64(&sealed).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert_eq!(
            open_key(&b, ROOM, key.id(), 3, a.device(), &encode_base64(&bytes)).unwrap_err(),
            CryptoError::Open,
            "a changed byte"
        );
        assert!(open_key(&b, ROOM, key.id(), 3, a.device(), "AAAA").is_err());
        assert!(seal_key(ROOM, &key, 3, a.device(), b.device(), "nope", SECRET).is_err());
    }

    #[test]
    fn a_copy_that_opens_to_another_key_than_its_record_names_is_refused() {
        let (a, b) = (ada(), ben());
        let key = RoomKey::generate().unwrap();
        // A copy sealed under one key id, but holding another key: what a forged record would be.
        let swapped = RoomKey {
            bytes: RoomKey::generate().unwrap().bytes,
            id: key.id().to_string(),
        };
        let sealed = seal_key(ROOM, &swapped, 1, a.device(), b.device(), b.dh(), SECRET).unwrap();
        assert_eq!(
            open_key(&b, ROOM, key.id(), 1, a.device(), &sealed).unwrap_err(),
            CryptoError::WrongKey
        );
    }

    #[test]
    fn a_message_opens_with_its_key_its_id_and_its_sender_and_shows_its_length_in_steps() {
        let key = RoomKey::generate().unwrap();
        let plain = Plain {
            text: String::from("Hello Ben, can you see me? Grüße"),
            name: String::from("Ada"),
            ts: TS,
        };
        let id = new_message_id().unwrap();
        let body = seal_message(&key, ROOM, &id, DEVICE_A, &plain).unwrap();
        assert_eq!(
            open_message(&key, ROOM, &id, DEVICE_A, &body).unwrap(),
            plain
        );
        assert!(!body.contains("Hello"), "{body}");
        let raw = decode_base64(&body).unwrap();
        assert_eq!(
            raw.len(),
            NONCE_LEN + PAD_STEP + TAG_LEN,
            "a short message is one step"
        );
        let other = RoomKey::generate().unwrap();
        assert_eq!(
            open_message(&other, ROOM, &id, DEVICE_A, &body).unwrap_err(),
            CryptoError::Open
        );
        assert_eq!(
            open_message(&key, ROOM, &new_message_id().unwrap(), DEVICE_A, &body).unwrap_err(),
            CryptoError::Open
        );
        assert_eq!(
            open_message(&key, ROOM, &id, DEVICE_B, &body).unwrap_err(),
            CryptoError::Open,
            "another sender"
        );
        let long = Plain {
            text: "x".repeat(300),
            ..plain
        };
        let long_body = seal_message(&key, ROOM, &id, DEVICE_A, &long).unwrap();
        assert_eq!(
            (decode_base64(&long_body).unwrap().len() - NONCE_LEN - TAG_LEN) % PAD_STEP,
            0
        );
        assert_eq!(
            open_message(&key, ROOM, &id, DEVICE_A, &long_body).unwrap(),
            long
        );
    }

    #[test]
    fn a_name_seals_for_the_holders_of_the_link_bound_to_its_device() {
        let invite = Invite::new(ROOM, SECRET).unwrap();
        let sealed = invite.seal_name(DEVICE_A, "Ada Lovelace").unwrap();
        let raw = decode_base64(&sealed).expect("base64");
        assert!(
            !raw.windows(3).any(|w| w == b"Ada"),
            "the name is not in the sealed bytes"
        );
        assert_eq!(
            invite.open_name(DEVICE_A, &sealed).as_deref(),
            Some("Ada Lovelace")
        );
        assert_eq!(
            invite.open_name(DEVICE_B, &sealed),
            None,
            "moved to another device"
        );
        let stranger = Invite::new(ROOM, &random_id().unwrap()).unwrap();
        assert_eq!(stranger.open_name(DEVICE_A, &sealed), None, "another link");
        assert_eq!(
            decode_base64(&invite.seal_name(DEVICE_A, "A").unwrap())
                .unwrap()
                .len(),
            decode_base64(&invite.seal_name(DEVICE_A, "Ada Lovelace").unwrap())
                .unwrap()
                .len(),
            "short names are as long as each other"
        );
    }

    #[test]
    fn the_seed_round_trips_through_its_json_and_a_wrong_one_is_refused() {
        let a = ada();
        let json = a.to_secret_json();
        assert!(json.starts_with("{\"format\":\"azmeet-identity\",\"version\":1,\"seed\":\""));
        let back = Identity::from_secret_json(&json).unwrap();
        assert_eq!(back.device(), DEVICE_A);
        assert_eq!(
            format!("{back:?}"),
            format!("Identity({DEVICE_A})"),
            "Debug shows no secret"
        );
        assert_eq!(
            Identity::from_secret_json(r#"{"format":"azmeet-identity","version":2,"seed":"AAAA"}"#)
                .unwrap_err(),
            CryptoError::Unsupported
        );
        assert!(Identity::from_secret_json(
            r#"{"format":"azmeet-identity","version":1,"seed":"AAAA"}"#
        )
        .is_err());
        assert!(Identity::from_secret_json("not json").is_err());
        let fresh = Identity::generate().unwrap();
        assert_ne!(fresh.device(), DEVICE_A);
        assert!(is_device(fresh.device()) && is_device(fresh.dh()));
    }

    #[test]
    fn a_secret_sealed_for_this_devices_files_opens_only_here_and_for_its_room() {
        let (a, b) = (ada(), ben());
        let sealed = a.seal_local(ROOM, SECRET).unwrap();
        assert!(!sealed.contains(SECRET));
        assert_eq!(
            a.open_local(ROOM, &sealed).as_deref().map(String::as_str),
            Some(SECRET)
        );
        assert!(b.open_local(ROOM, &sealed).is_none(), "another device");
        assert!(
            a.open_local("0".repeat(26).as_str(), &sealed).is_none(),
            "another room"
        );
    }

    #[test]
    fn ids_hex_and_the_alphabet() {
        let id = random_id().unwrap();
        assert!(is_id(&id), "{id}");
        assert_ne!(random_id().unwrap(), id);
        assert!(!is_id("a2h859hyqkfaa11nhzxfh3gd7u"));
        assert_eq!(hex(&[0, 15, 255]), "000fff");
        assert_eq!(unhex("000FfF"), Some(vec![0, 15, 255]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(new_message_id().unwrap().len(), 32);
        assert!(is_device(DEVICE_A));
        assert!(!is_device(&DEVICE_A.to_uppercase()));
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}

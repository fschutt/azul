//! SSH keys: the one the app makes, or the one the user gives (a file, or pasted text).
//!
//! A key the user points at is used where it lies; it is never copied. A key pasted into the
//! app, and a key the app makes, are kept in memory and in the key store of the system
//! ([`crate::key_store::KeyStore`]) and in no file: [`import_pasted`] and [`generate_in_store`].
//! Only the name in the key store, the algorithm and the fingerprint are saved ([`KeyRef`]): the
//! private key is in no log line, no problem and no saved data, and every copy of it that this
//! module makes is zeroed when it is dropped. A key with a passphrase is refused with a reason:
//! the connection runs without a keyboard.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use azul_crypto::{
    compat::{ed25519_from_seed, ed25519_generate, ssh_mldsa44_ed25519_generate, ssh_mldsa44_ed25519_public, ssh_sig_name, ssh_sig_suite, SSH_MLDSA44_ED25519_SEED_BYTES},
    ids::SuiteId,
    registry::{SUITE_COMPAT_SSH_ED25519, SUITE_COMPAT_SSH_MLDSA44_ED25519},
    hash::{hash, sha384, HashAlg},
    rng::{OsRng, Rng},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    key_store::{store_name, KeyStore},
    limits::Limits,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// What the workspace keeps about a key: where it is, never what it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRef {
    /// The user's name for the key (letters, digits, hyphens, underscores).
    pub label: String,
    /// The private key file of a key the user pointed at. Empty for a key the app keeps in the key
    /// store ([`KeyRef::store_name`]).
    pub path: String,
    /// The algorithm: `ssh-ed25519`, `ssh-rsa`, `ecdsa-sha2-nistp256` ... or a legacy name.
    pub algorithm: String,
    /// The public line to put into `authorized_keys`, when it can be told from the private key.
    pub public_line: Option<String>,
    /// `SHA256:...` of the public key, as `ssh-keygen -l` shows it.
    pub fingerprint: Option<String>,
    /// The id of the key in every record that names it: the first 16 bytes of the SHA-384 of the
    /// public key, in hexadecimal (see [`key_id`]).
    #[serde(default)]
    pub key_id: Option<String>,
    /// The app made this key (and the user has to put its public half on the server).
    pub generated: bool,
}

impl KeyRef {
    /// The name of the private key in the key store ([`crate::key_store::KeyStore`]) when the app
    /// keeps it (it was pasted or made here and has no file): its label and the id of its public
    /// half. `None` for a key file. Never the key itself.
    #[must_use]
    pub fn store_name(&self) -> Option<String> {
        self.path.is_empty().then(|| store_name(&self.label, self.key_id.as_deref().unwrap_or("none")))
    }

    /// The same place with another key in it: the key of this public line.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-key-invalid` when the line holds no key.
    pub fn with_line(&self, line: &str) -> Outcome<KeyRef> {
        let blob = blob_of_line(line)?;
        Ok(KeyRef {
            label: self.label.clone(),
            path: self.path.clone(),
            algorithm: key_type(line),
            public_line: Some(line.to_string()),
            fingerprint: Some(fingerprint(&blob)),
            key_id: Some(key_id(&blob)),
            generated: self.generated,
        })
    }
}

/// A key as read from text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedKey {
    pub algorithm: String,
    pub public_line: Option<String>,
    pub fingerprint: Option<String>,
}

/// A key pair the app just made.
#[derive(Clone)]
pub struct KeyPair {
    /// The private key in the OpenSSH text format. A secret: write it to a file, nothing else.
    pub private_pem: String,
    pub public_line: String,
    pub fingerprint: String,
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyPair").field("public_line", &self.public_line).field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

/// `SHA256:` and the base64 (no padding) of the SHA-256 of the public key blob.
#[must_use]
pub fn fingerprint(blob: &[u8]) -> String {
    // the SSH protocol fixes SHA-256 for the fingerprint that `ssh-keygen -l` and a provider show
    format!("SHA256:{}", STANDARD_NO_PAD.encode(hash(HashAlg::Sha256, blob).bytes))
}

/// `SHA384:` and the base64 (no padding) of the SHA-384 of the public key blob. The second
/// fingerprint of a host key; the first one stays what `ssh-keygen -l` and a provider show.
#[must_use]
pub fn fingerprint_sha384(blob: &[u8]) -> String {
    format!("SHA384:{}", STANDARD_NO_PAD.encode(sha384(blob)))
}

/// The id of a public key in the header of every record that names it: the first 16 bytes of the
/// SHA-384 of the key blob, as 32 hexadecimal digits.
#[must_use]
pub fn key_id(blob: &[u8]) -> String {
    sha384(blob)[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// The public key blob in a line of `authorized_keys` or `known_hosts`.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` when the line holds no key.
pub fn blob_of_line(line: &str) -> Outcome<Vec<u8>> {
    let mut parts = line.split_whitespace().skip_while(|t| !(t.starts_with("ssh-") || t.starts_with("ecdsa-") || t.starts_with("sk-")));
    let (Some(_algorithm), Some(encoded)) = (parts.next(), parts.next()) else {
        return Err(Words::new("azworkspace-ssh-key-invalid"));
    };
    STANDARD.decode(encoded).map_err(|_| Words::new("azworkspace-ssh-key-invalid"))
}

/// The fingerprint of the public key in a line of `authorized_keys` or `known_hosts`
/// (`[host] ssh-ed25519 AAAA... [comment]`).
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` when the line holds no key.
pub fn fingerprint_of_line(line: &str) -> Outcome<String> {
    Ok(fingerprint(&blob_of_line(line)?))
}

fn push_string(out: &mut Vec<u8>, bytes: &[u8]) {
    // a key part is a few hundred bytes: the length always fits
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(bytes);
}

/// Makes an Ed25519 key pair in the OpenSSH format, without a passphrase: the key a provider's page
/// takes, and the one a server that is older than OpenSSH 10.6 signs in with.
///
/// # Errors
///
/// `azworkspace-ssh-random-failed` when the system has no random numbers.
pub fn generate(comment: &str) -> Outcome<KeyPair> {
    generate_as(comment, SUITE_COMPAT_SSH_ED25519)
}

/// Makes a key pair of the SSH key type of `suite` (a row of [`azul_crypto::compat::SSH_SIG`]) in the
/// OpenSSH format, without a passphrase. No call names an algorithm: the suite does.
///
/// # Errors
///
/// `azworkspace-ssh-random-failed` when the system has no random numbers,
/// `azworkspace-ssh-key-type-unknown` for a suite that is no SSH key type of this build.
pub fn generate_as(comment: &str, suite: SuiteId) -> Outcome<KeyPair> {
    let random = || Words::new("azworkspace-ssh-random-failed");
    let unknown = || Words::new("azworkspace-ssh-key-type-unknown").arg("suite", suite.0);
    let name = ssh_sig_name(suite).ok_or_else(unknown)?;
    let mut rng = OsRng;
    // the public key and the private key as the type's own fields hold them
    let (public, secret): (Vec<u8>, Zeroizing<Vec<u8>>) = if suite == SUITE_COMPAT_SSH_ED25519 {
        let pair = ed25519_generate(&mut rng).map_err(|_| random())?;
        let public = pair.public();
        let mut secret = Zeroizing::new(Vec::with_capacity(64));
        secret.extend_from_slice(pair.seed().as_slice());
        secret.extend_from_slice(&public);
        (public.to_vec(), secret)
    } else if suite == SUITE_COMPAT_SSH_MLDSA44_ED25519 {
        let (seeds, public) = ssh_mldsa44_ed25519_generate(&mut rng).map_err(|_| random())?;
        (public, Zeroizing::new(seeds.to_vec()))
    } else {
        return Err(unknown());
    };
    let mut check = [0u8; 4];
    rng.fill(&mut check).map_err(|_| random())?;
    Ok(openssh_pair(name.as_bytes(), &public, &secret, comment, check))
}

/// The OpenSSH text of a key pair without a passphrase (`openssh-key-v1`, cipher `none`), the public
/// line and the fingerprint. `secret` is the private field of the type; `check` the two check words.
fn openssh_pair(name: &[u8], public: &[u8], secret: &[u8], comment: &str, check: [u8; 4]) -> KeyPair {
    let comment = comment.trim();
    let mut blob = Vec::new();
    push_string(&mut blob, name);
    push_string(&mut blob, public);

    let mut private = Zeroizing::new(Vec::new());
    private.extend_from_slice(&check);
    private.extend_from_slice(&check);
    push_string(&mut private, name);
    push_string(&mut private, public);
    push_string(&mut private, secret);
    push_string(&mut private, comment.as_bytes());
    // padded to the cipher's block size (8 for "none") with 1, 2, 3 ...
    let missing = (8 - private.len() % 8) % 8;
    private.extend((1u8..).take(missing));

    let mut outer = Zeroizing::new(b"openssh-key-v1\0".to_vec());
    push_string(&mut outer, b"none");
    push_string(&mut outer, b"none");
    push_string(&mut outer, b"");
    outer.extend_from_slice(&1u32.to_be_bytes());
    push_string(&mut outer, &blob);
    push_string(&mut outer, private.as_slice());

    let encoded = Zeroizing::new(STANDARD.encode(outer.as_slice()));
    let mut pem = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
    for chunk in encoded.as_bytes().chunks(70) {
        pem.push_str(&String::from_utf8_lossy(chunk));
        pem.push('\n');
    }
    pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");
    let name = String::from_utf8_lossy(name);
    let line = if comment.is_empty() { format!("{name} {}", STANDARD.encode(&blob)) } else { format!("{name} {} {comment}", STANDARD.encode(&blob)) };
    KeyPair { private_pem: pem, public_line: line, fingerprint: fingerprint(&blob) }
}

/// Whether the OpenSSH version a server named (`OpenSSH_10.6p1`, as `sshd -V` or the banner says it)
/// takes the hybrid `ssh-mldsa44-ed25519` key: 10.6 or newer. An unknown text is no.
#[must_use]
pub fn openssh_takes_hybrid(version: &str) -> bool {
    openssh_version(version).is_some_and(|v| v >= (10, 6))
}

/// The major and minor number of an OpenSSH version text (`OpenSSH_9.6p1 Ubuntu-3ubuntu13`).
#[must_use]
pub fn openssh_version(version: &str) -> Option<(u32, u32)> {
    let rest = &version[version.find("OpenSSH_")? + "OpenSSH_".len()..];
    let mut numbers = rest.split(|c: char| !c.is_ascii_digit());
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

/// The suite of the strongest key type a server takes: the hybrid for OpenSSH 10.6 and newer,
/// Ed25519 for every other server (and for a server whose version is unknown).
#[must_use]
pub fn strongest_for(openssh: &str) -> SuiteId {
    if openssh_takes_hybrid(openssh) {
        SUITE_COMPAT_SSH_MLDSA44_ED25519
    } else {
        SUITE_COMPAT_SSH_ED25519
    }
}

/// Whether a key of this algorithm (an OpenSSH type name) has a post-quantum part.
#[must_use]
pub fn is_post_quantum(algorithm: &str) -> bool {
    ssh_sig_suite(algorithm).and_then(|suite| azul_crypto::registry::suite(suite).ok()).is_some_and(|suite| suite.sig_post_quantum())
}

/// Reads length-prefixed parts of the OpenSSH key format.
struct Cursor<'a> {
    buf: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.buf.split_first_chunk::<4>()?;
        self.buf = rest;
        Some(u32::from_be_bytes(*head))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.u32()?).ok()?;
        let (part, rest) = (self.buf.get(..length)?, self.buf.get(length..)?);
        self.buf = rest;
        Some(part)
    }
}

fn parse_openssh(body: &[u8]) -> Outcome<ParsedKey> {
    let invalid = || Words::new("azworkspace-ssh-key-invalid");
    let rest = body.strip_prefix(b"openssh-key-v1\0".as_slice()).ok_or_else(invalid)?;
    let mut cursor = Cursor { buf: rest };
    let cipher = cursor.string().ok_or_else(invalid)?;
    let _kdf = cursor.string().ok_or_else(invalid)?;
    let _options = cursor.string().ok_or_else(invalid)?;
    let count = cursor.u32().ok_or_else(invalid)?;
    if cipher != b"none" {
        return Err(Words::new("azworkspace-ssh-key-passphrase"));
    }
    if count != 1 {
        return Err(invalid());
    }
    let blob = cursor.string().ok_or_else(invalid)?;
    let algorithm = Cursor { buf: blob }.string().ok_or_else(invalid)?;
    let algorithm = String::from_utf8_lossy(algorithm).into_owned();
    Ok(ParsedKey {
        public_line: Some(format!("{algorithm} {}", STANDARD.encode(blob))),
        fingerprint: Some(fingerprint(blob)),
        algorithm,
    })
}

/// The type name and the private field of an OpenSSH key without a passphrase (for Ed25519 the
/// seed and the public key, for the hybrid the two seeds). A secret: for the paper backup only.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid`, or `azworkspace-ssh-key-passphrase` for a key with one.
pub fn private_field(text: &str) -> Outcome<(String, Zeroizing<Vec<u8>>)> {
    let invalid = || Words::new("azworkspace-ssh-key-invalid");
    let body: Zeroizing<String> = Zeroizing::new(text.trim().lines().map(str::trim).filter(|l| !l.starts_with("-----")).collect());
    let bytes = Zeroizing::new(STANDARD.decode(body.as_bytes()).map_err(|_| invalid())?);
    let rest = bytes.strip_prefix(b"openssh-key-v1\0".as_slice()).ok_or_else(invalid)?;
    let mut cursor = Cursor { buf: rest };
    if cursor.string().ok_or_else(invalid)? != b"none" {
        return Err(Words::new("azworkspace-ssh-key-passphrase"));
    }
    let (_kdf, _options) = (cursor.string().ok_or_else(invalid)?, cursor.string().ok_or_else(invalid)?);
    if cursor.u32().ok_or_else(invalid)? != 1 {
        return Err(invalid());
    }
    let _public = cursor.string().ok_or_else(invalid)?;
    let mut private = Cursor { buf: cursor.string().ok_or_else(invalid)? };
    let (one, two) = (private.u32().ok_or_else(invalid)?, private.u32().ok_or_else(invalid)?);
    if one != two {
        return Err(invalid());
    }
    let name = String::from_utf8_lossy(private.string().ok_or_else(invalid)?).into_owned();
    let _pub = private.string().ok_or_else(invalid)?;
    let field = Zeroizing::new(private.string().ok_or_else(invalid)?.to_vec());
    Ok((name, field))
}

/// The seed of a key for the paper backup: 32 bytes for Ed25519, 64 for the hybrid. `None` for a
/// type without one here.
#[must_use]
pub fn seed_of(name: &str, field: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let suite = ssh_sig_suite(name)?;
    let len = if suite == SUITE_COMPAT_SSH_ED25519 { 32 } else { SSH_MLDSA44_ED25519_SEED_BYTES };
    field.get(..len).map(|s| Zeroizing::new(s.to_vec()))
}

/// The key pair of the type of `suite` made again from its seed ([`seed_of`]).
///
/// # Errors
///
/// `azworkspace-ssh-key-type-unknown`, `azworkspace-ssh-key-invalid` for a seed of the wrong length,
/// `azworkspace-ssh-random-failed`.
pub fn pair_from_seed(suite: SuiteId, seed: &[u8], comment: &str) -> Outcome<KeyPair> {
    let name = ssh_sig_name(suite).ok_or_else(|| Words::new("azworkspace-ssh-key-type-unknown").arg("suite", suite.0))?;
    let invalid = || Words::new("azworkspace-ssh-key-invalid");
    let (public, secret): (Vec<u8>, Zeroizing<Vec<u8>>) = if suite == SUITE_COMPAT_SSH_ED25519 {
        let seed: &[u8; 32] = seed.try_into().map_err(|_| invalid())?;
        let public = ed25519_from_seed(seed).public();
        let mut secret = Zeroizing::new(seed.to_vec());
        secret.extend_from_slice(&public);
        (public.to_vec(), secret)
    } else {
        let seeds: &[u8; SSH_MLDSA44_ED25519_SEED_BYTES] = seed.try_into().map_err(|_| invalid())?;
        (ssh_mldsa44_ed25519_public(seeds), Zeroizing::new(seeds.to_vec()))
    };
    let mut check = [0u8; 4];
    OsRng.fill(&mut check).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
    Ok(openssh_pair(name.as_bytes(), &public, &secret, comment, check))
}

/// Reads the text of a private key: its algorithm and, when it can be told, its public half.
///
/// # Errors
///
/// A public key (not a private one), a PuTTY key, a key with a passphrase, or no key at all. The
/// problem never holds a part of the key.
pub fn parse_private(text: &str) -> Outcome<ParsedKey> {
    let trimmed = text.trim();
    let first = trimmed.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    if first == "-----BEGIN OPENSSH PRIVATE KEY-----" {
        let body: Zeroizing<String> = Zeroizing::new(trimmed.lines().map(str::trim).filter(|l| !l.starts_with("-----")).collect());
        let bytes = Zeroizing::new(STANDARD.decode(body.as_bytes()).map_err(|_| Words::new("azworkspace-ssh-key-invalid"))?);
        return parse_openssh(&bytes);
    }
    if first.starts_with("-----BEGIN ") && first.ends_with("PRIVATE KEY-----") {
        if trimmed.contains("ENCRYPTED") {
            return Err(Words::new("azworkspace-ssh-key-passphrase"));
        }
        let name = first
            .strip_prefix("-----BEGIN ")
            .and_then(|rest| rest.strip_suffix("PRIVATE KEY-----"))
            .unwrap_or_default()
            .trim();
        let algorithm = if name.is_empty() { "pkcs#8".to_string() } else { name.to_ascii_lowercase() };
        return Ok(ParsedKey { algorithm, public_line: None, fingerprint: None });
    }
    if first.starts_with("PuTTY-User-Key-File") {
        return Err(Words::new("azworkspace-ssh-key-putty"));
    }
    if first.starts_with("ssh-") || first.starts_with("ecdsa-") || first.starts_with("sk-") {
        return Err(Words::new("azworkspace-ssh-key-is-public"));
    }
    Err(Words::new("azworkspace-ssh-key-invalid"))
}

/// A label as a file name: letters, digits, hyphens and underscores, at most 40.
#[must_use]
pub fn clean_label(label: &str) -> String {
    let cleaned: String = label
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .take(40)
        .collect();
    if cleaned.is_empty() {
        "key".to_string()
    } else {
        cleaned
    }
}

/// Writes a new file that only its owner can read. Never overwrites: a name that is taken gets a
/// random suffix.
///
/// # Errors
///
/// `azworkspace-ssh-key-write-failed` with the folder.
pub fn write_private_file(dir: &Path, stem: &str, extension: &str, bytes: &[u8]) -> Outcome<PathBuf> {
    let failed = || Words::new("azworkspace-ssh-key-write-failed").arg("folder", dir.display());
    azul_storage::durable::create_private_dirs(dir).map_err(|_| failed())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    for attempt in 0..8u8 {
        let name = if attempt == 0 {
            format!("{stem}.{extension}")
        } else {
            let mut random = [0u8; 3];
            getrandom::getrandom(&mut random).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
            let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
            format!("{stem}-{suffix}.{extension}")
        };
        let path = dir.join(name);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                if azul_storage::durable::make_file_private(&path).and_then(|()| file.write_all(bytes)).is_err() {
                    drop(file);
                    // drop: what is left has no whole key in it, and the failed write is the answer
                    let _ = fs::remove_file(&path);
                    return Err(failed());
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(failed()),
        }
    }
    Err(failed())
}

/// Makes a key pair and writes the private key to a file in `keys_dir` (mode 0600), with the public
/// half beside it. For tools that have no key store: the test of a real server on a build runner,
/// and the fixtures of the tests. The app keeps a key it makes with [`generate_in_store`], which
/// writes no file.
///
/// # Errors
///
/// No random numbers, or the files cannot be written.
pub fn generate_and_store(keys_dir: &Path, label: &str) -> Outcome<KeyRef> {
    let label = clean_label(label);
    let pair = generate("azlin-workspace")?;
    let path = write_private_file(keys_dir, &label, "key", pair.private_pem.as_bytes())?;
    // the public half sits beside it; it is not a secret, and the user may copy it from there
    let mut public = path.clone().into_os_string();
    public.push(".pub");
    fs::write(PathBuf::from(public), format!("{}\n", pair.public_line)).map_err(|_| Words::new("azworkspace-ssh-key-write-failed").arg("folder", keys_dir.display()))?;
    Ok(KeyRef {
        label,
        path: path.to_string_lossy().into_owned(),
        algorithm: key_type(&pair.public_line),
        key_id: blob_of_line(&pair.public_line).ok().map(|blob| key_id(&blob)),
        public_line: Some(pair.public_line),
        fingerprint: Some(pair.fingerprint),
        generated: true,
    })
}

/// Makes an Ed25519 key pair and keeps the private key in the key store, in no file. The public half
/// is in the returned [`KeyRef`] (the user puts it on the server).
///
/// # Errors
///
/// No random numbers, or the key store refuses (`azworkspace-key-store-failed`).
pub fn generate_in_store(store: &dyn KeyStore, label: &str) -> Outcome<KeyRef> {
    generate_in_store_as(store, label, SUITE_COMPAT_SSH_ED25519)
}

/// Makes a key pair of the type of `suite` and keeps the private key in the key store, in no file.
///
/// # Errors
///
/// As [`generate_as`], or the key store refuses (`azworkspace-key-store-failed`).
pub fn generate_in_store_as(store: &dyn KeyStore, label: &str, suite: SuiteId) -> Outcome<KeyRef> {
    let label = clean_label(label);
    let pair = generate_as("azlin-workspace", suite)?;
    let KeyPair { private_pem, public_line, fingerprint } = pair;
    let private = Secret::from_string(private_pem);
    let id = blob_of_line(&public_line).ok().map(|blob| key_id(&blob));
    let key = KeyRef {
        label,
        path: String::new(),
        algorithm: key_type(&public_line),
        key_id: id,
        public_line: Some(public_line),
        fingerprint: Some(fingerprint),
        generated: true,
    };
    store.put(&key.store_name().unwrap_or_default(), &private)?;
    Ok(key)
}

/// The type name at the start of a public line (`ssh-ed25519 AAAA... comment`).
fn key_type(line: &str) -> String {
    line.split_whitespace().next().unwrap_or_default().to_string()
}

/// A key as the user gives it.
#[derive(Clone, Copy, Debug)]
pub enum Given<'a> {
    /// A file the user chose: used where it is.
    File(&'a Path),
    /// Text the user pasted. [`import`] refuses it with `azworkspace-ssh-key-paste-needs-store`: a
    /// pasted key is kept by [`import_pasted`], which has a key store to keep it in and writes no
    /// file. The variant stays until every caller has moved to [`import_pasted`].
    Pasted(&'a str),
}

/// What a pasted text is as a key text: line ends as in a file, no space around it, and the last
/// newline OpenSSH wants. Every intermediate copy is zeroed.
pub(crate) fn normalized(text: &str) -> Secret {
    let unix = Secret::from_string(text.replace("\r\n", "\n"));
    Secret::from_string(format!("{}\n", unix.expose().trim()))
}

/// A private key of the person's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnKey {
    File(PathBuf),
    Text(Secret),
}

/// Reads the key file that the person chose. It stays as it is.
///
/// # Errors
///
/// `azworkspace-ssh-key-too-big`, or `azworkspace-ssh-key-unreadable` with the path (also for a folder, or a pipe that would never end).
pub fn read_key_file(path: &Path, limits: &Limits) -> Outcome<Secret> {
    let unreadable = || Words::new("azworkspace-ssh-key-unreadable").arg("path", path.display());
    if !fs::metadata(path).map_err(|_| unreadable())?.is_file() {
        return Err(unreadable());
    }
    let file = fs::File::open(path).map_err(|_| unreadable())?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(limits.key_bytes as u64 + 1).read_to_end(&mut bytes).map_err(|_| unreadable())?;
    if bytes.len() > limits.key_bytes {
        return Err(Words::new("azworkspace-ssh-key-too-big").arg("max", limits.key_bytes));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| Words::new("azworkspace-ssh-key-invalid"))?;
    Ok(Secret::new(text))
}

/// Takes the private key the user pasted: reads it once to say what it is, refuses it if the
/// connection could not use it, and keeps it in `store`. The key is in no file; it is in memory
/// until this function returns, and then only in the key store. `pasted` is zeroed when it drops.
///
/// # Errors
///
/// Too big, a public key, a PuTTY key, a key with a passphrase, not a key (the words never hold a
/// part of the key), or the key store refuses (`azworkspace-key-store-failed`).
pub fn import_pasted(store: &dyn KeyStore, label: &str, pasted: Secret, limits: &Limits) -> Outcome<KeyRef> {
    let label = clean_label(label);
    if pasted.expose().len() > limits.key_bytes {
        return Err(Words::new("azworkspace-ssh-key-too-big").arg("max", limits.key_bytes));
    }
    let text = normalized(pasted.expose());
    drop(pasted);
    let parsed = parse_private(text.expose())?;
    let id = parsed.public_line.as_deref().and_then(|line| blob_of_line(line).ok()).map(|blob| key_id(&blob));
    let mut key = KeyRef {
        label,
        path: String::new(),
        algorithm: parsed.algorithm,
        key_id: id,
        public_line: parsed.public_line,
        fingerprint: parsed.fingerprint,
        generated: false,
    };
    if key.key_id.is_none() {
        // a key whose public half cannot be told has no id to tell it from another with the same
        // label: the label gets a number until it is free
        let base = key.label.clone();
        let mut number = 1u32;
        while store.get(&key.store_name().unwrap_or_default())?.is_some() {
            number += 1;
            key.label = format!("{base}-{number}");
        }
    }
    store.put(&key.store_name().unwrap_or_default(), &text)?;
    Ok(key)
}

/// Takes the key file the user chose. The file stays where it is: it is not copied, and its text
/// is read once to say what it is and refused if the connection could not use it. A key the user
/// pastes is [`import_pasted`]; no folder is written.
///
/// # Errors
///
/// Too big, unreadable, a public key, a PuTTY key, a key with a passphrase, not a key; a pasted
/// text (`azworkspace-ssh-key-paste-needs-store`).
pub fn import(_keys_dir: &Path, label: &str, given: Given<'_>, limits: &Limits) -> Outcome<KeyRef> {
    let label = clean_label(label);
    let path = match given {
        Given::File(path) => path,
        Given::Pasted(_) => return Err(Words::new("azworkspace-ssh-key-paste-needs-store")),
    };
    let text = read_key_file(path, limits)?;
    let parsed = parse_private(text.expose())?;
    Ok(KeyRef {
        label,
        path: path.to_string_lossy().into_owned(),
        algorithm: parsed.algorithm,
        key_id: parsed.public_line.as_deref().and_then(|line| blob_of_line(line).ok()).map(|blob| key_id(&blob)),
        public_line: parsed.public_line,
        fingerprint: parsed.fingerprint,
        generated: false,
    })
}

//! Who may vouch for an entry of the compile cache.
//!
//! An entry that comes from a place that is not trusted (a store on the internet) is believed only when
//!
//! 1. it carries a signature of suite 3 of azlin-crypto (`azul_crypto::sig`: Ed25519 and ML-DSA-87, both must verify),
//! 2. the signing key is in the pool list, a list the RELEASE key signed (azci reads it and never makes one),
//! 3. enough hosts of the list signed the same result (`AZCI_POOL_QUORUM`, else the `quorum N` that the signed list says, else 2 as soon as
//!    the list may be more than one host), and
//! 4. every file it names has the digest it names.
//!
//! All four are checked before a single file is written. A refusal is one line that names the check and the key id, and
//! the crate is compiled. The signed text starts with a fixed label and the suite id (`azci-cache-entry 1 suite 3`) and
//! holds the key the entry is kept under, so a signature made here is no mesh message, and an entry moved to another key
//! does not verify.
//!
//! The signing key of a machine is its mesh key, the file `node.key` (see `mesh/net/keys.rs`). It is read when an entry
//! is signed and never made at the start of a program. The release key is the public key the install scripts carry; a
//! build holds it from `AZCI_RELEASE_PUBLIC_KEY` at compile time, and a build without it refuses every pool list.
//! The same build holds the lowest serial of a pool list that it takes (`AZCI_POOL_LEAST_SERIAL`, the serial of the list that was
//! current when the release was made), so a machine with a fresh cache folder still refuses an older signed list that names a
//! signer who was removed.
//!
//! The release key never signs here: it signs the pool list outside of this program. A pool list is a plain text file (the first
//! line is its label, `azci-cache-pool-list 1 suite 3`) with a detached signature next to it (`<file>.sig`), made by the helper
//! that signs the releases (`azlin_sign`, the domain `azlin-install-manifest v1`) over the bytes of the file. `azci cache
//! pool-list text` prints the unsigned text, `azci cache pool-list verify FILE SIG` checks the pair with the release key.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use azul_crypto::{
    hash::HashRole,
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    vectors::{decode_hex, encode_hex},
    SuiteId,
};
use crate::cache::{self, Entry, Signer, FORMAT, POOL_SCOPE};

/// The suite the cache signs with: the hardest one for signatures.
pub const SUITE: SuiteId = SUITE_STRONG_1024;
/// The domain of the signature of an entry. A signature of one domain never verifies in another.
pub const DOMAIN_ENTRY: &str = "azci-cache-entry-v1";
/// The domain of the signature of an entry of the step cache (`cache_step.rs`).
pub const DOMAIN_STEP: &str = "azci-step-entry-v1";
/// The domain of the signature of the pool list: the one `azlin_sign` signs with and `azlin_verify` checks. The label in the first
/// line of the file is what tells a pool list from a manifest; no label is added to the bytes in code.
pub const DOMAIN_POOL: &str = "azlin-install-manifest v1";
/// First word of the signed text of an entry, then its version and `suite <n>`.
const LABEL_ENTRY: &str = "azci-cache-entry";
/// First word of the signed text of the pool list.
const LABEL_POOL: &str = "azci-cache-pool-list";
/// The version of the signed texts.
const TEXT_VERSION: u32 = 1;
/// The version of the signed text of an entry that names a lane: the fields of version 2 and the lane.
const TEXT_VERSION_LANE: u32 = 3;
/// The version of the signed text of an entry of another ecosystem than rustc: the text of version 1 and two fields more, the ecosystem and
/// the action, so no signature of an entry moves it to another ecosystem.
const TEXT_VERSION_ECOSYSTEMS: u32 = 2;
/// The largest pool list read, in bytes.
pub const MOST_POOL_LIST_BYTES: usize = 1 << 20;
/// Signers in one pool list.
pub const MOST_POOL_SIGNERS: usize = 64;
/// The most signers an entry has to agree for (`AZCI_POOL_QUORUM`).
pub const MOST_QUORUM: usize = 16;
/// Entries of different signers read for one key.
pub const MOST_CANDIDATES: usize = 32;
/// The largest key file read, in bytes.
const MOST_KEY_FILE_BYTES: usize = 16 << 10;
/// The largest signature set read, in bytes.
pub(crate) const MOST_SIG_BYTES: usize = 32 << 10;
/// The public key of the release, as the install scripts carry it, fixed when this program is built.
static RELEASE_KEY: Option<&str> = option_env!("AZCI_RELEASE_PUBLIC_KEY");
/// The lowest serial of a pool list that this build takes, as the release scripts carry it. The default is 0, which takes every
/// serial (the epoch file keeps the highest serial seen).
static LEAST_SERIAL: Option<&str> = option_env!("AZCI_POOL_LEAST_SERIAL");
/// A pool list issued longer ago than this many days is shown with its age.
pub const OLD_POOL_DAYS: u64 = 30;

/// The number in `text` (`AZCI_POOL_LEAST_SERIAL`); an absent or empty text gives 0, and a text that holds other characters than digits gives the reason.
fn least_serial_from(text: Option<&str>) -> Result<u64, String> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(0) };
    text.parse::<u64>().map_err(|_| format!("the lowest serial of this build is {text:?}, a count in digits is expected: the floor is the serial seen on this machine"))
}

/// The serial under which a pool list is refused: the highest serial seen on this machine, or the lowest serial of this build when
/// that is higher. A damaged text of the build says so on the error output, and the floor is the serial seen.
pub fn serial_floor(seen: u64) -> u64 {
    let least = least_serial_from(LEAST_SERIAL).unwrap_or_else(|why| {
        eprintln!("AzCI: {why}");
        0
    });
    seen.max(least)
}

fn label(what: &str, suite: u16) -> String {
    format!("{what} {TEXT_VERSION} suite {suite}\n")
}

fn label_of_version(what: &str, version: u32, suite: u16) -> String {
    format!("{what} {version} suite {suite}\n")
}

fn policy() -> Policy {
    Policy::strongest().at(crate::clock::now_s())
}

fn field(out: &mut Vec<u8>, name: &str, value: &str) {
    out.extend_from_slice(format!("{name} {}:", value.len()).as_bytes());
    out.extend_from_slice(value.as_bytes());
    out.push(b'\n');
}

/// The text a signature covers: the label, then every field that says what the entry is, each with its length (so no
/// value can run into the next). Outside the signature: the counts of runs (`verified`) and `bad`, which change after the
/// signing. An entry that comes from a store that is judged ([`Trust::judge`]) is used with both set to their start values.
pub fn entry_text(entry: &Entry, key: &str, suite: u16, key_id: &str) -> Vec<u8> {
    let other = entry.ecosystem != cache::RUST;
    let laned = !entry.lane.is_empty();
    let mut out = if laned {
        label_of_version(LABEL_ENTRY, TEXT_VERSION_LANE, suite)
    } else if other {
        label_of_version(LABEL_ENTRY, TEXT_VERSION_ECOSYSTEMS, suite)
    } else {
        label(LABEL_ENTRY, suite)
    }
    .into_bytes();
    field(&mut out, "format", &FORMAT.to_string());
    field(&mut out, "key", key);
    field(&mut out, "crate", &entry.crate_name);
    if other || laned {
        field(&mut out, "ecosystem", &entry.ecosystem);
        field(&mut out, "action", &entry.action);
    }
    if laned {
        field(&mut out, "lane", &entry.lane);
    }
    field(&mut out, "version", &entry.version);
    field(&mut out, "scope", &entry.scope);
    field(&mut out, "producer.azci", &entry.producer.azci);
    field(&mut out, "producer.rustc", &entry.producer.rustc);
    field(&mut out, "producer.os", &entry.producer.os);
    field(&mut out, "producer.arch", &entry.producer.arch);
    field(&mut out, "producer.node", &entry.producer.node);
    field(&mut out, "producer.at_s", &entry.producer.at_s.to_string());
    field(&mut out, "target", &entry.target);
    field(&mut out, "toolchain", &entry.toolchain);
    let m = &entry.meta;
    field(&mut out, "meta.profile", &m.profile);
    field(&mut out, "meta.target_cpu", &m.target_cpu);
    field(&mut out, "meta.edition", &m.edition);
    field(&mut out, "meta.inputs", &format!("{}|{}", m.in_files, m.in_bytes));
    field(&mut out, "meta.machine", &format!("{}|{}|{}", m.cores, m.memory, m.cpu));
    field(&mut out, "meta.registry", if m.registry { "yes" } else { "no" });
    field(&mut out, "compile_ms", &entry.compile_ms.to_string());
    field(&mut out, "stderr", &cache::blob_id(entry.stderr.as_bytes()));
    field(&mut out, "outputs", &entry.outputs.len().to_string());
    for o in &entry.outputs {
        field(&mut out, "output", &format!("{}|{}|{}", o.name, o.blob, o.size));
    }
    field(&mut out, "signer.suite", &suite.to_string());
    field(&mut out, "signer.key", key_id);
    out
}

/// What two entries must share to be the same result: the files, the messages. Not who made it, nor how long it took.
fn result_of(entry: &Entry) -> String {
    let mut text = String::new();
    for o in &entry.outputs {
        text.push_str(&format!("{}|{}|{}\n", o.name, o.blob, o.size));
    }
    text.push_str(&cache::blob_id(entry.stderr.as_bytes()));
    cache::id_of(HashRole::Content, &[text.as_bytes()])
}

/// A signing key of this machine, and the id of its public keys.
#[derive(Debug)]
pub struct Signing {
    keys: SigningKeys,
    key_id: String,
}

impl Signing {
    pub fn new(keys: SigningKeys) -> Result<Signing, String> {
        if keys.suite() != SUITE {
            return Err(format!("the key is of suite {}, the cache signs with suite {} only", keys.suite().0, SUITE.0));
        }
        let key_id = keys.verify_keys().bundle_id().to_hex();
        Ok(Signing { keys, key_id })
    }

    /// A new key, from the randomness of the operating system.
    pub fn generate() -> Result<Signing, String> {
        let (_, keys) = sig::sig_keygen(SUITE, &mut OsRng).map_err(|e| format!("no key was made: {e:?}"))?;
        Signing::new(keys)
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// The secret keys, for tests that sign as the release key does.
    #[cfg(test)]
    pub fn signing_keys(&self) -> &SigningKeys {
        &self.keys
    }

    pub fn verify_keys(&self) -> VerifyKeys {
        self.keys.verify_keys()
    }

    /// The public keys in hex: the text a pool list holds for a signer.
    pub fn public_hex(&self) -> String {
        encode_hex(&self.verify_keys().to_bytes())
    }
}

/// Where the key of this machine is kept: `node.key` in `$AZCI_MESH_HOME`, else in the node folder. A test holds it against [`sign_key_path`].
#[cfg(test)]
pub fn node_key_path(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let home = get("AZCI_MESH_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| crate::nodehome::node_dir_in(get).ok());
    home.map(|h| h.join("node.key"))
}

/// The name of the cache signing key file: it lives apart from `node.key`, in a folder of its own that jobs cannot read.
pub const SIGN_KEY_NAME: &str = "cache-sign.key";

/// Where the cache signing key of this machine is kept, in the order of the first that is set: the file named by
/// `AZCI_CACHE_SIGN_KEY`; `cache-sign.key` in the folder `AZCI_CACHE_SIGN_HOME` (a folder of the user that signs, where a separate
/// user exists); the folder `sign` of the mesh home (`AZCI_MESH_HOME`, else the node folder). The key of the mesh (`node.key`) is never
/// used to sign an entry.
pub fn sign_key_path(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(file) = get("AZCI_CACHE_SIGN_KEY").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(file));
    }
    if let Some(home) = get("AZCI_CACHE_SIGN_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(home).join(SIGN_KEY_NAME));
    }
    let home = get("AZCI_MESH_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| crate::nodehome::node_dir_in(get).ok());
    home.map(|h| h.join("sign").join(SIGN_KEY_NAME))
}

/// The first line of a `node.key` file.
pub const NODE_KEY_HEADER: &str = "azci-node-key 1";

/// The signing key of a key file: the first line is `header`, then the lines `suite=` and `sign=`; other lines (the secret of the id on
/// the network, `iroh=`) are the business of the mesh. `what` names the file in an error. The cache reads `node.key` through it and the
/// mesh reads `node.key` and `owner.key` through it.
pub fn parse_key_file(text: &str, header: &str, what: &str) -> Result<SigningKeys, String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(header) {
        return Err(format!("{what} is not of a version this AzCI reads ({header})"));
    }
    let (mut suite, mut sign) = (None, None);
    for line in lines {
        match line.split_once('=') {
            Some(("suite", v)) => suite = v.trim().parse::<u16>().ok(),
            Some(("sign", v)) => sign = Some(v.trim().to_string()),
            _ => {}
        }
    }
    let suite = SuiteId(suite.ok_or_else(|| format!("{what} has no suite"))?);
    let sign = sign.ok_or_else(|| format!("{what} has no signing key"))?;
    if sign.len() > MOST_KEY_FILE_BYTES * 2 {
        return Err("the signing key is longer than any key".to_string());
    }
    let bytes = decode_hex(&sign).ok_or("the signing key is not hex")?;
    SigningKeys::from_bytes(suite, &bytes).map_err(|e| format!("the signing key is not one: {e:?}"))
}

/// The key of a `node.key` file, for the cache.
pub fn parse_node_key(text: &str) -> Result<Signing, String> {
    Signing::new(parse_key_file(text, NODE_KEY_HEADER, "the key file")?)
}

/// The key in `path`; `None` when there is no such file (a machine that never made one signs no entry).
pub fn load_signing(path: &Path) -> Result<Option<Signing>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut text = String::new();
    file.take(MOST_KEY_FILE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() > MOST_KEY_FILE_BYTES {
        return Err(format!("{}: more than {MOST_KEY_FILE_BYTES} bytes, a key file is smaller", path.display()));
    }
    parse_node_key(&text).map(Some).map_err(|why| format!("{}: {why}", path.display()))
}

/// Makes the key file at `path` in the form the mesh reads (it also holds the secret of the id on the network). An existing
/// file is never overwritten. Only `azci cache pool-key --create` calls this.
pub fn create_node_key(path: &Path) -> Result<Signing, String> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(format!("{}: exists; a key file is never overwritten", path.display()));
    }
    let signing = Signing::generate()?;
    let mut seed = [0u8; 32];
    azul_crypto::Rng::fill(&mut OsRng, &mut seed).map_err(|_| "the system gave no randomness".to_string())?;
    let text = format!("{NODE_KEY_HEADER}\nsuite={}\niroh={}\nsign={}\n", SUITE.0, encode_hex(&seed), encode_hex(&signing.keys.to_bytes()));
    if let Some(parent) = path.parent() {
        crate::private::make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = crate::private::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::io::Write::write_all(&mut file, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(signing)
}

/// Makes the cache signing key at `path`: the file holds the signing key only (the mesh reads `node.key`, never this file), mode 0600,
/// in a folder with mode 0700. An existing file is never overwritten.
pub fn create_sign_key(path: &Path) -> Result<Signing, String> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(format!("{}: exists; a key file is never overwritten", path.display()));
    }
    let signing = Signing::generate()?;
    let text = format!("{NODE_KEY_HEADER}\nsuite={}\nsign={}\n", SUITE.0, encode_hex(&signing.keys.to_bytes()));
    if let Some(parent) = path.parent() {
        crate::private::make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = crate::private::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::io::Write::write_all(&mut file, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(signing)
}

/// The entry with its signature: `key` is the key it is kept under.
pub fn sign_entry(signing: &Signing, key: &str, entry: &Entry) -> Result<Entry, String> {
    let mut entry = entry.clone();
    entry.key = key.to_string();
    let text = entry_text(&entry, key, SUITE.0, &signing.key_id);
    let set = sig::sign(&policy(), &signing.keys, DOMAIN_ENTRY, &text, &mut OsRng).map_err(|e| format!("signing failed: {e:?}"))?;
    entry.signer = Some(Signer { suite: SUITE.0, key_id: signing.key_id.clone(), sig: encode_hex(&set.to_bytes()) });
    Ok(entry)
}

/// The signature of `text` in `domain`, as hex: what an entry of the step cache carries.
pub fn sign_bytes(signing: &Signing, domain: &str, text: &[u8]) -> Result<String, String> {
    let set = sig::sign(&policy(), &signing.keys, domain, text, &mut OsRng).map_err(|e| format!("signing failed: {e:?}"))?;
    Ok(encode_hex(&set.to_bytes()))
}

/// Whether `sig_hex` is a good signature of `keys` over `text` in `domain`.
pub fn check_bytes(keys: &VerifyKeys, domain: &str, text: &[u8], sig_hex: &str) -> Result<(), String> {
    if sig_hex.len() > MOST_SIG_BYTES * 2 {
        return Err("the signature is longer than any signature".to_string());
    }
    let bytes = decode_hex(sig_hex).ok_or("the signature is not hex")?;
    let policy = policy();
    let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|e| format!("the signature is malformed: {e}"))?;
    if set.suite != keys.suite {
        return Err("the signature set is of another suite".to_string());
    }
    match sig::verify(&policy, keys, domain, text, &set) {
        sig::Verdict::Verified(_) => Ok(()),
        sig::Verdict::Unverified(failure) => Err(format!("the signature does not verify ({:?})", failure.reason)),
    }
}

/// Whether the signature of `entry` is a good one of `keys` for the entry kept under `key`.
pub fn check_signature(entry: &Entry, key: &str, keys: &VerifyKeys) -> Result<(), String> {
    let signer = entry.signer.as_ref().ok_or("the entry has no signature")?;
    if signer.suite != keys.suite.0 || keys.suite != SUITE {
        return Err(format!("the signature is of suite {}, the key of suite {}", signer.suite, keys.suite.0));
    }
    let text = entry_text(entry, key, signer.suite, &signer.key_id);
    check_bytes(keys, DOMAIN_ENTRY, &text, &signer.sig)
}

/// The public key of the release (5,248 hex digits under suite 3), from a text. The message of a build without it is
/// `no release key in this build`.
pub fn release_key_from(hex: Option<&str>) -> Result<VerifyKeys, String> {
    let hex = hex.map(str::trim).filter(|h| !h.is_empty()).ok_or("no release key in this build")?;
    if hex.len() > MOST_KEY_FILE_BYTES * 2 {
        return Err("the release key of this build is longer than any key".to_string());
    }
    let bytes = decode_hex(hex).ok_or("the release key of this build is not hex")?;
    VerifyKeys::from_bytes(SUITE, &bytes).map_err(|e| format!("the release key of this build is not a suite 3 key: {e:?}"))
}

/// The release key this build holds.
pub fn release_key() -> Result<VerifyKeys, String> {
    release_key_from(RELEASE_KEY)
}

/// The id of the release key of this build (the id the install scripts print), or the reason there is none. Never the key.
pub fn release_key_line() -> String {
    match release_key() {
        Ok(keys) => format!("release key {}", keys.bundle_id().to_hex()),
        Err(why) => format!("release key: {why}"),
    }
}

/// The keys that may sign entries of the pool: a list the release key signed.
#[derive(Clone, Debug, Default)]
pub struct Pool {
    pub epoch: u64,
    pub issued_s: u64,
    signers: BTreeMap<String, VerifyKeys>,
    /// The host a signer runs on, as the release key wrote it into the list (`signer ID SUITE KEYS host NAME`). Signers of one host count once
    /// for a quorum.
    hosts: BTreeMap<String, String>,
    /// The release key wrote `lane required`: an entry is believed only when it names the lane `wasm` or `pin`.
    pub lane_required: bool,
    /// The release key wrote `quorum N`: how many hosts must have made an entry. One is enough only for a list that says so itself.
    pub quorum: Option<usize>,
}

impl Pool {
    /// How old the list is, when it was issued more than [`OLD_POOL_DAYS`] days before `now_s`.
    pub fn age_note(&self, now_s: u64) -> Option<String> {
        let days = now_s.saturating_sub(self.issued_s) / 86_400;
        (self.issued_s > 0 && days > OLD_POOL_DAYS).then(|| format!("the list is {days} days old"))
    }

    #[cfg(test)]
    pub fn new(epoch: u64, issued_s: u64, signers: &[VerifyKeys]) -> Pool {
        Pool { epoch, issued_s, signers: signers.iter().map(|k| (k.bundle_id().to_hex(), k.clone())).collect(), hosts: BTreeMap::new(), lane_required: false, quorum: None }
    }

    /// A pool whose signers run on the hosts named (`None`: the list does not say).
    #[cfg(test)]
    pub fn with_hosts(epoch: u64, issued_s: u64, signers: &[(VerifyKeys, Option<&str>)]) -> Pool {
        let mut pool = Pool::new(epoch, issued_s, &signers.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
        for (keys, host) in signers {
            if let Some(host) = host {
                pool.hosts.insert(keys.bundle_id().to_hex(), host.to_string());
            }
        }
        pool
    }

    /// How many hosts agree when these signers do: the hosts that the list names for them. A signer without one may be a second key of any of
    /// the others, so it is never one more; signers that all have none are one together.
    pub fn agreeing_hosts<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> usize {
        let (mut named, mut some) = (BTreeSet::new(), false);
        for id in ids {
            some = true;
            named.extend(self.hosts.get(id));
        }
        named.len().max(usize::from(some))
    }

    /// How many hosts the signers of the list may run on: a signer without a host may be on one of its own. So a list that does not say its
    /// hosts never needs fewer signers for it.
    pub fn groups(&self) -> usize {
        self.signers.keys().map(|id| self.hosts.get(id).unwrap_or(id)).collect::<BTreeSet<_>>().len()
    }

    /// The names of the hosts, for a line that a person reads.
    pub fn host_names(&self) -> Vec<&str> {
        self.hosts.values().map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect()
    }

    pub fn key(&self, id: &str) -> Option<&VerifyKeys> {
        self.signers.get(id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.signers.keys().cloned().collect()
    }
}

/// The first line of a pool list.
pub fn pool_first_line() -> String {
    format!("{LABEL_POOL} {TEXT_VERSION} suite {}", SUITE.0)
}

/// The text of a pool list, unsigned: the label line, the namespace, the serial (a higher one replaces a lower), the time, and one
/// line for each signer with the id and the public keys, sorted by id. The person who holds the release key signs the bytes of
/// the file outside of this program. It holds public keys only.
pub fn pool_list_text(serial: u64, issued_s: u64, signers: &[VerifyKeys]) -> Result<String, String> {
    let plain: Vec<(VerifyKeys, Option<String>)> = signers.iter().map(|k| (k.clone(), None)).collect();
    pool_list_text_with_hosts(serial, issued_s, &plain)
}

/// The most bytes of the name of a host in a pool list.
pub const MOST_HOST_BYTES: usize = 64;

/// A host name of a pool list: ASCII letters, digits, `.`, `-` and `_`, at most [`MOST_HOST_BYTES`].
fn host_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= MOST_HOST_BYTES && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// [`pool_list_text`] with the host each signer runs on: signers of one host count once for a quorum.
pub fn pool_list_text_with_hosts(serial: u64, issued_s: u64, signers: &[(VerifyKeys, Option<String>)]) -> Result<String, String> {
    pool_list_text_full(serial, issued_s, signers, false, None)
}

/// [`pool_list_text`] with the line `lane required` when `lane_required` is set: readers then believe entries of the lanes `wasm` and `pin` only.
pub fn pool_list_text_lane(serial: u64, issued_s: u64, signers: &[VerifyKeys], lane_required: bool) -> Result<String, String> {
    let plain: Vec<(VerifyKeys, Option<String>)> = signers.iter().map(|k| (k.clone(), None)).collect();
    pool_list_text_full(serial, issued_s, &plain, lane_required, None)
}

/// The pool list text with hosts, the lane line and the line `quorum N`. An azci before 0.2.1 refuses a list with that line.
pub fn pool_list_text_full(serial: u64, issued_s: u64, signers: &[(VerifyKeys, Option<String>)], lane_required: bool, quorum: Option<usize>) -> Result<String, String> {
    if quorum.is_some_and(|n| !(1..=MOST_QUORUM).contains(&n)) {
        return Err(format!("the quorum of a pool list is 1 to {MOST_QUORUM}"));
    }
    if serial == 0 {
        return Err("the serial of a pool list starts at 1".to_string());
    }
    if signers.is_empty() {
        return Err("a pool list names at least one signer".to_string());
    }
    if signers.len() > MOST_POOL_SIGNERS {
        return Err(format!("{} signers are more than a pool list holds ({MOST_POOL_SIGNERS})", signers.len()));
    }
    let mut listed: BTreeMap<String, String> = BTreeMap::new();
    for (keys, host) in signers {
        let id = keys.bundle_id().to_hex();
        if let Some(host) = host {
            if !host_name_ok(host) {
                return Err(format!("the host name `{}` of the signer {id} is letters, digits, . - _ and at most {MOST_HOST_BYTES} bytes", host.chars().take(20).collect::<String>()));
            }
        }
        if keys.suite != SUITE {
            return Err(format!("the signer {id} is of suite {}, a pool list holds suite {} keys", keys.suite.0, SUITE.0));
        }
        let line = match host {
            Some(host) => format!("{} {} host {host}", SUITE.0, encode_hex(&keys.to_bytes())),
            None => format!("{} {}", SUITE.0, encode_hex(&keys.to_bytes())),
        };
        if listed.insert(id.clone(), line).is_some() {
            return Err(format!("the signer {id} is named twice"));
        }
    }
    let named: BTreeSet<&str> = signers.iter().filter_map(|(_, host)| host.as_deref()).collect();
    if let Some(quorum) = quorum.filter(|n| *n > named.len().max(1)) {
        return Err(format!("the list names {} hosts, so {quorum} of them can never agree", named.len()));
    }
    let mut text = format!("{}\nnamespace {POOL_SCOPE}\nserial {serial}\nissued {issued_s}\n", pool_first_line());
    if lane_required {
        text.push_str("lane required\n");
    }
    if let Some(quorum) = quorum {
        text.push_str(&format!("quorum {quorum}\n"));
    }
    for (id, line) in &listed {
        text.push_str(&format!("signer {id} {line}\n"));
    }
    Ok(text)
}

/// A pool list and its signature, made in tests with a release key made there.
#[cfg(test)]
pub fn make_pool_list(release: &SigningKeys, serial: u64, issued_s: u64, signers: &[VerifyKeys]) -> Result<(String, Vec<u8>), String> {
    let text = pool_list_text(serial, issued_s, signers)?;
    let sig = seal_pool_list(release, text.as_bytes())?;
    Ok((text, sig))
}

/// The detached signature of the bytes of a pool list, made as `azlin_sign sign` makes it.
#[cfg(test)]
pub fn seal_pool_list(release: &SigningKeys, text: &[u8]) -> Result<Vec<u8>, String> {
    let set = sig::sign(&Policy::strongest(), release, DOMAIN_POOL, text, &mut OsRng).map_err(|e| format!("signing failed: {e:?}"))?;
    Ok(set.to_bytes())
}

/// The next line of a pool list, which must start with `word `.
fn pool_line_of<'a>(lines: &mut std::str::Lines<'a>, word: &str) -> Result<&'a str, String> {
    let line = lines.next().ok_or_else(|| format!("the pool list ends before the line `{word}`"))?;
    line.strip_prefix(word).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| format!("the pool list has `{line}` where the line `{word}` belongs"))
}

fn pool_number(text: &str, word: &str) -> Result<u64, String> {
    text.parse::<u64>().map_err(|_| format!("the pool list has `{text}` for {word}, which is no number"))
}

/// Reads the text of a pool list (not its signature): the lines of `pool_list_text` and no others. A serial under `least_serial` is
/// refused.
fn parse_pool_list_text(bytes: &[u8], least_serial: u64) -> Result<Pool, String> {
    if bytes.len() > MOST_POOL_LIST_BYTES {
        return Err(format!("the pool list is {} bytes (at most {MOST_POOL_LIST_BYTES})", bytes.len()));
    }
    let text = std::str::from_utf8(bytes).ok().filter(|t| t.is_ascii()).ok_or("the pool list is not plain ASCII text")?;
    if !text.ends_with('\n') {
        return Err("the last line of the pool list has no line end".to_string());
    }
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("");
    if first != pool_first_line() {
        return Err(format!("the first line of the pool list is `{}`, not `{}`", first.chars().take(60).collect::<String>(), pool_first_line()));
    }
    let namespace = pool_line_of(&mut lines, "namespace")?;
    if namespace != POOL_SCOPE {
        return Err(format!("the pool list is for another namespace than {POOL_SCOPE}"));
    }
    let serial = pool_number(pool_line_of(&mut lines, "serial")?, "serial")?;
    let issued_s = pool_number(pool_line_of(&mut lines, "issued")?, "issued")?;
    if serial < least_serial {
        return Err(format!("the pool list has serial {serial}, an older one than the {least_serial} that this machine has seen or this build requires"));
    }
    let mut signers = BTreeMap::new();
    let mut hosts = BTreeMap::new();
    let mut lane_required = false;
    let mut quorum = None;
    for line in lines {
        if let Some(number) = line.strip_prefix("quorum ") {
            let said = pool_number(number, "quorum")?;
            let hosts = usize::try_from(said).ok().filter(|n| (1..=MOST_QUORUM).contains(n) && n.to_string() == number).ok_or_else(|| format!("the pool list has the quorum {said}, it is 1 to {MOST_QUORUM}"))?;
            if quorum.replace(hosts).is_some() {
                return Err("the pool list says its quorum twice".to_string());
            }
            continue;
        }
        if line == "lane required" {
            lane_required = true;
            continue;
        }
        if signers.len() >= MOST_POOL_SIGNERS {
            return Err(format!("the pool list names more than {MOST_POOL_SIGNERS} signers"));
        }
        let rest = line.strip_prefix("signer ").ok_or_else(|| format!("the pool list has the line `{}` where a signer belongs", line.chars().take(40).collect::<String>()))?;
        let fields: Vec<&str> = rest.split(' ').collect();
        let (id, suite, hex, host) = match fields.as_slice() {
            &[id, suite, hex] => (id, suite, hex, None),
            &[id, suite, hex, "host", name] if host_name_ok(name) => (id, suite, hex, Some(name)),
            other => return Err(format!("a signer line of the pool list has {} fields, it has 3 (or 5 with a host)", other.len())),
        };
        let bytes = Some(hex).filter(|k| k.len() <= MOST_KEY_FILE_BYTES * 2).and_then(decode_hex).ok_or("a signer without keys")?;
        let suite = suite.parse::<u16>().unwrap_or(0);
        let keys = VerifyKeys::from_bytes(SuiteId(suite), &bytes).map_err(|e| format!("the signer {id} has no usable keys: {e:?}"))?;
        if keys.suite != SUITE || keys.bundle_id().to_hex() != id {
            return Err(format!("the signer {id} is not a suite {} key of that id", SUITE.0));
        }
        if signers.insert(id.to_string(), keys).is_some() {
            return Err(format!("the signer {id} is named twice"));
        }
        if let Some(host) = host {
            hosts.insert(id.to_string(), host.to_string());
        }
    }
    if signers.is_empty() {
        return Err("the pool list names no signer".to_string());
    }
    Ok(Pool { epoch: serial, issued_s, signers, hosts, lane_required, quorum })
}

/// The kinds of text that the release key signs. All of them are signed under one domain, so the first line of a text says which kind it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedText {
    /// Who may write into the shared cache.
    PoolList,
    /// Which tools and modules of the store this azci runs.
    ToolsList,
    /// The size and the SHA-384 of one program of azci.
    ProgramRecord,
    /// The files of a release of azci.
    ManifestOfAzci,
    /// The files of a release of any program, or those of the mail server.
    Manifest,
}

impl SignedText {
    pub const ALL: [SignedText; 5] = [SignedText::PoolList, SignedText::ToolsList, SignedText::ProgramRecord, SignedText::ManifestOfAzci, SignedText::Manifest];

    /// How the messages name it.
    pub fn name(self) -> &'static str {
        match self {
            SignedText::PoolList => "pool list",
            SignedText::ToolsList => "tools list",
            SignedText::ProgramRecord => "program record",
            SignedText::ManifestOfAzci => "manifest of azci",
            SignedText::Manifest => "manifest",
        }
    }

    /// The first lines that a text of this kind may have.
    pub fn first_lines(self) -> Vec<String> {
        match self {
            SignedText::PoolList => vec![pool_first_line()],
            SignedText::ToolsList => vec![crate::tools_list::FIRST_LINE.to_string()],
            SignedText::ProgramRecord => vec![crate::update_record::FIRST_LINE.to_string()],
            SignedText::ManifestOfAzci => vec!["azlin-install-manifest 1".to_string(), "azlin-install-manifest 2".to_string()],
            SignedText::Manifest => vec!["azlin-install-manifest 1".to_string(), "azlin-install-manifest 2".to_string(), "azlin-mail-server 1".to_string()],
        }
    }
}

/// Checks a text of the release as the release check does (the bytes of the file, its detached signature, the release key, domain
/// `azlin-install-manifest v1`, suite 3 and post-quantum). The first line has to be one of `kind`: a signed manifest, for example, is refused
/// where a tools list belongs.
pub fn verify_release_text(kind: SignedText, text: &[u8], signature: &[u8], release: &VerifyKeys, most_text: usize) -> Result<(), String> {
    let what = kind.name();
    let first = text.split(|byte| *byte == b'\n').next().unwrap_or(&[]);
    let known = kind.first_lines();
    if !known.iter().any(|line| line.as_bytes() == first) {
        let shown: String = String::from_utf8_lossy(first).chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(60).collect();
        return Err(format!("the first line of the {what} is `{shown}`, and `{}` belongs there", known.join("` or `")));
    }
    if text.len() > most_text {
        return Err(format!("the {what} is {} bytes (at most {most_text})", text.len()));
    }
    if signature.len() > MOST_SIG_BYTES {
        return Err(format!("the signature of the {what} is {} bytes (at most {MOST_SIG_BYTES})", signature.len()));
    }
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(signature, &policy.limits).map_err(|e| format!("the signature of the {what} is malformed: {e}"))?;
    if set.suite != SUITE {
        return Err(format!("the signature of the {what} is under suite {}, the release key is suite {}", set.suite.0, SUITE.0));
    }
    match sig::verify(&policy, release, DOMAIN_POOL, text, &set) {
        sig::Verdict::Verified(v) if v.suite == SUITE && v.post_quantum => Ok(()),
        sig::Verdict::Verified(_) => Err(format!("the {what} verified, but not under the post-quantum suite 3")),
        sig::Verdict::Unverified(failure) => Err(format!("the {what} is not signed by the release key {} ({:?})", release.bundle_id().to_hex(), failure.reason)),
    }
}

/// Checks a pool list with [`verify_release_text`] and then reads it. Every field is read from a verified file.
pub fn verify_pool_list(text: &[u8], signature: &[u8], release: &VerifyKeys, least_serial: u64) -> Result<Pool, String> {
    verify_release_text(SignedText::PoolList, text, signature, release, MOST_POOL_LIST_BYTES)?;
    parse_pool_list_text(text, least_serial)
}

/// The file with the signature of the pool list in `path`: the same name and `.sig`.
pub fn signature_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".sig");
    PathBuf::from(name)
}

/// Where the pool list is kept when `AZCI_CACHE_POOL_LIST` does not say.
pub fn default_pool_path(dir: &Path) -> PathBuf {
    dir.join("pool-list")
}

/// The highest serial seen, from `epoch_file`: 0 when the file is missing. A file that fails to read or holds more than a serial
/// is an error that names it, since a list with a lower serial than the one seen must stay refused.
fn read_epoch(epoch_file: &Path) -> Result<u64, String> {
    match fs::read_to_string(epoch_file) {
        Ok(text) => text.trim().parse::<u64>().map_err(|_| format!("{}: the highest serial seen is damaged ({:?})", epoch_file.display(), text.trim())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(format!("{}: {e}", epoch_file.display())),
    }
}

/// Keeps `epoch` as the highest serial seen: a file of its own that is renamed over `epoch_file`. A list whose serial fails to be kept
/// is refused, so a lower one stays refused at the next call.
fn keep_epoch(epoch_file: &Path, epoch: u64) -> Result<(), String> {
    crate::fsio::write_private(epoch_file, epoch.to_string())
        .map_err(|why| format!("{}: writing the serial {epoch} of the pool list failed ({why}): the list is refused", epoch_file.display()))
}

/// The pool list in `path` and `<path>.sig`, verified with `release`; the highest serial seen is kept in `epoch_file` and a lower
/// one is refused afterwards, as is a serial under the lowest one of this build.
pub fn pool_from_files(path: &Path, epoch_file: &Path, release: &VerifyKeys) -> Result<Pool, String> {
    pool_from_files_over(path, epoch_file, release, serial_floor(0))
}

/// [`pool_from_files`] with the lowest serial of the build given (a test names its own). A serial that fails to be written to
/// `epoch_file` is an error, so that every list that is taken is also remembered and an older list is refused after it.
fn pool_from_files_over(path: &Path, epoch_file: &Path, release: &VerifyKeys, built_in: u64) -> Result<Pool, String> {
    let text = crate::fsio::read_capped(path, MOST_POOL_LIST_BYTES).map_err(|why| format!("pool list {why}"))?;
    let signature = crate::fsio::read_capped(&signature_path(path), MOST_SIG_BYTES).map_err(|why| format!("pool list signature {why}"))?;
    let seen = read_epoch(epoch_file)?;
    let pool = verify_pool_list(&text, &signature, release, seen.max(built_in))?;
    if pool.epoch > seen {
        keep_epoch(epoch_file, pool.epoch)?;
    }
    Ok(pool)
}

/// What the judgement of the entries of a key comes to.
#[derive(Debug)]
pub enum Judgement {
    /// The entry to use: signed, in the pool, and enough signers agree.
    Use(Entry),
    /// Signers of the pool disagree on the result: neither is used. The entry comes back marked bad.
    Disagree(Entry, String),
    /// None is used; the line names the check and the key id.
    Refused(String),
}

/// How to treat entries of an untrusted store, and what this machine signs with.
pub struct Trust {
    /// `AZCI_POOL_QUORUM` when it is set; else the default of [`Trust::quorum_for`].
    quorum: Option<usize>,
    node_key: Option<PathBuf>,
    /// The signer process that signs instead of this one (`AZCI_CACHE_SIGNER_SOCKET`), when one is set up.
    signer: Option<crate::cache_signer::Remote>,
    pool: PoolSource,
    /// Whether the entries of a peer (a node over ssh or the mesh) are believed before a pool list is set up: only when the owner says so
    /// (`[cache] peer_trust = "owner"` in ci.toml).
    peers_trusted: bool,
    /// The file that gets one line for each entry accepted from an untrusted store.
    audit: Option<PathBuf>,
}

enum PoolSource {
    /// A pool list already read, or the reason there is none.
    Fixed(Result<Pool, String>),
    /// A file, read with the release key of this build when it is needed.
    File { path: PathBuf, epoch_file: PathBuf },
}

impl Default for Trust {
    /// No signing, and no pool list: what another store answers is refused.
    fn default() -> Trust {
        Trust { quorum: Some(1), node_key: None, signer: None, pool: PoolSource::Fixed(Err("no pool list is set up".to_string())), peers_trusted: false, audit: None }
    }
}

/// `AZCI_POOL_QUORUM`: how many signers must agree. At least 1, at most [`MOST_QUORUM`]. With a text that is no number the pool list decides
/// ([`Trust::quorum_for`]), and a line says so: a typing error never makes one signer enough.
fn quorum_from(named: Option<&str>) -> Option<usize> {
    let Some(text) = named.map(str::trim).filter(|t| !t.is_empty()) else { return None };
    match text.parse::<usize>() {
        Ok(n) if (1..=MOST_QUORUM).contains(&n) => Some(n),
        Ok(n) => {
            let used = n.clamp(1, MOST_QUORUM);
            eprintln!("AzCI: compile cache: AZCI_POOL_QUORUM={text} is outside 1 to {MOST_QUORUM}: {used} is used");
            Some(used)
        }
        Err(_) => {
            eprintln!("AzCI: compile cache: AZCI_POOL_QUORUM={text} is no number: the quorum of the pool list is used");
            None
        }
    }
}

impl Trust {
    /// Trust as the environment sets it: the cache signing key of the machine ([`sign_key_path`]), the pool list
    /// (`AZCI_CACHE_POOL_LIST`, else `pool-list` in `dir`, with its signature in `pool-list.sig`) and `AZCI_POOL_QUORUM`. No file is read here: they are read
    /// when an entry is signed or judged.
    pub fn from_get(get: &dyn Fn(&str) -> Option<String>, dir: &Path) -> Trust {
        let path = get("AZCI_CACHE_POOL_LIST").filter(|v| !v.is_empty()).map_or_else(|| default_pool_path(dir), PathBuf::from);
        Trust {
            quorum: quorum_from(get("AZCI_POOL_QUORUM").as_deref()),
            node_key: sign_key_path(get),
            signer: crate::cache_signer::socket_path(get).map(crate::cache_signer::Remote::new),
            pool: PoolSource::File { path, epoch_file: dir.join("pool-epoch") },
            peers_trusted: crate::mesh::settings::cache_peer_trust_setting().as_deref() == Some("owner"),
            audit: Some(dir.join("cache-audit.log")),
        }
    }

    /// For tests: signing from `node_key` (if the file is there), the pool as given.
    #[cfg(test)]
    pub fn new(quorum: usize, node_key: Option<PathBuf>, pool: Result<Pool, String>) -> Trust {
        Trust { quorum: Some(quorum.clamp(1, MOST_QUORUM)), node_key, signer: None, pool: PoolSource::Fixed(pool), peers_trusted: true, audit: None }
    }

    /// Whether the entries of a peer are believed as they are while no pool list is set up (`[cache] peer_trust = "owner"` in ci.toml).
    pub fn peers_trusted(&self) -> bool {
        self.peers_trusted
    }

    /// This trust with an audit file: one line for each entry that a judgement accepts.
    #[cfg(test)]
    #[must_use]
    pub fn with_audit(mut self, file: PathBuf) -> Trust {
        self.audit = Some(file);
        self
    }

    /// This trust with the peer rule set: true believes the entries of a peer as they are while no pool list is set up.
    #[cfg(test)]
    #[must_use]
    pub fn with_peer_trust(mut self, owner: bool) -> Trust {
        self.peers_trusted = owner;
        self
    }

    /// Adds the line of an accepted entry to the audit file: the time, the key, the signers that agreed, the lane and the crate.
    fn note_accepted(&self, key: &str, entry: &Entry, signers: &[&str]) {
        let Some(file) = &self.audit else { return };
        let lane = if entry.lane.is_empty() { "unnamed" } else { entry.lane.as_str() };
        let line = format!("{} accepted key {key} signers {} lane {lane} crate {} {}\n", crate::clock::now_s(), signers.join(","), entry.crate_name, entry.version);
        let written = file
            .parent()
            .map_or(Ok(()), crate::private::make_folder)
            .and_then(|()| crate::private::append(file))
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        if let Err(why) = written {
            eprintln!("AzCI: compile cache: the audit line could not be written to {}: {why}", file.display());
        }
    }

    /// This trust with a signer process that signs instead of a key file.
    #[must_use]
    pub fn with_signer(mut self, remote: crate::cache_signer::Remote) -> Trust {
        self.signer = Some(remote);
        self
    }

    /// The quorum of the environment; 1 when it is not set (see [`Trust::quorum_for`] for the quorum a pool list gets).
    pub fn quorum(&self) -> usize {
        self.quorum.unwrap_or(1)
    }

    /// How many hosts must agree for `pool`: `AZCI_POOL_QUORUM` when it is set; else what the signed list says itself (`quorum N`); else 2
    /// when its signers may be on two hosts ([`Pool::groups`]), else 1.
    pub fn quorum_for(&self, pool: &Pool) -> usize {
        self.quorum.or(pool.quorum).unwrap_or_else(|| if pool.groups() >= 2 { 2 } else { 1 })
    }

    /// Whether a pool list is set: a pool read already, or a file at the place of the pool list. A file that this user may not read counts as set, so
    /// its rules hold and the entries of others are refused until it can be read.
    pub fn pool_is_set(&self) -> bool {
        match &self.pool {
            PoolSource::Fixed(pool) => pool.is_ok(),
            PoolSource::File { path, .. } => !matches!(fs::symlink_metadata(path), Err(why) if why.kind() == std::io::ErrorKind::NotFound),
        }
    }

    /// The line of a refusal: the check that failed and the id of the key it concerns.
    pub fn refusal(check: &str, key_id: &str, detail: &str) -> String {
        format!("entry refused, check {check}, key {key_id}: {detail}")
    }

    /// The pool list, read now.
    pub fn pool(&self) -> Result<Pool, String> {
        match &self.pool {
            PoolSource::Fixed(pool) => pool.clone(),
            PoolSource::File { path, epoch_file } => pool_from_files(path, epoch_file, &release_key()?),
        }
    }

    /// The entry signed with this machine's key; the entry itself when there is no key file. A key file that cannot be read
    /// is an error.
    pub fn sign(&self, key: &str, entry: &Entry) -> Result<Entry, String> {
        if let Some(remote) = &self.signer {
            return remote.sign_entry(key, entry);
        }
        let Some(path) = &self.node_key else { return Ok(entry.clone()) };
        // the process that holds the signing key is not dumpable: a job of the same user cannot read its memory
        crate::landlock::keep_memory_private();
        match load_signing(path)? {
            Some(signing) => sign_entry(&signing, key, entry),
            None => Ok(entry.clone()),
        }
    }

    /// Judges the entries an untrusted store holds for `key`.
    pub fn judge(&self, key: &str, candidates: Vec<Entry>) -> Judgement {
        let pool = match self.pool() {
            Ok(pool) => pool,
            Err(why) => return Judgement::Refused(Self::refusal("pool list", "none", &why)),
        };
        let mut first_refusal: Option<String> = None;
        let mut good: Vec<(String, Entry)> = Vec::new();
        for entry in candidates.into_iter().take(MOST_CANDIDATES) {
            match Self::admit(&pool, key, &entry) {
                Ok(id) => good.push((id, entry)),
                Err(line) => {
                    first_refusal.get_or_insert(line);
                }
            }
        }
        let Some((_, first)) = good.first() else {
            return Judgement::Refused(first_refusal.unwrap_or_else(|| Self::refusal("signature", "none", "no entry")));
        };
        let results: BTreeSet<String> = good.iter().map(|(_, e)| result_of(e)).collect();
        if results.len() > 1 {
            let ids: Vec<&str> = good.iter().map(|(id, _)| id.as_str()).collect();
            let line = Self::refusal("agreement", &ids.join(" and "), "these signers made different files for one key: neither is used");
            let mut bad = first.clone();
            bad.bad = true;
            return Judgement::Disagree(bad, line);
        }
        // signers of one host count once: a host that is taken over signs with every key it holds
        let signers = pool.agreeing_hosts(good.iter().map(|(id, _)| id.as_str()));
        let quorum = self.quorum_for(&pool);
        if signers < quorum {
            let ids: Vec<&str> = good.iter().map(|(id, _)| id.as_str()).collect();
            let detail = format!("{signers} of {quorum} hosts agree, which is not enough");
            return Judgement::Refused(Self::refusal("quorum", &ids.join(" and "), &detail));
        }
        // the marks outside the signature were written by whoever kept the document; a judged store gives them their start values,
        // so an edit of the stored text leaves a good entry good and a new entry unverified
        let mut used = first.clone();
        used.bad = false;
        used.verified = 0;
        let ids: Vec<&str> = good.iter().map(|(id, _)| id.as_str()).collect::<BTreeSet<_>>().into_iter().collect();
        self.note_accepted(key, &used, &ids);
        Judgement::Use(used)
    }

    /// The key id of the signer when the entry is signed for `key` by a key of the pool; the line of the refusal otherwise.
    fn admit(pool: &Pool, key: &str, entry: &Entry) -> Result<String, String> {
        let Some(signer) = &entry.signer else {
            return Err(Self::refusal("signature", "none", "the entry has no signature"));
        };
        let id = signer.key_id.as_str();
        if entry.key != key {
            return Err(Self::refusal("key", id, &format!("the entry is for the key {} and was asked for as {key}", entry.key)));
        }
        if entry.scope != POOL_SCOPE {
            return Err(Self::refusal("scope", id, &format!("the scope is {}, not {POOL_SCOPE}", entry.scope)));
        }
        if entry.lane == "native" {
            return Err(Self::refusal("lane", id, "the entry names the lane native, and the outputs of a native lane stay out of the pool"));
        }
        if pool.lane_required && !matches!(entry.lane.as_str(), "wasm" | "pin") {
            return Err(Self::refusal("lane", id, "the pool list asks for the lane wasm or pin, and the entry names another or none"));
        }
        let Some(keys) = pool.key(id) else {
            return Err(Self::refusal("signer", id, "this key is not in the pool list"));
        };
        if keys.bundle_id().to_hex() != id {
            return Err(Self::refusal("signer", id, "the pool list holds other keys under this id"));
        }
        check_signature(entry, key, keys).map_err(|why| Self::refusal("signature", id, &why))?;
        Ok(id.to_string())
    }
}

#[cfg(test)]
#[path = "cache_trust_test.rs"]
mod tests;

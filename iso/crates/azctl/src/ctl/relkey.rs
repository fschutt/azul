//! The release keys on the owner's machine (planning/architecture.md §2.19). A key is suite 3
//! (Ed25519 and ML-DSA-87) from a 32-byte seed: [`azlin_proto::relkey`].
//!
//! * **The production key** lives in the macOS Keychain behind a fingerprint for every signature
//!   ([`super::relvault`]), or on an offline machine as a sealed export, which signs what is carried
//!   to it ([`offline_sign`]). Never in a file of this machine, a variable, an argument or CI.
//! * **The next key** is made whole on the offline machine ([`offline_export`]) and compiled into
//!   the images beside the current one. A rotation takes it into the Keychain ([`key_import`]) once
//!   every server runs an image that trusts it, and a new next key goes into the image after that.
//! * **The dev key** (`dev/state/release-dev.key.sealed`, sealed with a passphrase) and the suites'
//!   run key are test keys: another kind of key ([`Purpose::Test`]), which no release build trusts
//!   and no release image takes.
//!
//! The backup is 2-of-3 shares of the 32-byte seed (azlin_proto::shamir): A for the paired
//! phone, B a passphrase-sealed file, C a printed sheet. A is made from B and C at pairing
//! ([`share_a`]), on the split's own polynomials: a re-split would leave B and C on a polynomial
//! no longer in use, and only they would rebuild the key.

use std::path::{Path, PathBuf};

use azlin_proto::relkey::{Purpose, ReleaseKey};
use serde_json::json;
use zeroize::Zeroizing;

use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

/// The sealed dev key and its public half, in the dev state directory.
pub const DEV_SEALED: &str = "release-dev.key.sealed";
pub const DEV_PUB: &str = "release-dev.pub";
/// The key the automated suites sign test images with: made for the environment's run in its own
/// state directory, plain (no prompt), and gone with the run (`dev down --wipe`).
pub const RUN_KEY: &str = "release-run.key";

/// The argon2id cost of a sealed file, stored in it so a file reads back whatever the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub memory_kib: u32,
    pub passes: u32,
}

/// What a sealed release key or share costs to open: the keychain file's cost.
pub const COST: Cost = Cost {
    memory_kib: 64 * 1024,
    passes: 3,
};

const SEAL_MAGIC: &[u8; 8] = b"AZSEAL1\n";

/// The key a passphrase and a salt give (argon2id, one lane): the keychain file's key too.
pub fn derive_key(pass: &str, salt: &[u8], cost: Cost) -> Result<Zeroizing<[u8; 32]>, String> {
    let mut out = Zeroizing::new([0u8; 32]);
    let params = argon2::Params::new(cost.memory_kib, cost.passes, 1, Some(32))
        .map_err(|e| format!("argon2 parameters: {e}"))?;
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, &mut *out)
        .map_err(|e| format!("argon2: {e}"))?;
    Ok(out)
}

/// `plaintext` sealed under `pass`: magic, cost, a fresh salt and nonce, XSalsa20-Poly1305.
pub fn seal(pass: &str, plaintext: &[u8], cost: Cost) -> Result<Vec<u8>, String> {
    use crypto_secretbox::aead::{Aead, KeyInit};
    if pass.is_empty() {
        return Err("an empty passphrase seals nothing".into());
    }
    let salt = azlin_proto::random_vec(16);
    let nonce = azlin_proto::random_vec(24);
    let key = derive_key(pass, &salt, cost)?;
    let ct = crypto_secretbox::XSalsa20Poly1305::new((&*key).into())
        .encrypt(nonce.as_slice().into(), plaintext)
        .map_err(|e| e.to_string())?;
    let mut out = SEAL_MAGIC.to_vec();
    out.extend_from_slice(&cost.memory_kib.to_le_bytes());
    out.extend_from_slice(&cost.passes.to_le_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// What [`seal`] sealed, with the right passphrase.
pub fn open(pass: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    use crypto_secretbox::aead::{Aead, KeyInit};
    let rest = sealed
        .strip_prefix(SEAL_MAGIC.as_slice())
        .ok_or("not a sealed file")?;
    if rest.len() < 8 + 16 + 24 + 16 {
        return Err("a sealed file too short".into());
    }
    let word = |i: usize| u32::from_le_bytes([rest[i], rest[i + 1], rest[i + 2], rest[i + 3]]);
    let cost = Cost {
        memory_kib: word(0),
        passes: word(4),
    };
    let (salt, rest) = rest[8..].split_at(16);
    let (nonce, ct) = rest.split_at(24);
    let key = derive_key(pass, salt, cost)?;
    crypto_secretbox::XSalsa20Poly1305::new((&*key).into())
        .decrypt(nonce.into(), ct)
        .map(Zeroizing::new)
        .map_err(|_| "wrong passphrase, or the file was changed".to_string())
}

/// Where a passphrase comes from: the terminal (without echo), or one line of stdin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passphrase {
    Terminal,
    Stdin,
}

/// Reads a passphrase; `twice` asks again on a terminal and refuses a mismatch. Under `--json`
/// only stdin is read, as the GUI writes it there.
pub fn read_passphrase(
    from: Passphrase,
    prompt: &str,
    twice: bool,
) -> anyhow::Result<Zeroizing<String>> {
    if from == Passphrase::Stdin {
        let mut line = Zeroizing::new(String::new());
        crate::ctx::read_line(&mut line)?;
        let p = Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_string());
        anyhow::ensure!(!p.is_empty(), "no passphrase on stdin");
        return Ok(p);
    }
    if out::json() {
        return Err(out::err(
            out::USAGE,
            "under --json the passphrase comes from stdin: --passphrase-stdin",
        ));
    }
    let first = hidden_line(prompt)?;
    if twice {
        let again = hidden_line(&format!("{prompt} (again)"))?;
        anyhow::ensure!(*first == *again, "the passphrases differ");
    }
    anyhow::ensure!(!first.is_empty(), "an empty passphrase");
    Ok(first)
}

/// The terminal's echo, off until the guard goes: what is typed is not shown. On Unix the
/// termios of a terminal descriptor, on Windows the console mode of stdin.
pub(crate) struct EchoOff {
    /// The terminal (Unix: its descriptor; Windows: the console's input handle).
    #[cfg(unix)]
    fd: i32,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    /// Its settings before, put back when the guard goes.
    #[cfg(unix)]
    before: libc::termios,
    #[cfg(windows)]
    before: windows_sys::Win32::System::Console::CONSOLE_MODE,
}

#[cfg(unix)]
impl EchoOff {
    /// Echo off on the terminal `fd`; an error when `fd` is no terminal.
    #[allow(unsafe_code)]
    pub(crate) fn on(fd: i32) -> std::io::Result<EchoOff> {
        // SAFETY: termios is plain data; tcgetattr fills it for a terminal and fails for
        // anything else, before which nothing reads it.
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut t) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let before = t;
        t.c_lflag &= !libc::ECHO;
        // SAFETY: `t` is the terminal's own settings with one flag cleared.
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &t) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(EchoOff { fd, before })
    }

    /// Echo off on the process's stdin, the terminal the CLI reads from.
    pub(crate) fn on_stdin() -> std::io::Result<EchoOff> {
        EchoOff::on(libc::STDIN_FILENO)
    }
}

#[cfg(unix)]
impl Drop for EchoOff {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the settings tcgetattr read from the same terminal.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.before);
        }
    }
}

#[cfg(windows)]
impl EchoOff {
    /// Echo off on the console stdin is; an error when stdin is no console.
    #[allow(unsafe_code)]
    pub(crate) fn on_stdin() -> std::io::Result<EchoOff> {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
        };
        // SAFETY: plain console calls on the process's own stdin handle; `mode` is written by
        // GetConsoleMode before it is read.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(std::io::Error::last_os_error());
            }
            let mut before = 0;
            if GetConsoleMode(handle, &mut before) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if SetConsoleMode(handle, before & !ENABLE_ECHO_INPUT) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(EchoOff { handle, before })
        }
    }
}

#[cfg(windows)]
impl Drop for EchoOff {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the mode GetConsoleMode read from the same handle.
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleMode(self.handle, self.before);
        }
    }
}

/// One line from the terminal with its echo off, put back after. A run without a terminal (the
/// GUI's) has nobody to type it, and a terminal whose echo cannot be turned off would show it:
/// either way the passphrase comes on stdin instead.
fn hidden_line(prompt: &str) -> anyhow::Result<Zeroizing<String>> {
    if !crate::ctx::terminal() {
        return Err(out::err(
            out::USAGE,
            "no terminal to type the passphrase on: pass it on stdin with --passphrase-stdin",
        ));
    }
    let quiet = EchoOff::on_stdin().map_err(|e| {
        out::err(
            out::USAGE,
            format!("the terminal's echo cannot be turned off ({e}), so a passphrase typed there would show: pass it on stdin with --passphrase-stdin"),
        )
    })?;
    err_text!("{prompt}: ");
    let mut line = Zeroizing::new(String::new());
    let r = crate::ctx::read_line(&mut line);
    drop(quiet);
    errln!();
    r?;
    Ok(Zeroizing::new(
        line.trim_end_matches(['\r', '\n']).to_string(),
    ))
}

/// The public half of the sealed dev key (base64), when one was made: what dev builds trust.
pub fn dev_public_key(state: &Path) -> Option<String> {
    std::fs::read_to_string(state.join(DEV_PUB))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| matches!(azlin_proto::relkey::parse_public(s), Ok((Purpose::Test, _))))
}

/// The run's own signing key in `state` (made on first use): the automated suites sign their
/// test images with it, without a prompt, and the dev nodes of this run trust it.
///
/// # Errors
/// A build without `dev`: what is shipped makes no key and signs with none of its own.
pub fn run_key(state: &Path) -> anyhow::Result<ReleaseKey> {
    anyhow::ensure!(
        cfg!(feature = "dev"),
        "the suites' run key is made and used only by a dev build of azctl"
    );
    let p = state.join(RUN_KEY);
    if let Ok(s) = std::fs::read_to_string(&p) {
        let seed = azlin_proto::b64_decode(s.trim())
            .map(Zeroizing::new)
            .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
            .map(Zeroizing::new)
            .ok_or_else(|| anyhow::anyhow!("{}: not a run key", p.display()))?;
        return ReleaseKey::from_seed(Purpose::Test, &seed).map_err(anyhow::Error::msg);
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    azlin_proto::random_bytes(&mut *seed);
    let key = ReleaseKey::from_seed(Purpose::Test, &seed).map_err(anyhow::Error::msg)?;
    super::statedir::StateDir::at(state).make()?;
    super::config::write_private(&p, azlin_proto::b64(seed.as_slice()).as_bytes())?;
    Ok(key)
}

/// Whether this system has the production signer ([`super::relvault`]).
pub const KEYCHAIN_SIGNER: bool = super::relvault::BUILT;

/// The first word of a stored seed.
const SEED_FORMAT: &str = "azlin-release-seed-1";

/// A seed as it is stored whole (the Keychain item, an offline export, always inside something that
/// guards it): `azlin-release-seed-1 <key id> <hex>`. The id says which kind of key it is, and that
/// what comes back is what was stored.
fn seed_text(key: &ReleaseKey, seed: &[u8; 32]) -> Zeroizing<String> {
    let hex = Zeroizing::new(hex::encode(seed));
    Zeroizing::new(format!("{SEED_FORMAT} {} {}", key.key_id(), hex.as_str()))
}

/// The key and the seed of [`seed_text`], checked against the id it names.
fn read_seed(text: &str) -> Result<(ReleaseKey, Zeroizing<[u8; 32]>), String> {
    let mut parts = text.split_whitespace();
    let (Some(SEED_FORMAT), Some(id), Some(hex), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("this holds no release key".into());
    };
    let seed = hex::decode(hex)
        .ok()
        .map(Zeroizing::new)
        .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
        .map(Zeroizing::new)
        .ok_or("the release key's seed does not read")?;
    let key = ReleaseKey::from_seed(purpose_of(id), &seed)?;
    if key.key_id() != id {
        return Err(format!("the seed is key {}, not {id}", key.key_id()));
    }
    Ok((key, seed))
}

/// The kind of key an id names.
fn purpose_of(id: &str) -> Purpose {
    if azlin_proto::relkey::is_test_id(id) {
        Purpose::Test
    } else {
        Purpose::Release
    }
}

/// The key of a sealed offline export, with its seed.
pub fn open_export(
    export: &Path,
    pass: Passphrase,
) -> anyhow::Result<(ReleaseKey, Zeroizing<[u8; 32]>)> {
    let sealed = std::fs::read(export).map_err(|e| anyhow::anyhow!("{}: {e}", export.display()))?;
    let pass = read_passphrase(pass, "passphrase of the key's export", false)?;
    let text = open(&pass, &sealed).map_err(|e| anyhow::anyhow!("the export: {e}"))?;
    let text = std::str::from_utf8(&text)
        .map_err(|_| anyhow::anyhow!("the export holds no release key"))?;
    read_seed(text).map_err(|e| anyhow::anyhow!("the export: {e}"))
}

/// What an offline machine is asked to sign.
pub enum OfflineAsk<'a> {
    /// An image's manifest, as the owner's machine staged and checked it.
    Manifest(&'a [u8]),
    /// A downgrade permission for this version.
    Downgrade(&'a str),
}

/// What `ask` says, for the person at the offline machine: read before the passphrase is typed.
///
/// # Errors
/// A manifest that does not read, or is not a release image's: this key signs nothing else.
pub fn offline_words(ask: &OfflineAsk<'_>) -> anyhow::Result<Vec<String>> {
    use azlin_proto::image::{Channel, ImageManifest};
    match ask {
        OfflineAsk::Manifest(bytes) => {
            let m = ImageManifest::parse(bytes).map_err(anyhow::Error::msg)?;
            // what is printed is one line of plain words each: the rest is checked by the parse
            anyhow::ensure!(
                azlin_proto::release::version_key(&m.version).is_some(),
                "{:?} is not a release version",
                m.version
            );
            anyhow::ensure!(
                m.channel == Channel::Release,
                "{} {} is a {} image: a release key signs release images only",
                m.image_slug,
                m.version,
                m.channel.as_str()
            );
            Ok(vec![
                format!("image     {} {} ({})", m.image_slug, m.version, m.arch),
                format!("floor     {}", m.floor.as_deref().unwrap_or("none")),
                format!("min from  {}", m.min_from.as_deref().unwrap_or("none")),
                format!("manifest  {}", ImageManifest::sha256_of(bytes)),
            ])
        }
        OfflineAsk::Downgrade(version) => {
            anyhow::ensure!(
                azlin_proto::release::version_key(version).is_some(),
                "{version:?} is not a release version"
            );
            Ok(vec![format!(
                "downgrade every server may go back to {version}"
            )])
        }
    }
}

/// `release offline-sign`: the signature line of `ask` by the key of `export`, checked before it is
/// given out. Needs no network and no configuration.
///
/// # Errors
/// As [`offline_words`] and [`open_export`]; a test key.
pub fn offline_sign(
    ask: &OfflineAsk<'_>,
    export: &Path,
    pass: Passphrase,
) -> anyhow::Result<(String, String)> {
    offline_words(ask)?;
    let (key, _seed) = open_export(export, pass)?;
    anyhow::ensure!(
        key.purpose() == Purpose::Release,
        "the export holds a test key: it signs no release"
    );
    let trusted = [key.public()];
    let line = match ask {
        OfflineAsk::Manifest(bytes) => {
            let line = azlin_proto::image::sign_image(&key, bytes);
            azlin_proto::image::verify_image(&trusted, bytes, &line).map(|_| line)
        }
        OfflineAsk::Downgrade(version) => {
            let line = azlin_proto::release::sign_downgrade(&key, version);
            azlin_proto::release::verify_downgrade(&trusted, version, &line).map(|_| line)
        }
    }
    .map_err(|e| anyhow::anyhow!("the signature does not verify ({e}): nothing is given out"))?;
    Ok((key.key_id(), line))
}

/// The key a release signature is made with: the sealed dev key (`dev`, its passphrase from
/// `pass`), else the Keychain's production key. Nothing else: no environment variable, no file
/// of the secrets repo.
pub fn signer(state: &Path, dev: bool, pass: Passphrase) -> anyhow::Result<ReleaseKey> {
    signer_with(state, dev, pass, None)
}

/// [`signer`], the dev key's passphrase `given` by a window when it has one (else read from
/// `pass`).
pub fn signer_with(
    state: &Path,
    dev: bool,
    pass: Passphrase,
    given: Option<&str>,
) -> anyhow::Result<ReleaseKey> {
    if !dev {
        let text = super::relvault::read()?;
        let (key, _seed) = read_seed(&text).map_err(|e| anyhow::anyhow!("the Keychain: {e}"))?;
        anyhow::ensure!(
            key.purpose() == Purpose::Release,
            "the Keychain holds a test key: it signs no release"
        );
        return Ok(key);
    }
    anyhow::ensure!(
        cfg!(feature = "dev"),
        "the dev key signs only in a dev build of azctl: a release build neither makes nor trusts it"
    );
    let sealed = std::fs::read(state.join(DEV_SEALED)).map_err(|e| {
        anyhow::anyhow!(
            "{}: {e} (`azctl release key new --dev` makes it)",
            state.join(DEV_SEALED).display()
        )
    })?;
    let pass = match given {
        Some(p) if !p.is_empty() => Zeroizing::new(p.to_string()),
        _ => read_passphrase(pass, "passphrase of the dev release key", false)?,
    };
    let seed = open(&pass, &sealed).map_err(|e| anyhow::anyhow!("the dev release key: {e}"))?;
    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
        seed.as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("the dev key is not 32 bytes"))?,
    );
    ReleaseKey::from_seed(Purpose::Test, &seed).map_err(anyhow::Error::msg)
}

/// The three shares of `seed`, any two of which rebuild it: A (index 1, the phone's, made again
/// from B and C at pairing by [`share_a`]), B (index 2) and C (index 3).
pub fn split_seed(seed: &[u8; 32]) -> Result<Vec<azlin_proto::shamir::Share>, String> {
    azlin_proto::shamir::split(seed, 2, 3, azlin_proto::random_bytes)
}

/// What `release key new` made.
pub struct NewKey {
    pub key_id: String,
    pub public: String,
    /// Share B, sealed: what goes to the removable media.
    pub share_b_sealed: Vec<u8>,
    /// Share C as text: what is printed.
    pub share_c: Zeroizing<String>,
    /// The key, sealed under the dev passphrase (phase A); None for a production key.
    pub sealed_key: Option<Vec<u8>>,
    /// The production key as the Keychain keeps it; None for a dev key.
    pub keychain: Option<Zeroizing<String>>,
}

/// Makes a key and its backup: the seed, split 2-of-3; share A dropped (the phone's is made from
/// B and C at pairing, [`share_a`]); share B sealed under `share_pass`; share C as text; for a dev
/// key the seed sealed under `key_pass`. Before anything is kept, every two of the three shares
/// are checked to rebuild the key. The seed exists only in memory, zeroized on return.
pub fn make_key(
    dev: bool,
    key_pass: Option<&str>,
    share_pass: &str,
    cost: Cost,
) -> Result<NewKey, String> {
    let mut seed = Zeroizing::new([0u8; 32]);
    azlin_proto::random_bytes(&mut *seed);
    split_key(&seed, dev, key_pass, share_pass, cost)
}

/// [`make_key`] for a seed that is there: the shares of a key taken over from its export.
fn split_key(
    seed: &Zeroizing<[u8; 32]>,
    dev: bool,
    key_pass: Option<&str>,
    share_pass: &str,
    cost: Cost,
) -> Result<NewKey, String> {
    let purpose = if dev { Purpose::Test } else { Purpose::Release };
    let key = ReleaseKey::from_seed(purpose, seed)?;
    let (public, key_id) = (key.public(), key.key_id());
    let shares = split_seed(seed)?;
    let b = azlin_proto::shamir::encode(&key_id, &shares[1], 3, 2);
    let share_b_sealed = seal(share_pass, b.as_bytes(), cost)?;
    // read back: the sealed share opens and rebuilds the key with C before anything is kept
    let b_back =
        Zeroizing::new(String::from_utf8_lossy(&open(share_pass, &share_b_sealed)?).to_string());
    let c = azlin_proto::shamir::encode(&key_id, &shares[2], 3, 2);
    let rebuilt = combine_shares(&[b_back.as_str(), c.as_str()])?;
    if rebuilt.1 != public {
        return Err("the shares do not rebuild the key: nothing was kept".into());
    }
    // and the phone's share A, made from them as pairing makes it, rebuilds it with B and with C
    share_a(&[b_back.as_str(), c.as_str()])?;
    let sealed_key = match (dev, key_pass) {
        (true, Some(p)) => Some(seal(p, seed.as_slice(), cost)?),
        (true, None) => return Err("a dev key is sealed under its passphrase".into()),
        (false, _) => None,
    };
    Ok(NewKey {
        key_id,
        public,
        share_b_sealed,
        share_c: c,
        sealed_key,
        keychain: (!dev).then(|| seed_text(&key, seed)),
    })
}

/// The seed two or more share texts rebuild, and its public key; refused when they name
/// different keys, or rebuild a key other than the one they name.
pub fn combine_shares(texts: &[&str]) -> Result<(Zeroizing<[u8; 32]>, String), String> {
    let mut parsed = Vec::new();
    for t in texts {
        parsed.push(azlin_proto::shamir::decode(t)?);
    }
    let kid = parsed.first().map(|p| p.0.clone()).ok_or("no shares")?;
    if parsed.iter().any(|p| p.0 != kid) {
        return Err("the shares are of different keys".into());
    }
    let shares: Vec<&azlin_proto::shamir::Share> = parsed.iter().map(|p| &p.1).collect();
    let secret = azlin_proto::shamir::combine(&shares)?;
    let seed: [u8; 32] = secret
        .as_slice()
        .try_into()
        .map_err(|_| "the shares are not of a 32-byte seed")?;
    let seed = Zeroizing::new(seed);
    let key = ReleaseKey::from_seed(purpose_of(&kid), &seed)?;
    if key.key_id() != kid {
        return Err(format!(
            "the shares rebuild key {}, not {kid}: too few shares, or shares of two splits",
            key.key_id()
        ));
    }
    Ok((seed, key.public()))
}

/// Share A's text (index 1, the paired phone's) of the split the share texts `texts` (two or
/// more, B and C) come from: their polynomials at 1, so A rebuilds the key with B and with C,
/// which a new split would not. Checked: A with each given share rebuilds the key they name.
pub fn share_a(texts: &[&str]) -> Result<Zeroizing<String>, String> {
    let (_, public) = combine_shares(texts)?;
    let mut parsed = Vec::new();
    for t in texts {
        parsed.push(azlin_proto::shamir::decode(t)?);
    }
    let (kid, n, threshold) = match parsed.first() {
        Some(p) => (p.0.clone(), p.2, p.3),
        None => return Err("no shares".into()),
    };
    let shares: Vec<&azlin_proto::shamir::Share> = parsed.iter().map(|p| &p.1).collect();
    let a = azlin_proto::shamir::share_at(&shares, 1)?;
    let text = azlin_proto::shamir::encode(&kid, &a, n, threshold);
    for (t, p) in texts.iter().zip(parsed.iter()) {
        if p.1.x == a.x {
            continue;
        }
        if combine_shares(&[text.as_str(), *t])?.1 != public {
            return Err(format!(
                "share A does not rebuild the key with share {}: nothing was kept",
                p.1.x
            ));
        }
    }
    Ok(text)
}

/// Options of `release key new`.
pub struct NewOpts {
    /// A dev key (phase A); else the production key (phase B, the Keychain).
    pub dev: bool,
    /// Where share B goes (removable media).
    pub share_b: PathBuf,
    /// Where share C's text goes for printing; None: the terminal.
    pub share_c: Option<PathBuf>,
    /// `--offline-export <file>`: a whole key (the next key, on the offline machine), sealed under
    /// its own passphrase, instead of a split.
    pub offline_export: Option<PathBuf>,
    pub pass: Passphrase,
    /// The dev key's and share B's passphrases a window handed over (typed twice there); none:
    /// they are read from `pass`.
    pub passphrases: Option<(azlin_proto::Secret<String>, azlin_proto::Secret<String>)>,
    pub dry_run: bool,
}

/// `release key new`: a dev key with its shares, the next key's offline export, or the production
/// key: its shares B and C written first, then the key into the Keychain, where it never goes over
/// a key that is there. A Keychain that does not take it leaves no key and no shares behind.
pub fn key_new(state: &Path, mut o: NewOpts) -> anyhow::Result<Action> {
    let what = match (&o.offline_export, o.dev) {
        (Some(_), _) => "the next release key, whole, as an offline export",
        (None, true) => "a dev release key with its shares B and C",
        (None, false) => "the current production release key with its shares B and C",
    };
    // a dev key that exists is replaced; nothing is destroyed otherwise. A stat that fails is no "none": the
    // plan would not say that a key is replaced, and the write below replaces it (ARCH30-3)
    let replaced = o.dev && super::look::entry(&state.join(DEV_SEALED))?;
    let mut a = Action::destroying(
        "release key new",
        o.dry_run,
        format!("make {what}"),
        replaced.then(|| {
            Targets::one(Target::own(
                TargetKind::Key,
                format!(
                    "the dev release key sealed in {}: it is replaced",
                    state.join(DEV_SEALED).display()
                ),
            ))
        }),
    );
    a.details = json!({
        "dev": o.dev,
        "share_b": o.share_b,
        "share_c": o.share_c,
        "offline_export": o.offline_export,
    });
    if let Some(path) = &o.offline_export {
        a.steps.push(format!(
            "a new seed in memory, sealed under its own passphrase into {}",
            path.display()
        ));
        a.steps.push(
            "its public half printed: it goes into AZLIN_RELEASE_PUBKEY as the next key".into(),
        );
        if o.dry_run {
            return Ok(a);
        }
        let pass = read_passphrase(
            o.pass,
            "passphrase of the export",
            o.pass == Passphrase::Terminal,
        )?;
        let (kid, public) = offline_export(path, &pass, COST)?;
        a.finish(json!({ "key_id": kid, "public": public, "export": path }));
        return Ok(a);
    }
    if !o.dev && !super::relvault::BUILT && !o.dry_run {
        return Err(out::err(out::NOT_CONFIGURED, super::relvault::NO_STORE));
    }
    a.steps.push(
        "a new seed in memory, split 2 of 3: A for the phone at pairing (dropped now), B, C".into(),
    );
    a.steps.push(format!(
        "share B sealed under its own passphrase into {}, read back and checked",
        o.share_b.display()
    ));
    a.steps.push(match &o.share_c {
        Some(p) => format!("share C's text into {} for printing (keep it in a second place, never with B; delete the file)", p.display()),
        None => "share C printed on the terminal (keep the sheet in a second place, never with B)".into(),
    });
    a.steps.push(if o.dev {
        format!(
            "the dev key sealed under its passphrase into {}",
            state.join(DEV_SEALED).display()
        )
    } else {
        "the key into the Keychain, behind a fingerprint for every signature; a key that is there stays and stops this".into()
    });
    if a.is_destructive() {
        a.warnings.push("a dev key exists: it is replaced, and what it signed verifies only on nodes that still trust its public half".into());
    }
    if o.dry_run {
        return Ok(a);
    }
    anyhow::ensure!(
        !o.dev || cfg!(feature = "dev"),
        "the dev key is made only by a dev build of azctl: a release build neither makes nor trusts it"
    );
    anyhow::ensure!(
        o.share_c.is_some() || !out::json(),
        "under --json share C goes to a file: --share-c <file>"
    );
    let (key_pass, share_pass) = match o.passphrases.take() {
        Some((key, share)) => (
            Zeroizing::new(key.expose_owned()),
            Zeroizing::new(share.expose_owned()),
        ),
        None => (
            if o.dev {
                read_passphrase(
                    o.pass,
                    "passphrase of the dev release key",
                    o.pass == Passphrase::Terminal,
                )?
            } else {
                Zeroizing::new(String::new())
            },
            read_passphrase(
                o.pass,
                "passphrase of share B",
                o.pass == Passphrase::Terminal,
            )?,
        ),
    };
    if let Some(text) = make_production(&o, &share_pass)? {
        a.finish(text);
        return Ok(a);
    }
    super::statedir::StateDir::at(state).make()?;
    let k = make_key(true, Some(&key_pass), &share_pass, COST).map_err(|e| anyhow::anyhow!(e))?;
    super::config::write_private(&o.share_b, &k.share_b_sealed)?;
    match &o.share_c {
        Some(p) => super::config::write_private(p, k.share_c.as_bytes())?,
        None => print_share_c(&k.share_c),
    }
    std::fs::create_dir_all(state)?;
    if let Some(sealed) = &k.sealed_key {
        super::config::write_private(&state.join(DEV_SEALED), sealed)?;
    }
    std::fs::write(state.join(DEV_PUB), format!("{}\n", k.public))?;
    // a dev key from before phase A, unsealed, goes
    let _ = std::fs::remove_file(state.join("release-dev.key"));
    a.finish(json!({ "key_id": k.key_id, "public": k.public, "share_b": o.share_b, "share_c": o.share_c }));
    Ok(a)
}

/// Which production key this computer holds: its id and its public half, no secret, beside azctl's
/// settings. The Keychain tells nothing about its item without a fingerprint; a status reads this.
fn held_file() -> PathBuf {
    super::config::config_dir().join("release-key.json")
}

/// Writes the shares B (sealed under `share_pass`) and C of `k`, reads both back from where they are
/// and rebuilds the key from what was read: only then are they a backup. Without a file for C it is
/// shown on the terminal.
fn write_shares(
    k: &NewKey,
    share_pass: &str,
    share_b: &Path,
    share_c: Option<&Path>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        share_c != Some(share_b),
        "shares B and C go to two places: one file holds one share, and one share rebuilds nothing"
    );
    for path in [Some(share_b), share_c].into_iter().flatten() {
        anyhow::ensure!(
            !super::look::entry(path)?,
            "{} exists: a share is never written over",
            path.display()
        );
    }
    let written = (|| {
        super::config::write_private(share_b, &k.share_b_sealed)?;
        let c = match share_c {
            Some(p) => {
                super::config::write_private(p, k.share_c.as_bytes())?;
                Zeroizing::new(std::fs::read_to_string(p)?)
            }
            None => {
                print_share_c(&k.share_c);
                k.share_c.clone()
            }
        };
        let b = open(share_pass, &std::fs::read(share_b)?).map_err(anyhow::Error::msg)?;
        let b = std::str::from_utf8(&b).map_err(|_| anyhow::anyhow!("share B does not read"))?;
        let (_, public) = combine_shares(&[b, c.as_str()]).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            public == k.public,
            "the shares read back are of another key"
        );
        Ok(())
    })();
    if written.is_err() {
        remove_shares(share_b, share_c);
    }
    written
}

/// Shares of a key that nothing keeps would be taken for a backup: they go.
fn remove_shares(share_b: &Path, share_c: Option<&Path>) {
    for path in [Some(share_b), share_c].into_iter().flatten() {
        let _ = std::fs::remove_file(path);
    }
}

/// The production key `k` into the Keychain, its shares written before it. When the Keychain does not
/// take it nothing is left: no key, no share.
fn keep_with_shares(
    k: &NewKey,
    share_pass: &str,
    share_b: &Path,
    share_c: Option<&Path>,
    replace: bool,
) -> anyhow::Result<serde_json::Value> {
    let text = k
        .keychain
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("not a production key"))?;
    write_shares(k, share_pass, share_b, share_c)?;
    if let Err(e) = super::relvault::store(text, replace) {
        remove_shares(share_b, share_c);
        let shown = if share_c.is_none() {
            "; the share C shown above is of no use"
        } else {
            ""
        };
        return Err(e.context(format!(
            "no key was stored, and its shares are removed{shown}"
        )));
    }
    note_held(&k.key_id, &k.public);
    Ok(json!({ "key_id": k.key_id, "public": k.public, "share_b": share_b, "share_c": share_c }))
}

/// Notes which key the Keychain holds now ([`held_file`]).
fn note_held(key_id: &str, public: &str) {
    let text = json!({ "key_id": key_id, "public": public }).to_string();
    if let Err(e) = super::config::write_private(&held_file(), text.as_bytes()) {
        say!(
            "warning: {}: {e:#}: `release key status` will not name the key",
            held_file().display()
        );
    }
}

/// The production key of `o`, kept. None for a dev key.
fn make_production(o: &NewOpts, share_pass: &str) -> anyhow::Result<Option<serde_json::Value>> {
    if o.dev {
        return Ok(None);
    }
    let k = make_key(false, None, share_pass, COST).map_err(anyhow::Error::msg)?;
    keep_with_shares(&k, share_pass, &o.share_b, o.share_c.as_deref(), false).map(Some)
}

/// `release key forget`: the production key leaves this computer.
pub fn key_forget(dry_run: bool) -> anyhow::Result<Action> {
    let mut a = Action::destructive(
        "release key forget",
        dry_run,
        "remove the release key from this computer",
        Targets::one(Target::new(
            TargetKind::Key,
            "the release key in the Keychain: only its shares or its export bring it back"
                .to_string(),
        )),
    );
    a.steps.push("remove the Keychain item".into());
    if dry_run {
        return Ok(a);
    }
    super::relvault::forget()?;
    let _ = std::fs::remove_file(held_file());
    a.finish(json!({}));
    Ok(a)
}

/// Share C on the terminal: the text in groups a person copies, and a QR code of it.
fn print_share_c(c: &str) {
    errln!("\nshare C (print it, keep it in a second place, never with share B):\n");
    let words: Vec<&str> = c.split(' ').collect();
    if let Some(hex) = words.get(4) {
        let groups: Vec<String> = hex
            .as_bytes()
            .chunks(4)
            .map(|g| String::from_utf8_lossy(g).to_string())
            .collect();
        errln!("  {} {} {} {}", words[0], words[1], words[2], words[3]);
        for line in groups.chunks(8) {
            errln!("  {}", line.join(" "));
        }
        errln!("  {}\n", words.last().unwrap_or(&""));
    }
    if let Some(qr) = azlin_pair::qr::QrModules::of(c) {
        for row in qr.half_blocks() {
            errln!("  {row}");
        }
    }
}

/// The next key on the offline machine: a whole seed sealed under `pass` into `path` (never
/// split, never online). Its key id and public half.
pub fn offline_export(path: &Path, pass: &str, cost: Cost) -> anyhow::Result<(String, String)> {
    // a link is an entry too, and so is a path that cannot be looked at: the export is the next release
    // key's only copy, and the write below would replace what is there (ARCH30-3)
    anyhow::ensure!(
        !super::look::entry(path)?,
        "{} exists: an export is never written over",
        path.display()
    );
    let mut seed = Zeroizing::new([0u8; 32]);
    azlin_proto::random_bytes(&mut *seed);
    let key = ReleaseKey::from_seed(Purpose::Release, &seed).map_err(anyhow::Error::msg)?;
    let text = seed_text(&key, &seed);
    let sealed = seal(pass, text.as_bytes(), cost).map_err(|e| anyhow::anyhow!(e))?;
    super::config::write_private(path, &sealed)?;
    let back = open(pass, &std::fs::read(path)?).map_err(|e| anyhow::anyhow!(e))?;
    anyhow::ensure!(
        back.as_slice() == text.as_bytes(),
        "the export does not read back"
    );
    Ok((key.key_id(), key.public()))
}

/// Options of `release key import`.
pub struct ImportOpts {
    pub dev: bool,
    /// Share files: a sealed share B (asks its passphrase) or a share's text (C, A).
    pub shares: Vec<PathBuf>,
    /// The next key's offline export instead of shares: the rotation takes it as the current key.
    pub export: Option<PathBuf>,
    /// With `export`: where the shares B and C of the key go, as `release key new` writes them (C:
    /// the terminal without a file).
    pub share_b: Option<PathBuf>,
    pub share_c: Option<PathBuf>,
    pub pass: Passphrase,
    pub dry_run: bool,
}

/// `release key import`: the key from any two shares, checked against the public key the shares
/// name, or from the next key's export (a rotation), stored as the dev key or in the Keychain. A
/// paired phone confirms a change of the production key; without one only two shares bring a key
/// back (a new computer), never an export.
pub async fn key_import(state: &Path, o: ImportOpts) -> anyhow::Result<Action> {
    let mut a = Action::destructive(
        "release key import",
        o.dry_run,
        if o.export.is_some() {
            "take the next release key as the current one"
        } else {
            "rebuild the release key from two shares"
        },
        Targets::one(Target::new(
            TargetKind::Key,
            if o.dev {
                format!(
                    "the dev release key in {}: it is replaced",
                    state.join(DEV_SEALED).display()
                )
            } else {
                "the release key in the Keychain: it is replaced".to_string()
            },
        )),
    );
    a.details = json!({ "dev": o.dev, "shares": o.shares, "export": o.export });
    a.steps.push(if o.export.is_some() {
        "open the next key's export (its passphrase), check its public key is one compiled into this azctl".into()
    } else {
        "read the shares (a sealed one asks for its passphrase), rebuild the seed, check its public key".into()
    });
    if !o.dev {
        a.steps
            .push("ask a paired phone to confirm the change of the key".into());
    }
    a.steps.push(if o.dev {
        format!(
            "seal it as the dev key in {}",
            state.join(DEV_SEALED).display()
        )
    } else {
        "store it as the Keychain item behind Touch ID".into()
    });
    if o.dry_run {
        return Ok(a);
    }
    if !o.dev && !super::relvault::BUILT {
        return Err(out::err(out::NOT_CONFIGURED, super::relvault::NO_STORE));
    }
    anyhow::ensure!(
        !(o.dev && o.export.is_some()),
        "an export holds a production key: without --dev"
    );
    if let Some(export) = &o.export {
        let share_b = o.share_b.as_ref().ok_or_else(|| {
            out::err(
                out::USAGE,
                "the key's shares are written with it: --share-b <file>",
            )
        })?;
        anyhow::ensure!(
            o.share_c.is_some() || !out::json(),
            "under --json share C goes to a file: --share-c <file>"
        );
        let (key, seed) = open_export(export, o.pass)?;
        next_key_ok(super::release::RELEASE_PUBKEYS, &key.public())?;
        let share_pass = read_passphrase(
            o.pass,
            "passphrase of share B",
            o.pass == Passphrase::Terminal,
        )?;
        super::approvers::confirm_key_change(&key.key_id()).await?;
        let k = split_key(&seed, false, None, &share_pass, COST).map_err(anyhow::Error::msg)?;
        a.finish(keep_with_shares(
            &k,
            &share_pass,
            share_b,
            o.share_c.as_deref(),
            true,
        )?);
        return Ok(a);
    }
    anyhow::ensure!(
        o.shares.len() >= 2,
        "two shares rebuild the key; one rebuilds nothing"
    );
    let mut texts: Vec<Zeroizing<String>> = Vec::new();
    for p in &o.shares {
        let raw = std::fs::read(p)?;
        let text = if raw.starts_with(SEAL_MAGIC) {
            let pass = read_passphrase(o.pass, &format!("passphrase of {}", p.display()), false)?;
            let pt = open(&pass, &raw).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?;
            Zeroizing::new(String::from_utf8_lossy(&pt).to_string())
        } else {
            Zeroizing::new(String::from_utf8_lossy(&raw).to_string())
        };
        texts.push(text);
    }
    let refs: Vec<&str> = texts.iter().map(|t| t.as_str()).collect();
    let (seed, public) = combine_shares(&refs).map_err(|e| anyhow::anyhow!(e))?;
    let kind = if azlin_proto::relkey::is_release_key(&public) {
        "production"
    } else {
        "test"
    };
    anyhow::ensure!(
        o.dev == (kind == "test"),
        "the shares are of a {kind} key: {} --dev",
        if o.dev { "without" } else { "with" }
    );
    if !o.dev {
        let key = ReleaseKey::from_seed(Purpose::Release, &seed).map_err(anyhow::Error::msg)?;
        // an azctl without keys (before the first release) cannot tell; any other takes no old key
        if !super::release::trusted_pubkeys().is_empty() {
            next_key_ok(super::release::RELEASE_PUBKEYS, &key.public())?;
        }
        if !super::approvers::read_paired()?.is_empty() {
            super::approvers::confirm_key_change(&key.key_id()).await?;
        }
        super::relvault::store(&seed_text(&key, &seed), true)?;
        note_held(&key.key_id(), &key.public());
        a.finish(json!({ "key_id": key.key_id(), "public": key.public() }));
        return Ok(a);
    }
    let key_pass = read_passphrase(
        o.pass,
        "new passphrase of the dev release key",
        o.pass == Passphrase::Terminal,
    )?;
    let sealed = seal(&key_pass, seed.as_slice(), COST).map_err(|e| anyhow::anyhow!(e))?;
    std::fs::create_dir_all(state)?;
    super::config::write_private(&state.join(DEV_SEALED), &sealed)?;
    std::fs::write(state.join(DEV_PUB), format!("{public}\n"))?;
    a.finish(json!({ "key_id": azlin_proto::release::key_id(&public), "public": public }));
    Ok(a)
}

/// Whether `public` may become the current key: it is one of the two of `compiled`, which the servers
/// trust. The AzCtl from before the rotation has it as the next key, the one of the rolled-out release
/// as the current one.
fn next_key_ok(compiled: Option<&str>, public: &str) -> anyhow::Result<()> {
    if super::release::trusted_keys_from(compiled, Vec::new(), false)
        .iter()
        .any(|k| k == public)
    {
        return Ok(());
    }
    Err(out::err(
        out::REFUSED,
        "this key is not compiled into this azctl: the servers do not trust it",
    ))
}

/// `release key status`: the dev key, the compiled-in keys, the Keychain.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C display only: `release key status` says whether the dev key's files are there; replacing a key asks the entry three-way (look::entry)"
)]
pub fn status(state: &Path) -> serde_json::Value {
    let compiled: Vec<String> = super::release::RELEASE_PUBKEYS
        .map(|s| {
            s.split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let dev = dev_public_key(state);
    // what azctl noted when it stored the key: the Keychain says nothing without a fingerprint
    // policy: a display; no note, or one that does not read, shows as no key
    let note = std::fs::read(held_file()).ok();
    let held = note
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("key_id").cloned());
    json!({
        "dev_key": dev.as_ref().map(|p| json!({
            "key_id": azlin_proto::release::key_id(p),
            "sealed": state.join(DEV_SEALED).exists(),
            "unsealed_file": state.join("release-dev.key").exists(),
        })),
        "compiled": {
            "current": compiled.first().map(|k| azlin_proto::release::key_id(k)),
            "next": compiled.get(1).map(|k| azlin_proto::release::key_id(k)),
        },
        "keychain": {
            "built": KEYCHAIN_SIGNER,
            "key": held,
            "note": if KEYCHAIN_SIGNER { "asks for a fingerprint for every signature" } else { super::relvault::NO_STORE },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheap enough for a test; the files record their cost, so `open` follows it.
    const TEST_COST: Cost = Cost {
        memory_kib: 256,
        passes: 1,
    };

    #[test]
    fn the_dev_key_is_never_stored_unsealed() {
        let k = make_key(true, Some("key pass"), "share pass", TEST_COST).unwrap();
        let sealed = k.sealed_key.clone().unwrap();
        let seed = open("key pass", &sealed).unwrap();
        let key =
            ReleaseKey::from_seed(Purpose::Test, &seed.as_slice().try_into().unwrap()).unwrap();
        assert_eq!(key.public(), k.public);
        assert!(k.keychain.is_none() && !azlin_proto::relkey::is_release_key(&k.public));
        let text = String::from_utf8_lossy(&sealed);
        assert!(
            !text.contains(&azlin_proto::b64(&seed)) && !text.contains(&azlin_proto::hex(&seed))
        );
        assert!(open("wrong", &sealed).is_err());
        assert!(seal("", b"x", TEST_COST).is_err(), "no empty passphrase");
        assert_eq!(&sealed[..8], SEAL_MAGIC);
    }

    #[test]
    fn shares_b_and_c_rebuild_the_key_and_one_share_does_not() {
        let k = make_key(true, Some("k"), "s", TEST_COST).unwrap();
        let b = open("s", &k.share_b_sealed).unwrap();
        let b = String::from_utf8_lossy(&b).to_string();
        let (seed, public) = combine_shares(&[b.as_str(), k.share_c.as_str()]).unwrap();
        assert_eq!(public, k.public);
        assert_eq!(seed.len(), 32);
        assert!(combine_shares(&[b.as_str()]).is_err());
        // shares of another key are refused
        let other = make_key(true, Some("k"), "s", TEST_COST).unwrap();
        assert!(combine_shares(&[b.as_str(), other.share_c.as_str()]).is_err());
    }

    /// TESTREVIEW27 (relkey.rs:729): the backup is 2-of-3, but share A was dropped and the
    /// pairing's re-split would have been a new polynomial: only B and C rebuilt the key.
    #[test]
    fn any_two_of_the_three_shares_rebuild_the_release_key() {
        let k = make_key(true, Some("p"), "s", TEST_COST).unwrap();
        let b = open("s", &k.share_b_sealed).unwrap();
        let b = String::from_utf8(b.to_vec()).unwrap();
        let c = k.share_c.as_str();
        let a = share_a(&[b.as_str(), c]).unwrap();
        assert!(a.starts_with(&format!("azlin-share-v1 {} 1/3 2 ", k.key_id)));
        for (i, pair) in [[a.as_str(), b.as_str()], [a.as_str(), c], [b.as_str(), c]]
            .iter()
            .enumerate()
        {
            let (_, public) = combine_shares(pair).unwrap();
            assert_eq!(public, k.public, "pair {i} (AB, AC, BC)");
        }
        // the order of the two does not matter, and A from C and B is the same A
        assert_eq!(combine_shares(&[c, a.as_str()]).unwrap().1, k.public);
        assert_eq!(share_a(&[c, b.as_str()]).unwrap().as_str(), a.as_str());
        // one share alone rebuilds nothing, A included
        assert!(combine_shares(&[a.as_str()]).is_err());
        // A of another key does not pair with this key's B
        let other = make_key(true, Some("p"), "s", TEST_COST).unwrap();
        let ob = open("s", &other.share_b_sealed).unwrap();
        let ob = String::from_utf8(ob.to_vec()).unwrap();
        let other_a = share_a(&[ob.as_str(), other.share_c.as_str()]).unwrap();
        assert!(combine_shares(&[other_a.as_str(), b.as_str()]).is_err());
    }
    /// A production key is another kind of key than the dev key, and its shares and its stored
    /// text bring back that very key.
    #[test]
    fn a_production_key_comes_back_from_its_shares_and_its_stored_text() {
        let k = make_key(false, None, "s", TEST_COST).unwrap();
        assert!(k.sealed_key.is_none() && azlin_proto::relkey::is_release_key(&k.public));
        let (key, seed) = read_seed(k.keychain.as_ref().unwrap()).unwrap();
        assert_eq!(
            (key.public(), key.key_id()),
            (k.public.clone(), k.key_id.clone())
        );
        let b = String::from_utf8(open("s", &k.share_b_sealed).unwrap().to_vec()).unwrap();
        let (rebuilt, public) = combine_shares(&[b.as_str(), k.share_c.as_str()]).unwrap();
        assert_eq!((*rebuilt, public), (*seed, k.public));
        // the same seed under the name of a test key is another key, and is refused
        let text = k
            .keychain
            .unwrap()
            .replace(&k.key_id, &format!("test-{}", k.key_id));
        assert!(read_seed(&text).is_err());
        for bad in [
            "",
            "azlin-release-seed-1",
            "azlin-release-seed-1 a zz",
            "x y z",
        ] {
            assert!(read_seed(bad).is_err(), "{bad:?}");
        }
    }

    /// The offline signer: what it is asked is shown and checked before a passphrase is read, it
    /// signs release images only, and what it gives out verifies with the public half alone.
    #[test]
    fn the_offline_signer_signs_a_release_image_and_a_downgrade_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let export = dir.path().join("key.export");
        let (kid, public) = offline_export(&export, "offline pass", TEST_COST).unwrap();
        let manifest = |channel: azlin_proto::image::Channel| {
            let mut m = super::super::image::fixture_manifest("v1.2.0");
            m.channel = channel;
            m.to_bytes()
        };
        let release = manifest(azlin_proto::image::Channel::Release);
        let dev = manifest(azlin_proto::image::Channel::Dev);
        let sign = |ask: &OfflineAsk<'_>, pass: &str| {
            let io = crate::Io::new(std::io::sink(), std::io::sink())
                .with_stdin(std::io::Cursor::new(format!("{pass}\n").into_bytes()));
            let (_run, _entered) = crate::ctx::begin(io);
            offline_sign(ask, &export, Passphrase::Stdin)
        };
        let words = offline_words(&OfflineAsk::Manifest(&release))
            .unwrap()
            .join("\n");
        assert!(
            words.contains("v1.2.0") && words.contains("generic-x86-v1"),
            "{words}"
        );
        let (by, line) = sign(&OfflineAsk::Manifest(&release), "offline pass").unwrap();
        assert_eq!(by, kid);
        let trusted = [public];
        assert_eq!(
            azlin_proto::image::verify_image(&trusted, &release, &line).unwrap(),
            kid
        );
        let (_, line) = sign(&OfflineAsk::Downgrade("v1.1.0"), "offline pass").unwrap();
        assert!(azlin_proto::release::verify_downgrade(&trusted, "v1.1.0", &line).is_ok());
        assert!(sign(&OfflineAsk::Manifest(&release), "another pass").is_err());
        let why = sign(&OfflineAsk::Manifest(&dev), "offline pass")
            .unwrap_err()
            .to_string();
        assert!(why.contains("release images only"), "{why}");
        assert!(sign(&OfflineAsk::Manifest(b"{}"), "offline pass").is_err());
        // a manifest that would write lines of its own on the screen is not signed and not shown
        for (from, to) in [
            ("\"v1.0.0\"", "\"v1.0.0\\nmanifest  ab\""),
            ("\"v1.2.0\"", "\"v1.2.0\\u001b[8m\""),
        ] {
            let text = String::from_utf8(release.clone()).unwrap();
            let bad = text.replacen(from, to, 1);
            assert_ne!(bad, text);
            assert!(
                offline_words(&OfflineAsk::Manifest(bad.as_bytes())).is_err(),
                "{to}"
            );
        }
        assert!(sign(&OfflineAsk::Downgrade("latest"), "offline pass").is_err());
    }

    /// The shares are a backup only when both are read back from two places.
    #[test]
    fn shares_are_read_back_from_two_files_and_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let k = make_key(false, None, "s", TEST_COST).unwrap();
        let (b, c) = (dir.path().join("b"), dir.path().join("c"));
        assert!(
            write_shares(&k, "s", &b, Some(&b)).is_err(),
            "one file for both"
        );
        assert!(!b.exists());
        write_shares(&k, "s", &b, Some(&c)).unwrap();
        assert!(b.exists() && c.exists());
        let before = std::fs::read(&b).unwrap();
        assert!(write_shares(&k, "s", &b, Some(&dir.path().join("d"))).is_err());
        assert_eq!(
            std::fs::read(&b).unwrap(),
            before,
            "the share that was there stays"
        );
        // no store here (a test build has none): nothing stays behind that looks like a backup
        let (b2, c2) = (dir.path().join("b2"), dir.path().join("c2"));
        assert!(keep_with_shares(&k, "s", &b2, Some(&c2), false).is_err());
        assert!(!b2.exists() && !c2.exists());
    }

    #[test]
    fn a_rotation_takes_only_a_key_the_servers_trust() {
        let key = |n: u8| azlin_proto::relkey::fixture(Purpose::Release, n).1;
        // the AzCtl from before the rotation, and the one of the release that was rolled out
        for compiled in [
            format!("{},{}", key(1), key(2)),
            format!("{},{}", key(2), key(4)),
        ] {
            assert!(next_key_ok(Some(&compiled), &key(2)).is_ok());
            assert!(next_key_ok(Some(&compiled), &key(3)).is_err());
        }
        assert!(next_key_ok(None, &key(2)).is_err());
        let test = azlin_proto::relkey::fixture(Purpose::Test, 2).1;
        assert!(
            next_key_ok(Some(&test), &test).is_err(),
            "a test key, whoever compiled it in"
        );
    }

    #[test]
    fn signing_on_a_host_without_a_keychain_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let why = signer(dir.path(), false, Passphrase::Stdin)
            .unwrap_err()
            .to_string();
        assert!(why.contains("offline-sign"), "{why}");
    }

    /// The CI secret and the secrets repo are gone as signers: a release key in the environment
    /// is never read, whatever is asked for.
    #[test]
    fn the_release_signer_ignores_environment_and_file_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let seed = [4u8; 32];
        std::fs::write(dir.path().join("release-dev.key"), azlin_proto::b64(&seed)).unwrap();
        let src = include_str!("relkey.rs");
        let env_name = ["AZLIN_RELEASE", "_KEY"].concat();
        assert!(
            !src.contains(&format!("var(\"{env_name}\")")),
            "no environment variable is read"
        );
        assert!(
            signer(dir.path(), false, Passphrase::Stdin).is_err(),
            "production: the Keychain only"
        );
        if cfg!(feature = "dev") {
            // the plain file from before phase A is not taken as the dev key
            let why = signer(dir.path(), true, Passphrase::Stdin)
                .unwrap_err()
                .to_string();
            assert!(why.contains(DEV_SEALED), "{why}");
        }
        let release = include_str!("release.rs");
        assert!(!release.contains(&format!("var(\"{env_name}\")")));
    }

    /// K10 (BuildKind, TESTREVIEW27): the dev key signs exactly in a dev build. A release build
    /// refuses before it opens the sealed key (the file there, a passphrase handed over); a dev
    /// build gets as far as opening it.
    #[test]
    fn k10_a_release_build_never_signs_with_the_dev_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(DEV_SEALED), b"not a sealed key").unwrap();
        let why = signer_with(dir.path(), true, Passphrase::Stdin, Some("a passphrase"))
            .unwrap_err()
            .to_string();
        let dev = cfg!(feature = "dev");
        assert_eq!(why.contains("only in a dev build"), !dev, "{why}");
        assert_eq!(why.contains("the dev release key"), dev, "{why}");
    }

    #[test]
    fn the_chaos_suites_sign_with_a_key_of_their_own_run() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        if !cfg!(feature = "dev") {
            // the shipped build: refused, and no key is left behind
            assert!(run_key(a.path()).is_err());
            assert!(!a.path().join(RUN_KEY).exists());
            return;
        }
        let ka = run_key(a.path()).unwrap();
        assert_eq!(
            run_key(a.path()).unwrap().public(),
            ka.public(),
            "the same run, the same key"
        );
        let kb = run_key(b.path()).unwrap();
        assert_ne!(ka.public(), kb.public(), "another run, another key");
        assert!(
            dev_public_key(a.path()).is_none(),
            "the run key is not the dev key"
        );
    }

    #[test]
    fn the_next_key_is_exported_whole_and_never_over_an_old_export() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("next.export");
        let (kid, public) = offline_export(&p, "offline pass", TEST_COST).unwrap();
        assert_eq!(azlin_proto::release::key_id(&public), kid);
        assert!(offline_export(&p, "offline pass", TEST_COST).is_err());
        let text = open("offline pass", &std::fs::read(&p).unwrap()).unwrap();
        let (key, _) = read_seed(std::str::from_utf8(&text).unwrap()).unwrap();
        assert_eq!(key.public(), public);
    }

    /// A pseudo-terminal's two ends, as a terminal window holds them: (the window's, the shell's).
    #[cfg(unix)]
    #[allow(unsafe_code)]
    fn pty() -> (i32, i32) {
        // SAFETY: plain POSIX calls on descriptors this test owns; ptsname's buffer is read at
        // once, before anything else could call it on this thread.
        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(master >= 0, "no pseudo-terminal");
            assert_eq!(libc::grantpt(master), 0);
            assert_eq!(libc::unlockpt(master), 0);
            let name = libc::ptsname(master);
            assert!(!name.is_null());
            let slave = libc::open(name, libc::O_RDWR | libc::O_NOCTTY);
            assert!(slave >= 0, "the terminal end of the pseudo-terminal");
            (master, slave)
        }
    }

    #[cfg(unix)]
    #[allow(unsafe_code)]
    fn echoes(fd: i32) -> bool {
        // SAFETY: termios is plain data that tcgetattr fills for the terminal `fd`.
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::tcgetattr(fd, &mut t) }, 0);
        t.c_lflag & libc::ECHO != 0
    }

    #[cfg(unix)]
    #[test]
    #[allow(unsafe_code)]
    fn the_passphrase_prompt_turns_the_terminals_echo_off_and_back_on() {
        let (master, slave) = pty();
        assert!(echoes(slave), "a terminal echoes what is typed");
        {
            let _quiet = EchoOff::on(slave).expect("echo off");
            assert!(
                !echoes(slave),
                "nothing typed is shown while the passphrase is read"
            );
        }
        assert!(echoes(slave), "the terminal is as it was afterwards");
        // SAFETY: closing the descriptors pty() opened.
        unsafe {
            libc::close(slave);
            libc::close(master);
        }
    }

    #[cfg(unix)]
    #[test]
    fn without_a_terminal_whose_echo_can_be_turned_off_there_is_no_prompt_at_all() {
        // a file is no terminal: echo cannot be turned off, so the passphrase is not asked for
        // (it would be shown); the caller says to pass it on stdin instead
        let f = tempfile::tempfile().unwrap();
        let fd = std::os::unix::io::AsRawFd::as_raw_fd(&f);
        assert!(EchoOff::on(fd).is_err());
    }

    /// X-DELTA-OPS-CMD-32: the plan of a new dev key names the key it replaces when one is there,
    /// and destroys nothing when none is (the old code set `destructive` by hand and listed no
    /// target); the plan of an import names the key it rebuilds over.
    #[tokio::test]
    async fn x_delta_ops_cmd_32_the_plans_of_a_new_and_an_imported_dev_key_name_the_key_they_replace(
    ) {
        use super::super::target::TargetKind;
        let dir = tempfile::tempdir().unwrap();
        let new = |dir: &Path| NewOpts {
            dev: true,
            share_b: dir.join("b.sealed"),
            share_c: Some(dir.join("c.txt")),
            offline_export: None,
            pass: Passphrase::Stdin,
            passphrases: None,
            dry_run: true,
        };
        let none = key_new(dir.path(), new(dir.path())).unwrap();
        assert!(
            !none.is_destructive() && none.targets().is_empty(),
            "{none:?}"
        );
        std::fs::write(dir.path().join(DEV_SEALED), b"sealed").unwrap();
        let replaced = key_new(dir.path(), new(dir.path())).unwrap();
        assert!(replaced.is_destructive(), "{replaced:?}");
        assert_eq!(replaced.targets().len(), 1, "{:?}", replaced.targets());
        assert_eq!(replaced.targets()[0].kind, TargetKind::Key);
        assert!(
            replaced.targets()[0].words.contains(DEV_SEALED),
            "{:?}",
            replaced.targets()
        );
        let import = key_import(
            dir.path(),
            ImportOpts {
                dev: true,
                shares: Vec::new(),
                export: None,
                share_b: None,
                share_c: None,
                pass: Passphrase::Stdin,
                dry_run: true,
            },
        )
        .await
        .unwrap();
        assert!(import.is_destructive() && import.dry_run, "{import:?}");
        assert_eq!(import.targets().len(), 1, "{:?}", import.targets());
        assert_eq!(import.targets()[0].kind, TargetKind::Key);
        assert!(
            import.targets()[0].words.contains(DEV_SEALED),
            "{:?}",
            import.targets()
        );
    }
}

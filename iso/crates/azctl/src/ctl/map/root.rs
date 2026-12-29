//! The root key of a cluster, on the operator's side.
//!
//! The root key vouches for the map keys and does nothing else. It is needed twice: when the cluster is founded, and when the map
//! key is replaced, because it was stolen, lost or is old. So it does not lie in the keychain of the computer that publishes maps
//! every day. `azctl map key init` writes it into a file that the person names, sealed with a passphrase, for a stick or a safe;
//! `azctl map key rotate` asks for that file and the passphrase.
//!
//! The local cluster of `azctl dev up` has no person who keeps a file: its root key lies beside its other state.

use std::path::{Path, PathBuf};

use azlin_proto::placement::names::RootId;
use azlin_proto::placement::sign::RootKey;
use zeroize::Zeroizing;

use super::super::config::{config_dir, write_private};
use super::super::env::Env;
use super::super::out;
use super::super::relkey::{self, Cost, Passphrase};

/// The first word of a stored root key.
const FORMAT: &str = "azlin-root-key-1";

/// The file with the sealed root key, and where its passphrase comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootFile {
    pub path: PathBuf,
    pub pass: Passphrase,
}

/// The file of the root key as a command names it. The passphrase is never an argument: other programs of this computer can read
/// those.
#[derive(clap::Args, Debug)]
pub struct RootArgs {
    /// The file with the root key, sealed with a passphrase. Keep it on a stick or in a safe
    #[arg(long, value_name = "FILE")]
    root_file: Option<PathBuf>,
    /// Its passphrase from one line of stdin (default: asked for in the terminal)
    #[arg(long, requires = "root_file")]
    passphrase_stdin: bool,
}

impl RootArgs {
    #[must_use]
    pub fn file(self) -> Option<RootFile> {
        let pass = if self.passphrase_stdin {
            Passphrase::Stdin
        } else {
            Passphrase::Terminal
        };
        self.root_file.map(|path| RootFile { path, pass })
    }
}

/// A root key at hand, and whether this run made it.
#[derive(Debug, Clone)]
pub enum AtHand {
    Made(RootKey),
    Kept(RootKey),
}

impl AtHand {
    #[must_use]
    pub const fn key(&self) -> &RootKey {
        match self {
            AtHand::Made(key) | AtHand::Kept(key) => key,
        }
    }
}

/// The root key as it is stored, always inside something that guards it: `azlin-root-key-1 <its name> <secret>`. The name says
/// that what comes back is what was stored.
fn text_of(key: &RootKey) -> Zeroizing<String> {
    let secret = Zeroizing::new(hex::encode(key.seed()));
    Zeroizing::new(format!("{FORMAT} {} {}\n", key.id(), secret.as_str()))
}

fn read(text: &str) -> Result<RootKey, String> {
    let mut words = text.split_whitespace();
    let (Some(FORMAT), Some(name), Some(secret), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return Err("it holds no root key".to_string());
    };
    let name = RootId::parse(name).map_err(|e| e.to_string())?;
    let seed = hex::decode(secret)
        .ok()
        .map(Zeroizing::new)
        .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
        .map(Zeroizing::new)
        .ok_or("its secret does not read")?;
    let key = RootKey::from_seed(&seed).map_err(|e| e.to_string())?;
    if key.id() != name {
        return Err(format!(
            "its secret is the one of root key {}, not of {name}",
            key.id()
        ));
    }
    Ok(key)
}

/// The file `sealed` opened with `pass`.
fn unseal(pass: &str, sealed: &[u8]) -> Result<RootKey, String> {
    let text = relkey::open(pass, sealed)?;
    read(std::str::from_utf8(&text).map_err(|_| "it holds no root key".to_string())?)
}

/// Opens the root key of `file`.
///
/// # Errors
/// There is no file, the passphrase is another one, or the file holds something else.
pub fn open(file: &RootFile) -> anyhow::Result<RootKey> {
    let pass = relkey::read_passphrase(file.pass, "passphrase of the root key", false)?;
    open_with(&file.path, &pass)
}

fn open_with(path: &Path, pass: &str) -> anyhow::Result<RootKey> {
    let sealed = std::fs::read(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    unseal(pass, &sealed)
        .map_err(|why| out::err(out::REFUSED, format!("{}: {why}", path.display())))
}

/// Makes a root key and writes it into `file`, or opens the one that is there: a run that was cut off after it had made the root key
/// goes on with it.
///
/// # Errors
/// The file cannot be written, or what is there does not open.
pub fn make_or_open(file: &RootFile) -> anyhow::Result<AtHand> {
    if file.path.try_exists()? {
        return open(file).map(AtHand::Kept);
    }
    let pass = relkey::read_passphrase(file.pass, "a passphrase for the root key", true)?;
    make(&file.path, &pass, relkey::COST).map(AtHand::Made)
}

fn make(path: &Path, pass: &str, cost: Cost) -> anyhow::Result<RootKey> {
    let key = RootKey::generate()?;
    let sealed = relkey::seal(pass, text_of(&key).as_bytes(), cost)
        .map_err(|why| anyhow::anyhow!("{}: {why}", path.display()))?;
    write_private(path, &sealed)?;
    // the only copy there is: it is read again before anything is signed with it
    let back = open_with(path, pass)?;
    anyhow::ensure!(
        back.id() == key.id(),
        "{}: another key came back than the one that was written",
        path.display()
    );
    Ok(key)
}

fn local_path(dir: &Path) -> PathBuf {
    dir.join("map-root.key")
}

/// The root key of the local cluster, made on the first use.
///
/// # Errors
/// `env` is another environment, whose root key lies on no computer unsealed; or the file cannot be read or written.
pub fn of_local_cluster(env: &str) -> anyhow::Result<RootKey> {
    anyhow::ensure!(
        Env::of(env).is_dev(),
        "{env}: only the local cluster keeps its root key on this computer"
    );
    of_local_cluster_in(&config_dir().join(env))
}

fn of_local_cluster_in(dir: &Path) -> anyhow::Result<RootKey> {
    let path = local_path(dir);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let bytes = Zeroizing::new(bytes);
            let text = std::str::from_utf8(&bytes)?;
            read(text).map_err(|why| anyhow::anyhow!("{}: {why}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = RootKey::generate()?;
            write_private(&path, text_of(&key).as_bytes())?;
            Ok(key)
        }
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
#[path = "root_tests.rs"]
mod tests;

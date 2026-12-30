//! The owner of a computer that is meant for a trial: the signing key and what is remembered of the server, in a folder of the trial.
//!
//! ```ignore
//! let owner = Owner::of(&work, &program)?;
//! owner.order(&ssh, &target, |server, known| server.set_relays(known, &relays, &mut OsRng))?;
//! ```

use std::{
    fs,
    io::{ErrorKind, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_orders::{
    send::{Known, Processor},
    OsRng, Rng,
};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{sig_keygen, SigningKeys},
};
use azworkspace_core::{
    server_orders::OwnedServer,
    ssh::{SshTransport, Target},
    words::{Outcome, Words},
};

/// How long one order may take. The first lock down can install a package.
pub const LIMIT: Duration = Duration::from_secs(600);

pub struct Owner {
    keys: SigningKeys,
    work: PathBuf,
    program: PathBuf,
}

/// # Errors
///
/// The computer gives no random numbers.
pub fn new_keys(rng: &mut dyn Rng) -> Result<SigningKeys, String> {
    sig_keygen(SUITE_STRONG_1024, rng).map(|(_, keys)| keys).map_err(|error| format!("no key: {error:?}"))
}

fn keys_in(work: &Path) -> Result<SigningKeys, String> {
    let path = work.join("owner.key");
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    match fs::read(&path) {
        Ok(bytes) => SigningKeys::from_bytes(SUITE_STRONG_1024, &bytes).map_err(|error| format!("{}: {error:?}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let keys = new_keys(&mut OsRng)?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&path).and_then(|mut file| file.write_all(&keys.to_bytes())).map_err(failed)?;
            Ok(keys)
        }
        Err(error) => Err(failed(error)),
    }
}

impl Owner {
    /// The owner in the folder `work`, which is made with a new key when it has none. `program` is `azlin-root` for the processor of the server.
    ///
    /// # Errors
    ///
    /// The folder or the key in it cannot be read or written.
    pub fn of(work: &Path, program: &Path) -> Result<Owner, String> {
        fs::create_dir_all(work).map_err(|error| format!("{}: {error}", work.display()))?;
        Ok(Owner { keys: keys_in(work)?, work: work.to_path_buf(), program: program.to_path_buf() })
    }

    #[must_use]
    pub fn keys(&self) -> &SigningKeys {
        &self.keys
    }

    fn known_path(&self) -> PathBuf {
        self.work.join("known.json")
    }

    /// What is remembered of the server. `None` before the first order.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn known(&self) -> Result<Option<Known>, String> {
        match fs::read(self.known_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| format!("known.json: {error}")),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("known.json: {error}")),
        }
    }

    /// # Errors
    ///
    /// The file cannot be written.
    pub fn keep(&self, known: Known) -> Result<(), String> {
        serde_json::to_vec(&known).map_err(|error| error.to_string()).and_then(|bytes| fs::write(self.known_path(), bytes).map_err(|error| error.to_string()))
    }

    /// The program from the file.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn fetch(&self, host: &str, processor: Processor) -> Outcome<Vec<u8>> {
        println!("the server has the processor {processor:?}");
        fs::read(&self.program).map_err(|error| Words::new("azworkspace-orders-refused").arg("host", host).arg("reason", error.to_string()))
    }

    /// Makes the server take the orders of this owner, and gives it those of `orders`.
    ///
    /// # Errors
    ///
    /// The words of the app, or `azworkspace-orders-refused` when the folder of the owner cannot be used.
    pub fn order<T>(&self, ssh: &dyn SshTransport, target: &Target, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> Outcome<T>) -> Outcome<T> {
        let folder = |error: String| Words::new("azworkspace-orders-refused").arg("host", &target.host).arg("reason", error);
        let fetch = |processor| self.fetch(&target.host, processor);
        let server = OwnedServer { ssh, target, keys: &self.keys, name: "trial", program: &fetch, limit: LIMIT };
        let mut known = server.take_orders(self.known().map_err(folder)?, &mut OsRng)?.known;
        let came = orders(&server, &mut known);
        // the number has risen whatever came of the order
        self.keep(known).map_err(folder)?;
        came
    }
}

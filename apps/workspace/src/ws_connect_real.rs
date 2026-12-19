//! The real seam of "Connect": the site and its certificate through the library of azproxy (`azproxy::cli::run`), in this
//! process. No program is started, so no token ever stands in the arguments or the environment of a process: the DNS proof
//! gets the token through `--token -`, which reads it from an [`Input`] that holds it in memory and wipes it when the call
//! is over. azproxy keeps its records in its own home, the one it shares with AzWorkspace.
//!
//! The owner key lives in the keychain of this app, under [`OWNER_KEY_ENTRY`]: a job reads it (through the keychain of
//! jobs) and hands it to azproxy in memory (`Keychain::with_owner_key`), the same way as the token. The first time, a key
//! file `<home>/owner.key` that azproxy made is moved into the keychain and removed. Every call blocks: only a job makes it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azproxy::{
    cli::{self, Env, Input, Vars},
    home::{home_dir, Home},
    keychain::{new_owner_key_text, owner_key_file_text, Keychain},
};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    connect::{cert_args, deploy_args, ConnectBackend, Points, Proof, Serve},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::{redact, Words},
};

/// The most characters of what azproxy said that the words of a failure carry.
const MAX_WHY_CHARS: usize = 300;

/// The most bytes of output of one call that are kept.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// The entry of the keychain of this app that holds the owner key of azproxy (the text of a key file).
pub(crate) const OWNER_KEY_ENTRY: &str = "azworkspace.azproxy.owner-key";

/// azproxy in this process, with the folders of this computer and the keychain of jobs.
pub(crate) struct AzproxyConnect {
    home: Option<PathBuf>,
    ssh_dir: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    keyring: Option<Arc<dyn KeyringStore>>,
}

/// The owner key of azproxy, from the keychain of this app. The first time the entry is not there: the key file in the
/// home of azproxy is checked, kept under [`OWNER_KEY_ENTRY`] and removed; with no file either, a new key is made and kept.
/// When the entry is there, no file is read. Runs in a job only.
pub(crate) fn owner_key(keyring: &dyn KeyringStore, home: Option<&Path>) -> Result<Zeroizing<String>, String> {
    if let Some(text) = keyring.get(OWNER_KEY_ENTRY).map_err(|error| error.to_string())? {
        return Ok(Zeroizing::new(text));
    }
    let file = home.map(|home| Home::new(home.to_path_buf()).owner_key_file()).filter(|file| file.is_file());
    let text = match &file {
        Some(file) => owner_key_file_text(file).map_err(|failure| failure.message)?,
        None => new_owner_key_text().map_err(|failure| failure.message)?,
    };
    keyring.set(OWNER_KEY_ENTRY, text.as_str()).map_err(|error| error.to_string())?;
    if let Some(file) = &file {
        std::fs::remove_file(file).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(text)
}

fn variable(name: &str) -> Option<String> {
    std::env::var_os(name).and_then(|value| value.into_string().ok())
}

impl AzproxyConnect {
    /// The folders as the program azproxy finds them (`AZPROXY_HOME`, `XDG_CONFIG_HOME`, `HOME`). Reads the environment
    /// only; touches no file and no keychain.
    pub(crate) fn of_this_computer() -> AzproxyConnect {
        let config_home = variable("XDG_CONFIG_HOME");
        #[cfg(windows)]
        let config_home = config_home.or_else(|| variable("LOCALAPPDATA"));
        let user_home = variable("HOME").or_else(|| variable("USERPROFILE"));
        AzproxyConnect {
            home: home_dir(variable("AZPROXY_HOME").as_deref(), config_home.as_deref(), variable("HOME").as_deref()),
            ssh_dir: user_home.map(|home| PathBuf::from(home).join(".ssh")),
            exe_dir: std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)),
            keyring: None,
        }
    }

    /// The same, with the keychain of a job, where the owner key is read. Makes no keychain call itself.
    pub(crate) fn with_keyring(self, keyring: Option<Arc<dyn KeyringStore>>) -> AzproxyConnect {
        AzproxyConnect { keyring, ..self }
    }

    /// The keychain azproxy gets for one command: the owner key in memory.
    fn keychain(&self) -> Result<Keychain, String> {
        let Some(keyring) = &self.keyring else {
            return Err("no keychain".to_string());
        };
        owner_key(keyring.as_ref(), self.home.as_deref()).map(Keychain::with_owner_key)
    }

    /// Runs one command. `token`, when given, is what `--token -` reads. Returns what azproxy wrote to its standard output
    /// (at most [`MAX_OUTPUT_BYTES`]). The error is the last line azproxy wrote to its standard error, without the token, at
    /// most [`MAX_WHY_CHARS`] characters.
    fn call(&self, args: &[String], token: Option<&Secret>) -> Result<Vec<u8>, String> {
        let keychain = self.keychain()?;
        let stdin = token.map(|token| {
            let bytes = Zeroizing::new(token.expose().as_bytes().to_vec());
            Input::new(move |cap| Ok(bytes.iter().take(cap).copied().collect()))
        });
        let env = Env {
            home: self.home.clone(),
            keychain,
            exe_dir: self.exe_dir.clone(),
            ssh_dir: self.ssh_dir.clone(),
            host_name: None,
            vars: Vars::default(),
            resolve: None,
            now: azproxy::clock::now(),
            stdin,
            cloudflare_api: None,
        };
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let status = cli::run(args, &env, &mut out, &mut err);
        drop(env);
        if status == 0 {
            out.truncate(MAX_OUTPUT_BYTES);
            return Ok(out);
        }
        err.truncate(MAX_OUTPUT_BYTES);
        let text = String::from_utf8_lossy(&err).to_string();
        let last = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("").trim().to_string();
        let last = match token {
            Some(token) => redact(&last, &[token.expose()]),
            None => last,
        };
        let shown: String = if last.is_empty() { format!("exit {status}") } else { last.chars().take(MAX_WHY_CHARS).collect() };
        Err(shown)
    }
}

/// Whether the JSON of `azproxy site list --json` (`{"sites": [{"host": ...}, ...], ...}`) names `host`.
pub(crate) fn lists_host(json: &[u8], host: &str) -> Result<bool, String> {
    let value: serde_json::Value = serde_json::from_slice(json).map_err(|error| error.to_string())?;
    let Some(sites) = value.get("sites").and_then(serde_json::Value::as_array) else {
        return Err("no site list".to_string());
    };
    Ok(sites.iter().any(|site| site.get("host").and_then(serde_json::Value::as_str) == Some(host)))
}

impl ConnectBackend for AzproxyConnect {
    fn is_sample(&self) -> bool {
        false
    }

    fn serves(&self, serve: &Serve, host: &str) -> Result<bool, Words> {
        let mut args = vec!["site".to_string(), "list".to_string()];
        args.extend(serve.flag());
        args.push("--json".to_string());
        self.call(&args, None)
            .and_then(|out| lists_host(&out, host))
            .map_err(|why| Words::new("azworkspace-connect-register-failed").arg("host", host).arg("why", why))
    }

    fn register(&self, serve: &Serve, host: &str, points: &Points) -> Result<(), Words> {
        self.call(&deploy_args(points, host, serve), None).map(|_| ()).map_err(|why| Words::new("azworkspace-connect-register-failed").arg("host", host).arg("why", why))
    }

    fn certificate(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>) -> Result<(), Words> {
        let token = if proof == Proof::Dns { token } else { None };
        if proof == Proof::Dns && token.is_none() {
            return Err(Words::new("azworkspace-connect-port-80-closed").arg("host", host));
        }
        self.call(&cert_args(host, serve, proof), token).map(|_| ()).map_err(|why| Words::new("azworkspace-connect-cert-failed").arg("host", host).arg("why", why))
    }
}

#[cfg(test)]
#[path = "ws_connect_real_test.rs"]
mod ws_connect_real_test;

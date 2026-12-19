//! The real seam of "Connect": the site and its certificate through the library of azproxy (`azproxy::cli::run`), in this
//! process. No program is started, so no token ever stands in the arguments or the environment of a process: the DNS proof
//! gets the token through `--token -`, which reads it from an [`Input`] that holds it in memory and wipes it when the call
//! is over. Nothing is written by this file; azproxy keeps its records in its own home, the one it shares with AzWorkspace.
//!
//! The owner key is where the azproxy of this build keeps it (`Keychain::of_this_build`): the file `<home>/owner.key` without
//! the cargo feature `keyring`, which this app does not switch on. Every call blocks: only a job makes it.

use std::path::PathBuf;

use azproxy::{
    cli::{self, Env, Input, Vars},
    home::home_dir,
    keychain::Keychain,
};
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

/// azproxy in this process, with the folders of this computer.
pub(crate) struct AzproxyConnect {
    home: Option<PathBuf>,
    ssh_dir: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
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
            exe_dir: std::env::current_exe().ok().and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)),
        }
    }

    /// Runs one command. `token`, when given, is what `--token -` reads. The error is the last line azproxy wrote to its
    /// standard error, without the token, at most [`MAX_WHY_CHARS`] characters.
    fn call(&self, args: &[String], token: Option<&Secret>) -> Result<(), String> {
        let stdin = token.map(|token| {
            let bytes = Zeroizing::new(token.expose().as_bytes().to_vec());
            Input::new(move |cap| Ok(bytes.iter().take(cap).copied().collect()))
        });
        let env = Env {
            home: self.home.clone(),
            keychain: Keychain::of_this_build(args),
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
            return Ok(());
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

impl ConnectBackend for AzproxyConnect {
    fn is_sample(&self) -> bool {
        false
    }

    fn register(&self, serve: &Serve, host: &str, points: &Points) -> Result<(), Words> {
        self.call(&deploy_args(points, host, serve), None).map_err(|why| Words::new("azworkspace-connect-register-failed").arg("host", host).arg("why", why))
    }

    fn certificate(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>) -> Result<(), Words> {
        let token = if proof == Proof::Dns { token } else { None };
        if proof == Proof::Dns && token.is_none() {
            return Err(Words::new("azworkspace-connect-port-80-closed").arg("host", host));
        }
        self.call(&cert_args(host, serve, proof), token).map_err(|why| Words::new("azworkspace-connect-cert-failed").arg("host", host).arg("why", why))
    }
}

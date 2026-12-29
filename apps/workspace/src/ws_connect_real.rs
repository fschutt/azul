//! The real seam of "Connect": the site and its certificate through the library of azproxy (`azproxy::cli::run`), in this
//! process. No program is started, so no token ever stands in the arguments or the environment of a process: the DNS proof
//! gets the token through `--token -`, which reads it from an [`Input`] that holds it in memory and wipes it when the call
//! is over. azproxy keeps its records in its own home, the one it shares with AzWorkspace.
//!
//! The owner key and the control key are azproxy's, in the keyring of its own service (`io.azlin.azproxy`, as its command
//! line keeps them): a job hands that keyring to azproxy (`Keychain::in_keyring`), behind the gate of the app. azproxy reads
//! the key there, and moves a key file of its first version (`<home>/owner.key`) into it on its own. Before a command that
//! would make a key (`deploy` of a folder packages with `create`), the job asks whether there is one: without one the flow
//! stops and offers the import; no key is ever made here. Every call blocks: only a job makes it.

use std::{
    net::ToSocketAddrs,
    path::{Path, PathBuf},
    sync::{mpsc::Sender, Arc, Mutex, PoisonError},
    time::Duration,
};

use azproxy::{
    cli::{self, Env, Input, OwnSsh, Vars},
    home::{home_dir, Home},
    keychain::Keychain,
    outcome::{Answer, Cause, Net, Reason},
};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    connect::{cert_args, deploy_args, trial_args, CertKind, ConnectBackend, Points, Proof, Serve, Shown, CERTIFICATE_LATER, CERTIFICATE_NAMES, NO_OWNER_KEY, NO_PAIR, OWN_PAIR},
    secret_stores::Zeroizing,
    page_file::PushStep,
    ssh::{Command, HostKey, KeyKind, Output, Reached, SshTransport, Target},
    stalwart_plan::Secret,
    words::{redact, Outcome, Words},
};

/// The most characters of what azproxy said that the words of a failure carry.
const MAX_WHY_CHARS: usize = 300;

/// The most lines beside an answer that are kept.
const MAX_NOTES: usize = 50;

/// The most bytes of output of one call. A longer one is a failure, never a shorter answer.
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// The most bytes of the error output that are kept.
const MAX_ERROR_BYTES: usize = 64 * 1024;

/// azproxy in this process, with the folders of this computer and the keyring of azproxy's keys.
pub(crate) struct AzproxyConnect {
    home: Option<PathBuf>,
    ssh_dir: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    keyring: Option<Arc<dyn KeyringStore>>,
    /// The way to the servers: it reads the keys that the app keeps.
    ssh: Option<Arc<dyn SshTransport>>,
    /// Where the servers answer HTTPS: 443, another port in the tests.
    https_port: u16,
}

/// The port of HTTPS.
const HTTPS_PORT: u16 = 443;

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
            ssh: None,
            https_port: HTTPS_PORT,
        }
    }

    /// azproxy with its home and its ssh folder in the folders of a test.
    #[cfg(test)]
    pub(crate) fn at(home: PathBuf, ssh_dir: PathBuf, keyring: Option<Arc<dyn KeyringStore>>) -> AzproxyConnect {
        AzproxyConnect { home: Some(home), ssh_dir: Some(ssh_dir), exe_dir: None, keyring, ssh: None, https_port: HTTPS_PORT }
    }

    /// The same, with the keyring of azproxy's keys of a job. Makes no keyring call itself.
    pub(crate) fn with_keyring(self, keyring: Option<Arc<dyn KeyringStore>>) -> AzproxyConnect {
        AzproxyConnect { keyring, ..self }
    }

    /// The same, reaching servers through `ssh`.
    pub(crate) fn with_ssh(self, ssh: Arc<dyn SshTransport>) -> AzproxyConnect {
        AzproxyConnect { ssh: Some(ssh), ..self }
    }

    /// The same, saying on `say` where each server is while a file goes to it. `proxies` names the proxy of each host.
    pub(crate) fn watched(&self, proxies: Vec<(String, String)>, say: Sender<(String, PushStep)>) -> AzproxyConnect {
        let inner = self.ssh.clone().unwrap_or_else(|| Arc::new(crate::ws_keyssh::KeySsh::new(None)));
        AzproxyConnect { home: self.home.clone(), ssh_dir: self.ssh_dir.clone(), exe_dir: self.exe_dir.clone(), keyring: self.keyring.clone(), https_port: self.https_port, ssh: Some(Arc::new(WatchedSsh { inner, proxies, say: Mutex::new(say) })) }
    }

    /// Whether `folder` is the home folder of the person or lies over it. It is no site, and a walk through it asks the system for its documents.
    pub(crate) fn holds_the_home(&self, folder: &Path) -> bool {
        self.ssh_dir.as_ref().is_some_and(|dir| dir.starts_with(folder))
    }

    /// The keychain azproxy gets for one command: the keyring, never a file.
    pub(crate) fn keychain(&self) -> Result<Keychain, Words> {
        self.keyring.clone().map(Keychain::in_keyring).ok_or_else(|| Words::new("azworkspace-connect-no-keychain"))
    }

    /// The keychain for a command that signs, once it is known that there is an owner key (none is made: the answer is
    /// [`NO_OWNER_KEY`]). `failed` words a keyring that did not answer.
    pub(crate) fn keychain_with_key(&self, failed: &dyn Fn(String) -> Words) -> Result<Keychain, Words> {
        let keychain = self.keychain()?;
        if let Some(dir) = &self.home {
            match keychain.has_owner_key(&Home::new(dir.clone())) {
                Ok(true) => {}
                Ok(false) => return Err(Words::new(NO_OWNER_KEY)),
                Err(failure) => return Err(failed(failure.message)),
            }
        }
        Ok(keychain)
    }

    /// Runs one command. `token`, when given, is what `--token -` reads. Returns what azproxy wrote to its standard output
    /// (at most [`MAX_OUTPUT_BYTES`]). The error is the last line azproxy wrote to its standard error, without the token, at
    /// most [`MAX_WHY_CHARS`] characters.
    fn call(&self, keychain: Keychain, args: &[String], token: Option<&Secret>) -> Result<Vec<u8>, String> {
        let ran = self.run(keychain, args, token);
        if ran.status == 0 {
            return Ok(ran.out.to_vec());
        }
        Err(ran.why)
    }

    /// Runs one command and keeps all it said: the exit status, the standard output (at most [`MAX_OUTPUT_BYTES`], wiped when
    /// it is dropped: a preview link is in it) and the last line of the error output, as [`AzproxyConnect::call`] words it.
    pub(crate) fn run(&self, keychain: Keychain, args: &[String], token: Option<&Secret>) -> Ran {
        self.run_up_to(MAX_OUTPUT_BYTES, keychain, args, token)
    }

    /// The same for an answer of up to `most` bytes.
    pub(crate) fn run_up_to(&self, most: usize, keychain: Keychain, args: &[String], token: Option<&Secret>) -> Ran {
        let stdin = token.map(|token| {
            let bytes = Zeroizing::new(token.expose().as_bytes().to_vec());
            Input::new(move |cap| Ok(bytes.iter().take(cap).copied().collect()))
        });
        let heard = azproxy::outcome::Heard::default();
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
            heard: heard.clone(),
            patience: azproxy::shows::Patience::default(),
            cloudflare_api: None,
            allow_classical_kex: false,
            ssh: self.ssh.clone().map(OwnSsh),
            colour: false,
        };
        let mut out: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::new());
        let mut err: Vec<u8> = Vec::new();
        let status = cli::run(args, &env, &mut *out, &mut err);
        drop(env);
        if out.len() > most {
            return Ran { status: 1, rows: heard.rows(), out: Zeroizing::new(Vec::new()), why: format!("the answer is longer than {most} bytes"), notes: Vec::new() };
        }
        err.truncate(MAX_ERROR_BYTES);
        let text = String::from_utf8_lossy(&err).to_string();
        let last = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("").trim().to_string();
        let last = match token {
            Some(token) => redact(&last, &[token.expose()]),
            None => last,
        };
        let why: String = if last.is_empty() { format!("exit {status}") } else { last.chars().take(MAX_WHY_CHARS).collect() };
        // the reason of a certificate is a line of the output: a server that repeats the token brings it nowhere
        if let (Some(token), Ok(text)) = (token, std::str::from_utf8(&out)) {
            if text.contains(token.expose()) {
                out = Zeroizing::new(redact(text, &[token.expose()]).into_bytes());
            }
        }
        let notes = if token.is_some() { Vec::new() } else { notes_of(&text) };
        Ran { status, rows: heard.rows(), out, why, notes }
    }

    /// Orders the certificate of `host` with the command `args`; the DNS proof reads `token`.
    fn order(&self, args: &[String], host: &str, proof: Proof, token: Option<&Secret>) -> Result<(), Words> {
        let token = if proof == Proof::Dns { token } else { None };
        if proof == Proof::Dns && token.is_none() {
            return Err(Words::new("azworkspace-connect-port-80-closed").arg("host", host));
        }
        let failed = |why: String| Words::new("azworkspace-connect-cert-failed").arg("host", host).arg("why", why);
        let ran = self.run(self.keychain_with_key(&failed)?, args, token);
        ordered(&ran, host)
    }

    /// Where the folders of the sites are that this app makes: beside the person's own files, because plugins and a theme are put in there. None
    /// without a home folder.
    pub(crate) fn sites_dir(&self) -> Option<PathBuf> {
        self.ssh_dir.as_ref().and_then(|dir| dir.parent()).map(|home| home.join("Azlin Sites"))
    }

    /// The home of azproxy's records, when there is one.
    pub(crate) fn home(&self) -> Option<Home> {
        self.home.clone().map(Home::new)
    }
}

/// A transport that says when a file starts to go to a server and when it is there.
struct WatchedSsh {
    inner: Arc<dyn SshTransport>,
    /// The host and the name of the proxy on it.
    proxies: Vec<(String, String)>,
    say: Mutex<Sender<(String, PushStep)>>,
}

impl WatchedSsh {
    fn say(&self, host: &str, step: PushStep) {
        for (_, name) in self.proxies.iter().filter(|(known, _)| known == host) {
            let _ = self.say.lock().unwrap_or_else(PoisonError::into_inner).send((name.clone(), step));
        }
    }
}

impl SshTransport for WatchedSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.inner.scan_host_key(host, port)
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        self.inner.scan_host_keys(host, port)
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        self.inner.scan_host_keys_of(host, port, kinds)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.inner.run(target, script, timeout)
    }

    fn start(&self, target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        self.inner.start(target, command, input, timeout)
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.say(&target.host, PushStep::Copying);
        let done = self.inner.copy_file(target, local, remote, timeout);
        self.say(&target.host, if done.is_ok() { PushStep::Checking } else { PushStep::Failed });
        done
    }
}

/// The exit status of azproxy for "not now, try later".
pub(crate) const LATER: i32 = 75;

/// What one command of azproxy said.
pub(crate) struct Ran {
    /// The exit status: 0 when it worked.
    pub(crate) status: i32,
    /// What came of it on each server it was for; none when it ended before it asked one.
    pub(crate) rows: Vec<(String, Answer<()>)>,
    /// The standard output, wiped when it is dropped.
    pub(crate) out: Zeroizing<Vec<u8>>,
    /// The last line of the error output, without the token, or `exit N`.
    pub(crate) why: String,
    /// What it said beside its answer, a line each. Empty for a command that got a token.
    pub(crate) notes: Vec<String>,
}

/// The sentences of azproxy in its error output, at most [`MAX_NOTES`]; the last one counts what is left out.
pub(crate) fn notes_of(text: &str) -> Vec<String> {
    let said: Vec<&str> = text.lines().filter_map(|line| line.strip_prefix("azproxy: ")).collect();
    let mut notes: Vec<String> = said.iter().take(MAX_NOTES).map(|line| line.chars().take(MAX_WHY_CHARS).collect()).collect();
    if said.len() > MAX_NOTES {
        notes.push(format!("{} more lines", said.len() - MAX_NOTES));
    }
    notes
}

impl Ran {
    /// The rows with what each server said it did, for a command with `--json`. A server whose answer is not in the output is one of which nothing
    /// is known.
    pub(crate) fn said(&self) -> Vec<(String, Answer<serde_json::Value>)> {
        let shown = serde_json::from_slice::<serde_json::Value>(&self.out).ok();
        let did = |server: &str| {
            let rows = shown.as_ref()?.get("servers")?.as_array()?;
            rows.iter().find(|row| row["server"] == server)?.get("did").filter(|did| !did.is_null()).cloned()
        };
        let row = |(server, answer): &(String, Answer<()>)| {
            let unread = || Answer::NotKnown(Reason::new(Cause::Net(Net::Unreadable), "what the server said is not in the answer"));
            (server.clone(), answer.clone().then(|()| did(server).map_or_else(unread, Answer::Done)))
        };
        self.rows.iter().map(row).collect()
    }
}

/// Whether every server of the JSON of `azproxy site list --json` serves `host`. The list of a network has a row for each server
/// (`proxies`): one that does not answer or has not got the site is a server that still needs it. The list of one server has its
/// `sites` only.
pub(crate) fn lists_host(json: &[u8], host: &str) -> Result<bool, String> {
    let value: serde_json::Value = serde_json::from_slice(json).map_err(|error| error.to_string())?;
    let names = |list: &serde_json::Value| list.get("sites").and_then(serde_json::Value::as_array).is_some_and(|sites| sites.iter().any(|site| site.get("host").and_then(serde_json::Value::as_str) == Some(host)));
    if let Some(proxies) = value.get("proxies").and_then(serde_json::Value::as_array).filter(|proxies| !proxies.is_empty()) {
        return Ok(proxies.iter().all(|proxy| proxy.get("reachable").and_then(serde_json::Value::as_bool) == Some(true) && names(proxy)));
    }
    let Some(sites) = value.get("sites").and_then(serde_json::Value::as_array) else {
        return Err("no site list".to_string());
    };
    Ok(sites.iter().any(|site| site.get("host").and_then(serde_json::Value::as_str) == Some(host)))
}

/// Why a certificate did not come. While the servers order it, the last line of the error output only says which step runs; what each
/// server reported at the end is a line of the output, with its name before it.
pub(crate) fn reason_of(ran: &Ran) -> String {
    if !ran.why.starts_with('[') {
        return ran.why.clone();
    }
    let text = String::from_utf8_lossy(&ran.out);
    let said = |line: &&str| line.contains(": ") && !["Next: ", "account of "].iter().any(|start| line.starts_with(start)) && !["have their certificate", "can answer the authority", "writes the DNS record itself"].iter().any(|part| line.contains(part));
    text.lines().rev().find(said).map_or_else(|| ran.why.clone(), |line| line.trim().chars().take(MAX_WHY_CHARS).collect())
}

/// What an order for a certificate came to: there, to be tried later, or refused.
pub(crate) fn ordered(ran: &Ran, host: &str) -> Result<(), Words> {
    let key = match ran.status {
        0 => return Ok(()),
        LATER => CERTIFICATE_LATER,
        _ if ran.why.contains(azproxy::acme_owner::NAMES_DIFFER) => CERTIFICATE_NAMES,
        _ => "azworkspace-connect-cert-failed",
    };
    Err(Words::new(key).arg("host", host).arg("why", reason_of(ran)))
}

/// What the server at `server` shows for `host`; `None` when it shows no certificate or does not answer.
fn look_at(server: &str, port: u16, host: &str) -> Option<Shown> {
    let address = (server, port).to_socket_addrs().ok()?.next()?;
    let shown = azproxy::certlook::shown(host, address, azproxy::certlook::browser_roots(), azproxy::certlook::WAIT).ok()??;
    Some(Shown { issuer: shown.issuer, own: shown.own, trusted: shown.trusted })
}

/// What the server `name` says of the certificate of `host` in the JSON of `azproxy site list`: the word of its state, and whether
/// it renews it. The list of a network has a row for each server, the one of a server its `sites` only. `None`: the server did not
/// answer or does not have the site.
pub(crate) fn said_of(json: &[u8], name: &str, host: &str) -> Option<(String, bool)> {
    let value = serde_json::from_slice::<serde_json::Value>(json).ok()?;
    let text = |value: &serde_json::Value, key: &str| value.get(key).and_then(serde_json::Value::as_str).map(str::to_string);
    let rows = value.get("proxies").and_then(serde_json::Value::as_array).filter(|proxies| !proxies.is_empty());
    let server = match rows {
        Some(proxies) => proxies.iter().find(|proxy| text(proxy, "name").as_deref() == Some(name))?,
        None => &value,
    };
    let site = server.get("sites")?.as_array()?.iter().find(|site| text(site, "host").as_deref() == Some(host))?;
    let certificate = site.get("certificate")?;
    if certificate.is_null() {
        // HTTPS is off for the site, and it has none; or the server cannot read what it knows of it, and a file of a person may be there
        let unreadable = text(site, "problem").is_some_and(|problem| problem.contains(azproxy::sitelist::CERTIFICATE_UNREADABLE));
        return Some((if unreadable { String::new() } else { NO_PAIR.to_string() }, false));
    }
    let yes = |key: &str| certificate.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    // a newer azproxy says `none` and `self_signed` for the pair the server made for itself, an older one the word alone
    let state = if yes("self_signed") { OWN_PAIR.to_string() } else { text(certificate, "state").unwrap_or_default() };
    Some((state, text(certificate, "renewal").is_some() && !yes("failing")))
}

impl ConnectBackend for AzproxyConnect {
    fn is_sample(&self) -> bool {
        false
    }

    fn serves(&self, serve: &Serve, host: &str) -> Result<bool, Words> {
        let failed = |why: String| Words::new("azworkspace-connect-serves-unknown").arg("servers", serve.name()).arg("host", host).arg("why", why);
        let mut args = vec!["site".to_string(), "list".to_string()];
        args.extend(serve.flag());
        args.push("--json".to_string());
        self.call(self.keychain()?, &args, None).and_then(|out| lists_host(&out, host)).map_err(failed)
    }

    fn register(&self, serve: &Serve, host: &str, points: &Points) -> Result<(), Words> {
        let failed = |why: String| Words::new("azworkspace-connect-register-failed").arg("host", host).arg("why", why);
        let keychain = self.keychain_with_key(&failed)?;
        self.call(keychain, &deploy_args(points, host, serve), None).map(|_| ()).map_err(failed)
    }

    fn certificate(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>, replace: bool) -> Result<(), Words> {
        self.order(&cert_args(host, serve, proof, replace), host, proof, token)
    }

    fn trial(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>, replace: bool) -> Result<(), Words> {
        self.order(&trial_args(host, serve, proof, replace), host, proof, token)
    }

    fn stop_renewal(&self, serve: &Serve, host: &str) -> Result<(), Words> {
        let failed = |why: String| Words::new("azworkspace-connect-stop-failed").arg("host", host).arg("why", why);
        let mut args = vec!["acme".to_string(), "off".to_string(), host.to_string()];
        args.extend(serve.flag());
        self.call(self.keychain()?, &args, None).map(|_| ()).map_err(failed)
    }

    fn certificates(&self, serve: &Serve, host: &str) -> Result<Vec<(String, CertKind)>, Words> {
        let failed = |why: String| Words::new("azworkspace-connect-cert-failed").arg("host", host).arg("why", why);
        let home = self.home().ok_or_else(|| Words::new("azworkspace-connect-no-keychain"))?;
        let names = match serve {
            Serve::Network(name) => home.network(name).map_err(|failure| failed(failure.message))?.members,
            Serve::Proxy(name) => vec![name.clone()],
        };
        let mut args = vec!["site".to_string(), "list".to_string()];
        args.extend(serve.flag());
        args.push("--json".to_string());
        // the exit status is not 0 when one server is silent; what the others said still counts
        let listing = self.run(self.keychain()?, &args, None).out;
        let port = self.https_port;
        // every server is asked at the same time: a silent one costs its wait once
        std::thread::scope(|scope| {
            let looks: Vec<_> = names
                .iter()
                .take(azworkspace_core::connect::MOST_ADDRESSES)
                .map(|name| {
                    let server = home.record(name).ok().and_then(|record| record.login.split_once('@').map(|(_, server)| server.to_string()));
                    scope.spawn(move || (name.clone(), server.and_then(|server| look_at(&server, port, host))))
                })
                .collect();
            looks
                .into_iter()
                .filter_map(|look| look.join().ok())
                .map(|(name, shown)| {
                    // without its word nobody knows who renews the certificate
                    let (state, renews) = said_of(&listing, &name, host).ok_or_else(|| Words::new("azworkspace-connect-cert-not-said").arg("server", &name).arg("host", host))?;
                    let kind = CertKind::of(shown.as_ref(), &state, renews);
                    Ok((name, kind))
                })
                .collect()
        })
    }

    fn import_owner_key(&self, text: &Secret) -> Result<(), Words> {
        self.keychain()?.import_owner_key(text.expose()).map_err(|failure| match failure.code.as_str() {
            "owner-key" => Words::new("azworkspace-connect-owner-key-invalid"),
            "owner-key-twice" => Words::new("azworkspace-connect-owner-key-other"),
            _ => Words::new("azworkspace-connect-import-failed").arg("why", failure.message.chars().take(MAX_WHY_CHARS).collect::<String>()),
        })
    }
}

#[cfg(test)]
#[path = "ws_connect_real_test.rs"]
mod ws_connect_real_test;

//! The real seam of the programs of a server: `azproxy install --ssh` through [`azproxy::install`] and `azci install --ssh`
//! through [`azci::install`], both in this process. The four steps are the ones of the command lines (connect, copy, install,
//! check) and come to the window as they happen. The server is reached with the transport of the window: the key the app keeps
//! (`store:NAME`, read from the keyring of jobs when the call runs) or the key file the person pointed at. The host key must be
//! the one the person confirmed; each program pins it in its own `known_hosts` and keeps its record in its own folder. Every
//! call blocks: only a job makes it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azproxy::{
    app_install,
    home::{home_dir, Home},
    install::{self, Event, InstallArgs},
    keychain::Keychain,
    server_program::{self, ServerSource, DEFAULT_SOURCE, RELEASE_KEY, SOURCE_VARIABLE},
};
use azci::mesh::net::{network, over_ssh, util::Home as MeshHome};
use azul_crypto::rng::OsRng;
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Installed, Program, ReachedBy, INSTALL_STAGES},
    key_store::load,
    ssh::{Account, SshTransport, Target},
    ssh_russh::RusshSsh,
    ssh_upgrade::{Came, KeyChange, Like},
    stalwart_plan::Secret,
    words::Words,
};

use crate::{ws_keyssh::KeySsh, ws_keystore::KeyringKeys};

/// The exit status azproxy and azci give when the server could not be reached (sysexits' "try again later").
const TRY_LATER: i32 = 75;

/// Where a server for pages answers its visitors: on every address it has, with HTTPS on 443 and the redirect on 80.
static EVERY_ADDRESS: &str = "0.0.0.0";
const HTTPS_PORT: u16 = 443;

/// The account that azci gets on a server that the person signs in to as root: whoever can push to a repository runs programs in it.
static AZCI_USER: &str = "azci";

/// The network of azci that this computer makes when it is in none.
static FIRST_NETWORK: &str = "main";

/// The most characters of what azproxy or azci said that a failure keeps for the log.
const MAX_TEXT_CHARS: usize = 300;

fn variable(name: &str) -> Option<String> {
    std::env::var_os(name).and_then(|value| value.into_string().ok())
}

/// Where the programs for the servers come from: the releases that this build trusts. They are kept in the folder of azproxy.
pub(crate) fn server_source(home: &Home) -> ServerSource {
    ServerSource {
        base: variable(SOURCE_VARIABLE).filter(|base| !base.is_empty()).unwrap_or_else(|| DEFAULT_SOURCE.to_string()),
        cache: home.programs_dir(),
        release: RELEASE_KEY.map(str::to_string),
        now: azproxy::clock::now(),
    }
}

/// azproxy's and azci's install in this process.
pub(crate) struct AzproxyInstall {
    home: Option<PathBuf>,
    azci_store: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    /// The keyring of the keys the app keeps, for a server whose key is in it.
    keyring: Option<Arc<dyn KeyringStore>>,
    /// The keyring of azproxy's own keys (`io.azlin.azproxy`): the control key the proxy is told to take records from.
    owner_keyring: Option<Arc<dyn KeyringStore>>,
    /// The folder of azci with the keys of this computer in its network, and the keyring where they may be instead. It never asks the person.
    azci_mesh: Option<PathBuf>,
    azci_keys: Option<Arc<dyn KeyringStore>>,
    /// The transport of a test; none: OpenSSH for a key file, the key store for a key the app keeps.
    ssh: Option<Arc<dyn SshTransport>>,
    /// Optional release key hex override for azci tests.
    #[cfg(test)]
    azci_release_key: Option<String>,
}

impl AzproxyInstall {
    /// azproxy's home and azci's store as their command lines find them, the folder of this program, and the keyrings.
    /// Reads the environment only; creates no folders.
    pub(crate) fn of_this_computer(keyring: Option<Arc<dyn KeyringStore>>, owner_keyring: Option<Arc<dyn KeyringStore>>, azci_keys: Option<Arc<dyn KeyringStore>>) -> AzproxyInstall {
        let config_home = variable("XDG_CONFIG_HOME");
        #[cfg(windows)]
        let config_home = config_home.or_else(|| variable("LOCALAPPDATA"));
        AzproxyInstall {
            home: home_dir(variable("AZPROXY_HOME").as_deref(), config_home.as_deref(), variable("HOME").as_deref()),
            azci_store: azci::job::store_root_in(&variable).ok(),
            exe_dir: std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)),
            keyring,
            owner_keyring,
            azci_mesh: MeshHome::dir_in(&variable).ok(),
            azci_keys,
            ssh: None,
            #[cfg(test)]
            azci_release_key: None,
        }
    }

    /// azproxy with its home in `home` and azci with its store in `home/azci`, reaching servers through `ssh`.
    #[cfg(test)]
    pub(crate) fn at(home: PathBuf, ssh: Arc<dyn SshTransport>) -> AzproxyInstall {
        AzproxyInstall {
            azci_store: Some(home.join("azci")),
            azci_mesh: Some(home.join("azci-mesh")),
            azci_keys: None,
            home: Some(home),
            exe_dir: None,
            keyring: None,
            owner_keyring: None,
            ssh: Some(ssh),
            azci_release_key: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_exe_dir(mut self, dir: PathBuf) -> AzproxyInstall {
        self.exe_dir = Some(dir);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_azci_release_key(mut self, hex: String) -> AzproxyInstall {
        self.azci_release_key = Some(hex);
        self
    }

    /// This computer in its network of azci. One that is in none makes one: its key signs who is in and what a repository may do.
    fn mesh_home(&self) -> Result<MeshHome, InstallError> {
        let failed = |text: String| InstallError::Failed { step: None, text };
        let dir = self.azci_mesh.clone().ok_or_else(|| failed("azci has no folder for its network".to_string()))?;
        let home = match &self.azci_keys {
            Some(keys) => MeshHome::for_signing(dir, keys.clone()),
            None => MeshHome::without_keyring(dir),
        };
        let network = network::own_or_new(&home, FIRST_NETWORK).map_err(failed)?;
        if network.owner_here { Ok(home) } else { Err(InstallError::NotJoined(over_ssh::NotJoined::NotOwner { keeper: network.keeper_name, network: network.name }.to_string())) }
    }

    /// The public half of the key of the plan, as a line of `authorized_keys`: from the file beside a key file, or from the key itself.
    fn public_line(&self, plan: &InstallPlan) -> Result<String, Words> {
        #[cfg(test)]
        if self.ssh.is_some() {
            return Ok(TEST_KEY.to_string());
        }
        let unusable = || Words::new("azworkspace-ssh-key-unusable");
        let key = match (&plan.key_store, &plan.key_file, &self.keyring) {
            (Some(name), _, Some(keyring)) => load(&KeyringKeys::new(keyring.clone()), name)?,
            (Some(_), _, None) => return Err(Words::new("azworkspace-connect-no-keychain")),
            (None, Some(file), _) => match std::fs::read_to_string(format!("{file}.pub")) {
                Ok(line) => return Ok(line),
                Err(_) => Secret::new(&std::fs::read_to_string(file).map_err(|_| unusable())?),
            },
            (None, None, _) => return Err(Words::new("azworkspace-program-no-key")),
        };
        Ok(RusshSsh::new(&key, None, azul_appkit::update::unix_now())?.public_line())
    }

    /// The transport and the `--key` of the plan.
    fn transport(&self, plan: &InstallPlan) -> Result<(Arc<dyn SshTransport>, PathBuf), InstallError> {
        let key = match (&plan.key_store, &plan.key_file) {
            (Some(name), _) => PathBuf::from(format!("store:{name}")),
            (None, Some(file)) => PathBuf::from(file),
            (None, None) => return Err(InstallError::Refused(Words::new("azworkspace-program-no-key"))),
        };
        if let Some(ssh) = &self.ssh {
            return Ok((ssh.clone(), key));
        }
        if plan.key_store.is_some() && self.keyring.is_none() {
            return Err(InstallError::Refused(Words::new("azworkspace-connect-no-keychain")));
        }
        Ok((Arc::new(KeySsh::new(self.keyring.clone())), key))
    }
}

/// Makes the account of azci on a server whose root account the person has. Its services go on without a login. An account of that name that is no work of
/// AzWorkspace belongs to somebody else and stays as it is.
static ACCOUNT_SCRIPT: &str = "set -eu
note=/var/lib/azworkspace/azci-account
if id azci >/dev/null 2>&1; then
  if [ ! -e \"$note\" ]; then echo 'the server has an account azci that AzWorkspace did not make' >&2; exit 1; fi
else
  mkdir -p -m 755 /var/lib/azworkspace
  useradd --create-home --user-group --shell /bin/bash azci
  : > \"$note\"
fi
if ! command -v git >/dev/null 2>&1 && command -v apt-get >/dev/null 2>&1; then
  (apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q git) </dev/null >/dev/null 2>&1 || :
fi
if command -v loginctl >/dev/null 2>&1; then loginctl enable-linger azci; fi
";

/// Makes the account, and lets the key of this connection in.
fn make_account(ssh: &dyn SshTransport, root: &Target, key: &KeyChange) -> Result<(), String> {
    as_root(ssh, root, ACCOUNT_SCRIPT)?;
    match key.send(ssh, root, azci::install::SCRIPT_TIMEOUT).map_err(|words| words.to_string())? {
        Came::Made => Ok(()),
        Came::Not { code } => Err(format!("the key of the account {AZCI_USER} was not written (code {code})")),
    }
}

/// The root account of the server of `plan`, with the host keys that azci keeps.
fn root_target(plan: &InstallPlan, host: &str, key: &Path, store_root: &Path) -> Target {
    Target { host: host.to_string(), port: plan.ssh_port, user: "root".to_string(), key_path: key.to_path_buf(), known_hosts: store_root.join("known_hosts") }
}

/// Runs a script of this file as root; `Err` has the first line of what went wrong.
fn as_root(ssh: &dyn SshTransport, root: &Target, script: &str) -> Result<(), String> {
    let out = ssh.run(root, script, azci::install::SCRIPT_TIMEOUT).map_err(|words| words.to_string())?;
    if out.code == 0 { Ok(()) } else { Err(over_ssh::first_line(&out.stderr)) }
}

/// The arguments of `azproxy install --ssh` for the plan: the login, the key, the name of the program, the host key the person
/// confirmed. The server is there for visitors, so it answers on 443 and 80 (`--public`); for the rest the defaults of the command line hold.
pub(crate) fn install_args(plan: &InstallPlan, key: PathBuf, source: Option<ServerSource>) -> InstallArgs {
    let ssh = if plan.ssh_port == 22 { plan.login.clone() } else { format!("{}:{}", plan.login, plan.ssh_port) };
    InstallArgs { ssh, key, name: Some(plan.name.clone()), host_key: Some(plan.host_key.clone()), https_bind: Some(EVERY_ADDRESS.to_string()), server_source: source, ..InstallArgs::default() }
}

/// The arguments of `azci install --ssh` for the plan.
pub(crate) fn azci_install_args(plan: &InstallPlan, key: PathBuf, release_key: Option<String>) -> azci::install::InstallArgs {
    let ssh = if plan.ssh_port == 22 { plan.login.clone() } else { format!("{}:{}", plan.login, plan.ssh_port) };
    azci::install::InstallArgs {
        ssh,
        key,
        name: Some(plan.name.clone()),
        binary: None,
        host_key: Some(plan.host_key.clone()),
        allow_classical_kex: false,
        release_key,
    }
}

/// What a failure of azproxy or azci (its `code`, its exit status, its sentence) is for the window. `step` is the last step that began.
pub(crate) fn error_of(code: &str, exit: i32, message: &str, step: Option<u8>) -> InstallError {
    if code.starts_with("host-key") {
        return InstallError::HostKeyChanged;
    }
    if code == azproxy::outcome::SSH_UNREACHABLE || code == azproxy::outcome::SSH_LOST || (exit == TRY_LATER && step.is_none()) {
        return InstallError::Unreachable;
    }
    InstallError::Failed { step, text: message.chars().take(MAX_TEXT_CHARS).collect() }
}

impl InstallBackend for AzproxyInstall {
    fn is_sample(&self) -> bool {
        false
    }

    fn install(&self, plan: &InstallPlan, progress: &mut dyn FnMut(InstallStage)) -> Result<Installed, InstallError> {
        if plan.program == Program::Azci {
            let store_root = self.azci_store.clone().ok_or_else(|| InstallError::Failed { step: None, text: "azci has no store folder".to_string() })?;
            let (ssh, key) = self.transport(plan)?;
            let mesh = self.mesh_home()?;
            let root = plan.login.strip_prefix("root@").map(|host| root_target(plan, host, &key, &store_root));
            let plan = match &root {
                Some(root) => {
                    azci::install::trust_host(ssh.as_ref(), &store_root, &root.host, root.port, Some(&plan.host_key), &mut |seen| seen.fingerprint == plan.host_key)
                        .map_err(|failure| error_of(&failure.code, failure.exit, &failure.message, None))?;
                    let key = self.public_line(plan).and_then(|line| KeyChange::let_in(Account::Other(AZCI_USER), &line, Like::NoKey)).map_err(InstallError::Refused)?;
                    make_account(ssh.as_ref(), root, &key).map_err(|text| InstallError::Failed { step: Some(1), text })?;
                    InstallPlan { login: format!("{AZCI_USER}@{}", root.host), ..plan.clone() }
                }
                None => plan.clone(),
            };
            let plan = &plan;
            #[cfg(test)]
            let release_key = self.azci_release_key.clone();
            #[cfg(not(test))]
            let release_key = None;
            let args = azci_install_args(plan, key, release_key);
            let confirmed = plan.host_key.clone();
            let mut step: Option<u8> = None;
            let mut on = |event: &azci::install::Event| {
                if let azci::install::Event::Step { step: number, .. } = event {
                    step = Some(*number);
                    if let Some(stage) = INSTALL_STAGES.iter().copied().find(|stage| stage.number() == *number) {
                        progress(stage);
                    }
                }
            };
            let done = azci::install::run_in_process(ssh.as_ref(), &store_root, &mesh, &args, self.exe_dir.as_deref(), &mut |seen| seen.fingerprint == confirmed, &mut on);
            return match done {
                Ok(installed) => {
                    // jobs that run on the machine itself need this once, from root
                    let in_the_way = root.as_ref().and_then(|root| as_root(ssh.as_ref(), root, &azci::install::box_script(AZCI_USER, &installed.sha384)).err());
                    let with_box = |why: String| in_the_way.iter().fold(why, |all, more| format!("{all}; {more}"));
                    match installed.joined {
                        Ok(over_ssh::Brought { listens: over_ssh::Listens::On(port), .. }) => {
                            Ok(Installed { version: installed.version, changed: installed.changed, reached_by: ReachedBy::Machines { port }, next: Some(installed.next), in_the_way })
                        }
                        Ok(over_ssh::Brought { listens: over_ssh::Listens::Not(why), .. }) | Err(over_ssh::NotJoined::Listed(why)) => Err(InstallError::NoJobs(with_box(why))),
                        Err(why) => Err(InstallError::NotJoined(with_box(why.to_string()))),
                    }
                }
                Err(failure) => Err(error_of(&failure.code, failure.exit, &failure.message, step)),
            };
        }
        let home = self.home.clone().map(Home::new).ok_or_else(|| InstallError::Failed { step: None, text: "azproxy has no home folder".to_string() })?;
        let home = match &self.owner_keyring {
            Some(keyring) => home.with_keychain(Keychain::in_keyring(keyring.clone())),
            None => home,
        };
        let (ssh, key) = self.transport(plan)?;
        let source = server_source(&home);
        let args = install_args(plan, key, Some(source.clone()));
        let confirmed = plan.host_key.clone();
        let mut step: Option<u8> = None;
        let mut on = |event: &Event| {
            if let Event::Step { step: number, .. } = event {
                step = Some(*number);
                if let Some(stage) = INSTALL_STAGES.iter().copied().find(|stage| stage.number() == *number) {
                    progress(stage);
                }
            }
        };
        let done = install::run_in_process(ssh.as_ref(), &home, &args, self.exe_dir.as_deref(), &mut |seen| seen.fingerprint == confirmed, &mut on);
        match done {
            Ok(installed) => {
                // a website that is a program (one with a database) runs only where the app runner is
                let runner = server_program::newest(&source)
                    .and_then(|release| app_install::add(ssh.as_ref(), &home, &source, &release, &installed.name, &mut OsRng, &mut |_| {}))
                    .err()
                    .map(|failure| failure.message.chars().take(MAX_TEXT_CHARS).collect::<String>());
                Ok(Installed {
                    version: installed.version,
                    changed: installed.changed,
                    reached_by: ReachedBy::Browsers { https: HTTPS_PORT },
                    next: Some(format!("azproxy status --proxy {}", installed.name)),
                    in_the_way: installed.firewall.into_iter().chain(runner).reduce(|all, more| format!("{all}; {more}")),
                })
            }
            Err(failure) => Err(error_of(&failure.code, failure.exit, &failure.message, step)),
        }
    }
}

/// The key of the tests, whose servers read no keyring.
#[cfg(test)]
static TEST_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ7hT0oCVcvLYzWp7bXwT1kJvY5bq0oU3m1xYc0r2D4k";

#[cfg(test)]
#[path = "ws_install_real_test.rs"]
mod ws_install_real_test;

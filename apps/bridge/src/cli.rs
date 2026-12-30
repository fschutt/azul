//! `azul-bridge`'s command line.
//!
//! ```text
//! azul-bridge [--state-dir DIR] [--token-url URL] [--s3-url URL] [--keyring os|file] <command> [options]
//!
//!   init --address ADDR [--account ID] [--alias ADDR]... [--sending FILE]
//!        [--imap-port N] [--smtp-port N] [--dav-port N] [--pim-port N]
//!        The settings (bridge.json) and, the first time, the bridge's password - printed once
//!        (`AZUL_BRIDGE_PASSWORD <password>`), then kept in the secret store.
//!   password   A new password, printed once; the old one stops working.
//!   signup [--name NAME] [--tier TIER] [--recovery-out FILE]
//!        A development drive of the bridge's own (development token servers only), encrypted as
//!        it is made: its recovery code is printed once (`AZUL_BRIDGE_RECOVERY_CODE <code>`), the
//!        keys kept in the secret store. `--recovery-out` makes FILE (readable by you only) before
//!        the drive is made and puts the code into it instead (`AZUL_BRIDGE_RECOVERY_CODE_FILE
//!        <path>`); a file that cannot be written then does not lose the code: it is printed.
//!   join [--out FILE]
//!        Joins an account on Azlin servers. It shows a code and six words (or puts them into FILE),
//!        `azdrive cloud invite --code-file CODE --words WORDS` on a computer of the account answers
//!        with a line, and the bridge reads that line from its standard input.
//!   join --code-file FILE
//!        Joins a drive in a bucket with a code from `azdrive cloud invite` (a token family of the
//!        bridge's own).
//!   sign-out [--closed]
//!        Takes the bridge out of its account on Azlin servers and deletes its keys on this computer.
//!        `--closed`: also when the storage says that the account is closed.
//!   serve [--imap-port N] [--smtp-port N] [--dav-port N] [--pim-port N] [--folder DIR | --memory]
//!         [--calendar-folder DIR] [--idle-poll SECS]
//!        Serves IMAP, SMTP submission, WebDAV and CalDAV / CardDAV on 127.0.0.1 (port 0: any free
//!        one) and prints `AZUL_BRIDGE_READY imap=<port> smtp=<port> dav=<port> pim=<port>`.
//!        `--folder` serves a folder of this computer as the drive, `--memory` an empty drive in
//!        memory (development). The calendars are AzCalendar's files in the drive's `calendar/`,
//!        or in the folder `--calendar-folder` names (AzCalendar's data folder on this computer).
//!   status     What the bridge is set up with (no secret).
//!   autostart enable|disable|status
//!        The login item that starts `serve` at every login ([`crate::autostart`]).
//! ```
//!
//! The state folder: `--state-dir`, else `$AZUL_BRIDGE_HOME`, else `<OS config folder>/azul-bridge`
//! ([`crate::config`]). The token server: a shipped bridge talks to the live one
//! ([`azul_appkit::anchors::TOKEN_SERVER`]) and ignores `--token-url`, `--s3-url`,
//! `$AZLIN_TOKEN_URL` and the shared config's endpoints; only a TEST build (cargo feature
//! `test-hooks`, the E2E stacks) takes the address from them, in that order (azlin-cloud-kit's
//! settings, as the `azdrive cloud` command line resolves it). The secrets
//! (`--keyring`): `os`, the OS keyring (a build with the `os-keyring` feature, the default
//! there), or `file`, the state folder's 0600 file; `init` records the choice in `bridge.json`.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azcloud_kit::{
    account::{AccountFile, DriveRecord, Leaving},
    bridge::{LastLook, LastStart, NewPort, PasswordNote, Server, StartEnd},
    drive::TransportFactory,
    sealing::Keyrings,
    state::{StateLock, ACCOUNT_FILE},
    token::TokenError,
    Account, CloudError, JoinCode, Left, StateDir,
};
use azul_appkit::azlin_config::{Endpoint, EndpointFlags};
use azul_storage::{footprint::Allow, Drive, LocalDrive, ScopedDrive, Transport};

use crate::{
    account::AccountDrive,
    autostart,
    auth::{self, Credentials, FailureGate},
    config::{self, BridgeConfig},
    dav::{self, Dav, SwapRecords},
    imap::{self, Imap},
    limits::Limits,
    memory::MemoryDrive,
    net,
    pim::{self, Names, Pim},
    secrets::{self, KeyringChoice, KeyringStore, PASSWORD_ENTRY},
    sender::{AzMailSubmitter, Which, REPORTS_DIR},
    sent::SentRegistry,
    single::{self, AllSent, Asked, Now, Sent, Waiting},
    smtp::{self, Smtp},
    store::{DriveMailStore, MailStore},
    uids::{UidMaps, UIDS_DIR},
};

/// How often queued mail is tried again.
pub const RETRY_EVERY: Duration = Duration::from_secs(300);

/// What the command line said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    pub command: String,
    pub state_dir: Option<PathBuf>,
    pub token_url: Option<String>,
    pub s3_url: Option<String>,
    pub address: Option<String>,
    pub account: Option<String>,
    pub aliases: Vec<String>,
    pub sending: Option<PathBuf>,
    /// The code of a drive in a bucket. Without it `join` shows a code of its own, for an account on Azlin servers.
    pub code_file: Option<PathBuf>,
    /// Where `join` puts the code and the words that it shows.
    pub out: Option<PathBuf>,
    /// `sign-out` of an account that the storage calls closed: the keys go, also when no server can show who ended it.
    pub closed: bool,
    /// Where `signup` puts the new recovery code (made before the drive is).
    pub recovery_out: Option<PathBuf>,
    pub name: Option<String>,
    pub tier: Option<String>,
    pub imap_port: Option<u16>,
    pub smtp_port: Option<u16>,
    pub dav_port: Option<u16>,
    pub pim_port: Option<u16>,
    pub folder: Option<PathBuf>,
    /// AzCalendar's data folder on this computer, instead of the drive's `calendar/`.
    pub calendar_folder: Option<PathBuf>,
    pub memory: bool,
    /// Seconds between IMAP IDLE's looks at the drive (the default: 30).
    pub idle_poll: Option<u64>,
    /// `os` (the OS keyring; a build with the os-keyring feature) or `file`.
    pub keyring: Option<String>,
    /// The user's word that the secrets file may hold the drive's keys (`--allow-plain-secrets`;
    /// `init` writes it into bridge.json, so the later runs need not repeat it).
    pub allow_plain_secrets: bool,
    /// `--quiet`: the keyring is never asked in a way that shows a dialog (the login item of AzDrive's bridge).
    pub quiet: bool,
    /// What stands before the bridge's arguments when this program is called: `bridge` for AzDrive.
    pub before: Vec<String>,
    /// AzMail's folder and the data folder it is in: the bridge sends as AzMail does for this address. No switch: a window
    /// that sets the bridge up names it.
    pub mail_folder: Option<(PathBuf, PathBuf)>,
    /// `autostart`'s `enable` / `disable` / `status`.
    pub action: Option<String>,
}

/// The usage text.
pub const USAGE: &str = "usage: azul-bridge [--state-dir DIR] [--token-url URL] [--s3-url URL] [--keyring os|file] \
     [--allow-plain-secrets] [--quiet] <init --address ADDR [--account ID] [--alias ADDR]... [--sending FILE] [--imap-port N] \
     [--smtp-port N] [--dav-port N] [--pim-port N] | password | stop | signup [--name NAME] [--tier TIER] \
     [--recovery-out FILE] | \
     join [--out FILE | --code-file FILE] | sign-out [--closed] | autostart enable|disable|status | serve [--imap-port N] [--smtp-port N] [--dav-port N] \
     [--pim-port N] [--folder DIR | --memory] [--calendar-folder DIR] [--idle-poll SECS] | status>";

/// Reads the arguments (without the program's name).
///
/// # Errors
///
/// What was wrong, for the usage message.
pub fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut i = 0;
    let value = |i: &mut usize, flag: &str| -> Result<String, String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("{flag} needs a value"))
    };
    let port = |text: String, flag: &str| -> Result<u16, String> {
        text.parse::<u16>()
            .map_err(|_| format!("{flag} takes a port number (0 to 65535)"))
    };
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--state-dir" => options.state_dir = Some(PathBuf::from(value(&mut i, arg)?)),
            "--token-url" => options.token_url = Some(value(&mut i, arg)?),
            "--s3-url" => options.s3_url = Some(value(&mut i, arg)?),
            "--address" => options.address = Some(value(&mut i, arg)?),
            "--account" => options.account = Some(value(&mut i, arg)?),
            "--alias" => options.aliases.push(value(&mut i, arg)?),
            "--sending" => options.sending = Some(PathBuf::from(value(&mut i, arg)?)),
            "--code-file" => options.code_file = Some(PathBuf::from(value(&mut i, arg)?)),
            "--out" => options.out = Some(PathBuf::from(value(&mut i, arg)?)),
            "--recovery-out" => options.recovery_out = Some(PathBuf::from(value(&mut i, arg)?)),
            "--name" => options.name = Some(value(&mut i, arg)?),
            "--tier" => options.tier = Some(value(&mut i, arg)?),
            "--imap-port" => options.imap_port = Some(port(value(&mut i, arg)?, arg)?),
            "--smtp-port" => options.smtp_port = Some(port(value(&mut i, arg)?, arg)?),
            "--dav-port" => options.dav_port = Some(port(value(&mut i, arg)?, arg)?),
            "--pim-port" => options.pim_port = Some(port(value(&mut i, arg)?, arg)?),
            "--folder" => options.folder = Some(PathBuf::from(value(&mut i, arg)?)),
            "--calendar-folder" => options.calendar_folder = Some(PathBuf::from(value(&mut i, arg)?)),
            "--memory" => options.memory = true,
            "--closed" => options.closed = true,
            // Every drive is encrypted as it is made: there is no plaintext one to ask for.
            "--plaintext" => {
                return Err(String::from(
                    "--plaintext is gone: every drive is encrypted as it is made",
                ))
            }
            "--keyring" => options.keyring = Some(value(&mut i, arg)?),
            "--allow-plain-secrets" => options.allow_plain_secrets = true,
            "--quiet" => options.quiet = true,
            "--idle-poll" => {
                let text = value(&mut i, arg)?;
                let secs = text
                    .parse::<u64>()
                    .ok()
                    .filter(|s| (1..=3600).contains(s))
                    .ok_or_else(|| format!("{arg} takes seconds from 1 to 3600"))?;
                options.idle_poll = Some(secs);
            }
            "-h" | "--help" => return Err(String::from("help")),
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            word if options.command == "autostart" && options.action.is_none() => {
                if !matches!(word, "enable" | "disable" | "status") {
                    return Err(format!("autostart takes enable, disable or status, not {word}"));
                }
                options.action = Some(word.to_string());
            }
            command => {
                if !options.command.is_empty() {
                    return Err(format!("one command at a time ({} and {command})", options.command));
                }
                if !matches!(
                    command,
                    "init" | "password" | "signup" | "join" | "sign-out" | "serve" | "status" | "autostart" | "stop"
                ) {
                    return Err(format!("unknown command {command}"));
                }
                options.command = command.to_string();
            }
        }
        i += 1;
    }
    if options.command.is_empty() {
        return Err(String::from("a command is needed"));
    }
    if options.command == "init" && options.address.is_none() {
        return Err(String::from("init needs --address (the address the mail programs sign in with)"));
    }
    if options.command == "autostart" && options.action.is_none() {
        return Err(String::from("autostart needs enable, disable or status"));
    }
    if options.code_file.is_some() && options.out.is_some() {
        return Err(String::from("--code-file reads a code and --out writes one: not both"));
    }
    if options.memory && options.folder.is_some() {
        return Err(String::from("--folder or --memory, not both"));
    }
    if options.closed && options.command != "sign-out" {
        return Err(String::from("--closed belongs to sign-out"));
    }
    Ok(options)
}

/// Every transport of the run, trusting `roots` ([`root_certs`]).
fn transports(roots: &ureq::tls::RootCerts) -> TransportFactory {
    let roots = roots.clone();
    Arc::new(move || {
        Box::new(crate::transport::UreqTransport::with_root_certs(roots.clone()))
            as Box<dyn Transport>
    })
}

/// The roots every connection of the run trusts, PEM: the shared config's `trust` section
/// (the public roots when it names none).
///
/// # Errors
///
/// A root the section names that cannot be read or does not parse: the run stops rather
/// than trust more than the user asked for.
fn trusted_roots(options: &Options) -> Result<Vec<String>, String> {
    settings(options).trust?.certificates_pem()
}

/// The roots of the service's connections as ureq's root store.
fn root_certs(options: &Options) -> Result<ureq::tls::RootCerts, String> {
    let azlin = azul_storage::trust::azlin_roots(azul_storage::trust::test_build());
    crate::transport::root_certs(&service_roots(azlin, trusted_roots(options)?))
}

/// The roots a connection to the service trusts: those of Azlin's hosts (`azul_storage::roots`), which no setting changes;
/// in a test build, which has none, the ones of the run ([`trusted_roots`]).
pub(crate) fn service_roots(azlin: Option<&[&str]>, named: Vec<String>) -> Vec<String> {
    match azlin {
        Some(pems) => pems.iter().map(|pem| (*pem).to_string()).collect(),
        None => named,
    }
}

/// The settings of this run, as azlin-cloud-kit resolves them.
fn settings(options: &Options) -> azcloud_kit::Settings {
    let flags = azcloud_kit::Flags {
        endpoints: EndpointFlags {
            token: options.token_url.clone(),
            s3: options.s3_url.clone(),
            ..EndpointFlags::default()
        },
        ..azcloud_kit::Flags::default()
    };
    let os = azcloud_kit::OsDirs {
        home: dirs::home_dir(),
        config: dirs::config_dir(),
        data: dirs::data_dir(),
    };
    azcloud_kit::Settings::from_process(&flags, &os)
}

/// The token server and an S3 override, as azlin-cloud-kit's settings resolve them.
fn endpoints(options: &Options) -> (Option<String>, Option<String>) {
    let settings = settings(options);
    (
        settings.token_url().ok().map(str::to_string),
        settings.endpoints.url(Endpoint::S3).map(str::to_string),
    )
}

/// The drive's iroh dialer: azul's iroh endpoint when the bridge links libazul (`os-keyring`,
/// `tray`); none otherwise - HTTPS with the failover, connect-by-IP included.
/// `AZCLOUD_TRANSPORT=https` keeps to HTTPS.
fn iroh_dialer() -> Option<Arc<dyn azcloud_kit::IrohDialer>> {
    let asked = std::env::var("AZCLOUD_TRANSPORT").ok();
    if asked.as_deref().and_then(azcloud_kit::TransportPref::parse)
        == Some(azcloud_kit::TransportPref::Https)
    {
        return None;
    }
    #[cfg(feature = "os-keyring")]
    let dialer: Option<Arc<dyn azcloud_kit::IrohDialer>> = Some(Arc::new(
        |target: &azcloud_kit::IrohTarget, relay: Option<&str>| {
            azul_storage_azul::azul_iroh::dial(&target.id, &target.addrs, relay)
        },
    ));
    #[cfg(not(feature = "os-keyring"))]
    let dialer: Option<Arc<dyn azcloud_kit::IrohDialer>> = None;
    dialer
}

/// The new recovery code to the user, once: into the file `--recovery-out` named (made before the drive
/// was) or, without one - or when it cannot be written, which does not lose the code: it exists
/// nowhere else - as the line `AZUL_BRIDGE_RECOVERY_CODE <code>`.
#[cfg(feature = "encryption")]
fn give_recovery_code(
    code: &azul_storage::crypto::keys::RecoveryCode,
    out: Option<&azcloud_kit::state::OutFile>,
) {
    let text = code.to_text();
    if let Some(file) = out {
        match file.write(format!("{}\n", text.as_str()).as_bytes()) {
            Ok(()) => {
                say(&format!(
                    "AZUL_BRIDGE_RECOVERY_CODE_FILE {}",
                    file.path().display()
                ));
                return;
            }
            Err(e) => say(&format!(
                "AZUL_BRIDGE_RECOVERY_CODE_FILE_FAILED {}: {e}",
                file.path().display()
            )),
        }
    }
    say(&format!("AZUL_BRIDGE_RECOVERY_CODE {}", text.as_str()));
}

fn say(line: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// What every run opens first: the state folder, its device state, the keyring chosen and its
/// secrets (`azul-bridge-tray` opens the same before it starts `serve`).
pub struct Opened {
    pub state: PathBuf,
    pub state_dir: StateDir,
    pub choice: KeyringChoice,
    pub secrets: Arc<dyn KeyringStore>,
}

/// The state folder (`--state-dir`, `$AZUL_BRIDGE_HOME`, the OS config folder) and the secrets:
/// the keyring of the flag, else the one the bridge was set up with, else this build's.
///
/// # Errors
///
/// No state folder, a state folder that cannot be opened, a keyring that is not there.
pub fn open_state(options: &Options) -> Result<Opened, String> {
    let state = state_of(options)?;
    let state_dir = StateDir::open(&state).map_err(|e| e.to_string())?;
    // A settings file that cannot be read is said and does not stop the run (`init` writes it
    // anew): the keyring is the build's and the plain file takes no key until the flag says so.
    let config = match BridgeConfig::load(&state) {
        Ok(config) => config,
        Err(e) => {
            say(&format!("AZUL_BRIDGE_CONFIG_UNREADABLE {e}"));
            None
        }
    };
    let choice = match &options.keyring {
        Some(text) => KeyringChoice::parse(text).ok_or("--keyring takes os or file")?,
        None => config
            .as_ref()
            .and_then(|config| KeyringChoice::parse(&config.keyring))
            .unwrap_or_else(KeyringChoice::default_for_build),
    };
    // The secrets file keeps the drive's keys only when the user said it may (AZ-K7): the flag of
    // this run, or the setting `init --allow-plain-secrets` wrote down.
    let allow = if options.allow_plain_secrets || config.as_ref().is_some_and(|c| c.plain_secrets)
    {
        Allow::PlainSecrets
    } else {
        Allow::Nothing
    };
    let state_dir = state_dir.allowing_plain_secrets(allow);
    let secrets: Arc<dyn KeyringStore> = match choice {
        KeyringChoice::Os if options.quiet => secrets::quiet()?,
        _ => secrets::open(choice, state_dir.secrets())?,
    };
    // With the system's keyring the drive's session in the state folder is sealed with a key that is there.
    let state_dir = match choice {
        KeyringChoice::Os => state_dir.sealed_with(Keyrings { asking: secrets.clone(), quiet: secrets::quiet()? }),
        KeyringChoice::File => state_dir,
    };
    if let Err(e) = state_dir.secrets().seal_what_is_plain() {
        say(&format!("AZUL_BRIDGE_SECRETS_NOT_SEALED {e}"));
    }
    Ok(Opened {
        state,
        state_dir,
        choice,
        secrets,
    })
}

/// Why a command did not do what it was asked.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// Another program listens on a port of the bridge.
    PortTaken { server: Server, port: u16 },
    /// Something else: a sentence, never a secret.
    Said(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::PortTaken { server, port } => {
                write!(f, "another program uses the port {port} ({}) of this computer", name_of(*server))
            }
            Failed::Said(why) => f.write_str(why),
        }
    }
}

impl From<String> for Failed {
    fn from(why: String) -> Failed {
        Failed::Said(why)
    }
}

impl From<&str> for Failed {
    fn from(why: &str) -> Failed {
        Failed::Said(why.to_string())
    }
}

impl From<Failed> for StartEnd {
    fn from(why: Failed) -> StartEnd {
        match why {
            Failed::PortTaken { server, port } => StartEnd::PortTaken { server, port },
            Failed::Said(why) => StartEnd::Failed { why },
        }
    }
}

fn name_of(server: Server) -> &'static str {
    match server {
        Server::Imap => "IMAP",
        Server::Smtp => "SMTP",
        Server::WebDav => "WebDAV",
        Server::CalDav => "CalDAV / CardDAV",
    }
}

/// Runs the command.
///
/// # Errors
///
/// What went wrong.
pub fn run(options: &Options) -> Result<(), Failed> {
    // Its ports before anything else: while they are free another account of this computer can take them.
    if options.command == "serve" {
        return serve(options);
    }
    let Opened {
        state,
        state_dir,
        choice,
        secrets,
    } = open_state(options)?;
    match options.command.as_str() {
        "init" => init(options, &state, &*secrets, choice)?,
        "password" => {
            new_password(&*secrets)?;
            match single::now(&state) {
                Now::Free => {}
                Now::Serves(_) | Now::Starting => {
                    say("The bridge that runs keeps the old password until it is started again.");
                }
            }
        }
        "signup" => {
            let (token_url, _) = endpoints(options);
            let token_url = token_url.ok_or("no token server: pass --token-url or set AZLIN_TOKEN_URL")?;
            let tier = options
                .tier
                .clone()
                .unwrap_or_else(|| azcloud_kit::token::DEFAULT_TIER.to_string());
            let name = options.name.clone().unwrap_or_else(|| String::from("Azlin Bridge"));
            let transports = transports(&root_certs(options)?);
            // Encrypted as it is made: the keys go into the bucket at this run's S3 endpoint,
            // the drive key and the bridge's member key into its secret store. A build without
            // encryption makes no drive (the kit refuses, saying why).
            #[cfg(feature = "encryption")]
            {
                // Before the first call of the token server (X-DELTA-KEYS2-4): a path that cannot
                // be written stops the command while no drive was made.
                let out_file = options
                    .recovery_out
                    .as_deref()
                    .map(|path| {
                        azcloud_kit::state::OutFile::prepare(path)
                            .map_err(|e| format!("{}: {e}", path.display()))
                    })
                    .transpose()?;
                let s3_url = endpoints(options).1;
                let keys = azcloud_kit::encryption::NewKeys {
                    keyring: &*secrets,
                    s3_endpoint: s3_url.as_deref(),
                    kdf: azul_storage::crypto::keys::RecoveryKdf::fresh()
                        .map_err(|e| e.to_string())?,
                };
                let (account, code) =
                    Account::signup(&state_dir, &token_url, transports, &tier, &name, keys)
                        .map_err(|e| e.to_string())?;
                say(&format!("AZUL_BRIDGE_DRIVE {}", account.record().id));
                give_recovery_code(&code, out_file.as_ref());
            }
            #[cfg(not(feature = "encryption"))]
            {
                let account = Account::signup(&state_dir, &token_url, transports, &tier, &name)
                    .map_err(|e| e.to_string())?;
                say(&format!("AZUL_BRIDGE_DRIVE {}", account.record().id));
            }
        }
        "join" if options.code_file.is_none() => join_account(options, &state, &state_dir, &secrets)?,
        "join" => {
            let (token_url, _) = endpoints(options);
            let token_url = token_url.ok_or("no token server: pass --token-url or set AZLIN_TOKEN_URL")?;
            let path = options.code_file.clone().unwrap_or_default();
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let code = JoinCode::decode(text.trim()).map_err(|e| e.to_string())?;
            let _lock = lock_drives(&state_dir)?;
            join(options, &state_dir, &*secrets, &token_url, &code)?;
        }
        "sign-out" => sign_out(options, &state, &state_dir, &secrets)?,
        "autostart" => autostart(options, &state)?,
        "stop" => single::stop(&state)?,
        "status" => {
            let config = BridgeConfig::load(&state).map_err(|e| e.to_string())?;
            match config {
                Some(config) => say(&format!(
                    "address={} account={} imap={} smtp={} dav={} pim={} state={}",
                    config.address,
                    config.account,
                    config.imap_port,
                    config.smtp_port,
                    config.dav_port,
                    config.pim_port,
                    state.display()
                )),
                None => say("not set up: azul-bridge init --address <your address>"),
            }
            let has_password = secrets.get(PASSWORD_ENTRY).map_err(|e| e.to_string())?.is_some();
            say(&format!("password={}", if has_password { "set" } else { "none" }));
            match single::now(&state) {
                Now::Serves(running) => say(&format!(
                    "running=process {} imap={} smtp={} dav={} pim={}",
                    running.pid, running.imap, running.smtp, running.dav, running.pim
                )),
                Now::Starting => say("running=starting"),
                Now::Free => say("running=no"),
            }
            match LastLook::at(&state) {
                LastLook::Never => {}
                LastLook::Was(last) => say(&format!("last-start={last:?}")),
                LastLook::NotReadable(why) => say(&format!("last-start=not readable: {why}")),
            }
        }
        other => return Err(format!("unknown command {other}").into()),
    }
    Ok(())
}

/// `autostart enable|disable|status`: the login item of this system ([`crate::autostart`]).
fn autostart(options: &Options, state: &Path) -> Result<(), String> {
    let action = options.action.as_deref().unwrap_or("status");
    let system = autostart::System::current().ok_or("this system has no login items the bridge knows")?;
    let home = dirs::home_dir().ok_or("no home folder")?;
    let config = dirs::config_dir().ok_or("no config folder")?;
    match action {
        "enable" => {
            let program = autostart::Program::this(&options.before, options.quiet)?;
            let path = autostart::enable(system, &home, &config, &program, state)
                .map_err(|e| e.to_string())?;
            say(&format!("AZUL_BRIDGE_AUTOSTART on {}", path.display()));
            say("The bridge starts at the next login (azul-bridge serve starts it now).");
        }
        "disable" => {
            let removed = autostart::disable(system, &home, &config).map_err(|e| e.to_string())?;
            say(if removed { "AZUL_BRIDGE_AUTOSTART off" } else { "AZUL_BRIDGE_AUTOSTART off (it was not on)" });
        }
        _ => say(if autostart::is_enabled(system, &home, &config) {
            "AZUL_BRIDGE_AUTOSTART on"
        } else {
            "AZUL_BRIDGE_AUTOSTART off"
        }),
    }
    Ok(())
}

fn print_password(password: &str, config: Option<&BridgeConfig>) {
    say(&format!("AZUL_BRIDGE_PASSWORD {password}"));
    say("The bridge's password is shown this once. Mail programs and file managers sign in with it:");
    if let Some(config) = config {
        say(&format!(
            "  IMAP 127.0.0.1 port {}, SMTP 127.0.0.1 port {}, no SSL / TLS, user {}",
            config.imap_port, config.smtp_port, config.address
        ));
        say(&format!(
            "  WebDAV http://127.0.0.1:{}/ (Finder: Go > Connect to Server), user {}",
            config.dav_port, config.address
        ));
        say(&format!(
            "  CalDAV / CardDAV http://127.0.0.1:{}/ (a calendar or contacts account), user {}",
            config.pim_port, config.address
        ));
    }
    say("A new one: azul-bridge password");
}

fn init(
    options: &Options,
    state: &Path,
    secrets: &dyn KeyringStore,
    keyring: KeyringChoice,
) -> Result<(), String> {
    match configure(options, state, secrets, keyring)? {
        (Some(password), config) => print_password(&password, Some(&config)),
        (None, _) => say("The bridge has a password already (azul-bridge password makes a new one)."),
    }
    say(&format!("AZUL_BRIDGE_CONFIG {}", state.join(config::CONFIG_FILE).display()));
    Ok(())
}

/// Brings the bridge into an account on Azlin servers. From its next start on it serves the drive of that account, also when it was a device
/// of a drive in a bucket before.
#[cfg(feature = "encryption")]
fn join_account(
    options: &Options,
    state: &Path,
    state_dir: &StateDir,
    secrets: &Arc<dyn KeyringStore>,
) -> Result<(), String> {
    use azmail_core::space_account::Came;

    let came = crate::space::join(state_dir, secrets, |shown| {
        crate::space::ask(shown, options.out.as_deref(), std::io::stdin().lock())
    })
    .map_err(|why| why.to_string())?;
    let joined = match came {
        Came::In(joined) => joined,
        Came::Waits { until } => {
            let until = until.map(|until| azul_storage::time::iso8601(until.as_secs()));
            say(&format!("AZUL_BRIDGE_ACCOUNT waits_until={}", until.as_deref().unwrap_or("unknown")));
            say("The bridge is let in, and it counts from then on. The next join or serve after that goes on by itself.");
            return Ok(());
        }
    };
    say(&format!("AZUL_BRIDGE_ACCOUNT {} device={}", joined.account, joined.device));
    match single::now(state) {
        Now::Free => {}
        Now::Serves(_) | Now::Starting => {
            say("The bridge that runs goes on with what it served before, until it is started again.");
        }
    }
    Ok(())
}

/// The drive of such an account is always encrypted, and this build cannot open one.
#[cfg(not(feature = "encryption"))]
fn join_account(_: &Options, _: &Path, _: &StateDir, _: &Arc<dyn KeyringStore>) -> Result<(), String> {
    Err(String::from("this build of the bridge has no encryption, so it cannot join an account on Azlin servers"))
}

/// Takes the bridge out of its account on Azlin servers. Example: Anna sells the computer that the bridge ran on.
#[cfg(feature = "encryption")]
fn sign_out(options: &Options, state: &Path, state_dir: &StateDir, secrets: &Arc<dyn KeyringStore>) -> Result<(), String> {
    use azcloud_kit::devices::IfClosed;
    use azmail_core::space_account::Left;
    // One that serves has the folder of the account open, and none may start until this is over.
    let _alone = single::claim(state)?;
    let if_closed = if options.closed { IfClosed::RemoveAnyway } else { IfClosed::Ask };
    match crate::space::leave(state_dir, secrets, if_closed).map_err(|why| why.to_string())? {
        Left::Nothing => {
            say("AZUL_BRIDGE_ACCOUNT none");
            say("The bridge is in no account on Azlin servers, and this computer has no key of one.");
            Ok(())
        }
        Left::StillSends { uploads } => Err(format!(
            "{uploads} files of the bridge are not in the storage yet. Nothing was done. Start the bridge, so that it sends them, and try it again"
        )),
        Left::AccountClosed => Err(String::from(
            "the storage says that this account is closed. Nothing was done. With --closed as well the account is removed from this computer. If it \
             opens again, another computer has to let the bridge in anew",
        )),
    }
}

/// This build joins no such account.
#[cfg(not(feature = "encryption"))]
fn sign_out(_: &Options, _: &Path, _: &StateDir, _: &Arc<dyn KeyringStore>) -> Result<(), String> {
    Err(String::from("this build of the bridge has no encryption, so it is in no account on Azlin servers"))
}

/// Spends the join code `code`: the bridge is a device of its drive from now on.
fn join(
    options: &Options,
    state_dir: &StateDir,
    secrets: &dyn KeyringStore,
    token_url: &str,
    code: &JoinCode,
) -> Result<(), String> {
    let transports = transports(&root_certs(options)?);
    // Before the code is spent: a secret store that keeps no key refuses the code's key
    // afterwards (X-DELTA-AZDRIVE-KEYS-25).
    #[cfg(feature = "encryption")]
    Account::check_join_key_can_be_kept(code, secrets).map_err(|e| e.to_string())?;
    #[cfg(not(feature = "encryption"))]
    let _ = secrets;
    let account = Account::join(state_dir, token_url, transports, code).map_err(|e| e.to_string())?;
    say(&format!("AZUL_BRIDGE_DRIVE {}", account.record().id));
    // An encrypted drive's key rides in the code (sealed to a one-time key): the bridge
    // keeps it in its keyring and enrols itself, as every other device does.
    #[cfg(feature = "encryption")]
    if let Some(adopted) = account.adopt_join_key_reporting(code, secrets).map_err(|e| e.to_string())? {
        say("AZUL_BRIDGE_DRIVE_KEY kept");
        // The bridge has the key; a join code whose key file could not be deleted from
        // the drive still opens the drive key, and that is said (X-AR5b-9).
        if let Some(why) = &adopted.invite_left {
            say(&format!(
                "AZUL_BRIDGE_DRIVE_INVITE_LEFT the join code's key could not be deleted \
                 from the drive ({why}): the code still opens the drive key until the \
                 keys are replaced"
            ));
        }
    }
    Ok(())
}

/// Whether the bridge is a device of a drive, and serves that one.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    /// It is, and has the drive's key.
    Serves,
    /// It is none: it never was, or the token server takes it no more.
    No,
    /// It is a device of this other drive.
    OfAnother(String),
    /// It is, and has no key.
    WithoutKey,
    /// Nobody could be asked: the sentence.
    NotKnown(String),
}

/// What the bridge is to `drive`. The token server and the drive are asked: a device that was taken out, or has no key, is
/// none, whatever its own folder says.
pub fn device_of(options: &Options, drive: &str) -> Device {
    device_at(options, drive, endpoints(options).0)
}

/// [`device_of`], asked at `token_url`. The bridge that people install asks Azlin's server, whatever its options say, so a
/// test names its own server here and does not send its tokens over the network.
fn device_at(options: &Options, drive: &str, token_url: Option<String>) -> Device {
    match ask_device(options, drive, token_url) {
        Ok(device) => device,
        Err(why) => Device::NotKnown(why),
    }
}

fn ask_device(options: &Options, drive: &str, token_url: Option<String>) -> Result<Device, String> {
    let Opened { state_dir, secrets, .. } = open_state(options)?;
    let file = AccountFile::load(&state_dir.account_file()).map_err(|e| e.to_string())?;
    match file.get(None) {
        None => return Ok(Device::No),
        Some(record) if record.id != drive => return Ok(Device::OfAnother(record.id.clone())),
        Some(_) => {}
    }
    let token_url = token_url.ok_or("no token server")?;
    let transports = transports(&root_certs(options)?);
    let mut account = Account::open(&state_dir, &token_url, transports, Some(drive)).map_err(|e| e.to_string())?;
    match account.refresh() {
        Ok(()) => {}
        Err(e) if e.is_sign_in() => return Ok(Device::No),
        Err(e) => return Err(e.to_string()),
    }
    #[cfg(feature = "encryption")]
    {
        let key = account.unlock_key(&*secrets).map_err(|e| e.to_string())?;
        Ok(if key.is_some() { Device::Serves } else { Device::WithoutKey })
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = secrets;
        Ok(Device::Serves)
    }
}

/// What the device that the bridge belongs to did about the bridge's membership.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEnd {
    /// The token server has ended it.
    Ended,
    /// The device was not asked.
    NotAsked,
    /// The device was asked, and the membership goes on: why.
    Failed(String),
}

/// Ends the membership of the bridge from the device it belongs to, for a bridge whose own session does not do it.
pub type ByDevice<'a> = &'a dyn Fn(&DriveRecord) -> DeviceEnd;

/// What came of taking the bridge off a drive.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// It was no device of the drive.
    NotThere,
    /// The token server has ended its access.
    Ended,
    /// It serves the drive no more, and the token server has not ended its access yet: why. It is tried again
    /// ([`leave_again`]).
    Pending(String),
    /// Everything is as before: this mail waits, and nobody has said what is to become of it.
    MailWaits(Waiting),
}

/// The drives that the bridge leaves and that have not let it go, each with what the last try said.
///
/// # Errors
///
/// The bridge's list of drives cannot be read.
pub fn leaving(options: &Options) -> Result<Vec<DriveRecord>, String> {
    let file = AccountFile::load(&state_of(options)?.join(ACCOUNT_FILE)).map_err(|e| e.to_string())?;
    Ok(file.drives.into_iter().filter(|record| record.leaving.is_some()).collect())
}

/// Takes the bridge off `drive`: it ends, no login starts it, and its own membership ends. `with` is what becomes of mail that
/// waits in a bridge that is on; one that is off keeps it for its next start.
///
/// # Errors
///
/// The bridge does not end, or its folder cannot be read or written. It may still serve the drive.
pub fn leave(options: &Options, drive: &str, with: OffWith, by_device: ByDevice<'_>) -> Result<Leave, String> {
    let state = state_of(options)?;
    let load = || AccountFile::load(&state.join(ACCOUNT_FILE)).map_err(|e| e.to_string());
    // Before the lock: a bridge that was never set up gets no folder.
    if !load()?.drives.iter().any(|record| record.id == drive) {
        return Ok(Leave::NotThere);
    }
    let _lock = lock_drives(&StateDir::open(&state).map_err(|e| e.to_string())?)?;
    let file = load()?;
    let Some(record) = file.drives.iter().find(|record| record.id == drive) else {
        return Ok(Leave::NotThere);
    };
    if file.get(None).is_some_and(|served| served.id == record.id) {
        let on = single::now(&state) != Now::Free || at_login();
        match turn_off(options, if on { with } else { OffWith::MailKept })? {
            Off::Off | Off::OffWithMail(_) => {}
            Off::MailWaits(left) | Off::NotSent(left) => return Ok(Leave::MailWaits(left)),
            Off::StillSending => return Err(String::from("the bridge is still sending")),
        }
    }
    let state_dir = StateDir::open(&state).map_err(|e| e.to_string())?;
    if record.leaving.is_none() {
        Account::mark_leaving(&state_dir, drive, Leaving::NotAsked).map_err(|e| e.to_string())?;
    }
    end_membership(options, record, by_device)
}

/// How long one that joins or leaves a drive waits for another one. When that takes longer (a token server that does not answer),
/// it ends with an error, and nothing has changed.
const DRIVES_LOCK_WAIT: Duration = Duration::from_secs(120);

/// One at a time joins or leaves a drive: the membership that ends is never the one that was just made.
fn lock_drives(state: &StateDir) -> Result<StateLock, String> {
    state.lock("drives", DRIVES_LOCK_WAIT).map_err(|e| e.to_string())
}

/// Asks again for every drive that has not let the bridge go ([`leaving`]).
///
/// # Errors
///
/// The bridge's folder cannot be read or written.
pub fn leave_again(options: &Options, by_device: ByDevice<'_>) -> Result<(), String> {
    if leaving(options)?.is_empty() {
        return Ok(());
    }
    let _lock = lock_drives(&StateDir::open(&state_of(options)?).map_err(|e| e.to_string())?)?;
    // Read under the lock: a drive that the bridge was set up for again meanwhile is not left.
    for record in leaving(options)? {
        // The page reads what is left ([`leaving`]).
        match end_membership(options, &record, by_device)? {
            Leave::NotThere | Leave::Ended | Leave::Pending(_) | Leave::MailWaits(_) => {}
        }
    }
    Ok(())
}

/// The bridge's membership of a drive that is marked as left ends: with its own session, else with its device's.
fn end_membership(options: &Options, record: &DriveRecord, by_device: ByDevice<'_>) -> Result<Leave, String> {
    let state = state_of(options)?;
    let own = || -> Result<Left, CloudError> {
        let sentence = |why: String| CloudError::failed(why);
        let Opened { state_dir, .. } = open_state(options).map_err(sentence)?;
        let transports = transports(&root_certs(options).map_err(sentence)?);
        // The token server that made the session, not the one of today's settings: another one knows nothing of it.
        Account::open(&state_dir, &record.token_url, transports, Some(&record.id))?.leave()
    };
    let state_dir = StateDir::open(&state).map_err(|e| e.to_string())?;
    let why = match own() {
        Ok(Left::Now | Left::Before) => {
            forget_files(&state, &record.id);
            return Ok(Leave::Ended);
        }
        // Without a network the device gets no answer either.
        Err(e) if matches!(e.root(), CloudError::Token(TokenError::Connect(_))) => e.to_string(),
        Err(e) => match by_device(record) {
            DeviceEnd::Ended => {
                Account::forget(&state_dir, &record.id).map_err(|e| e.to_string())?;
                forget_files(&state, &record.id);
                return Ok(Leave::Ended);
            }
            DeviceEnd::NotAsked => e.to_string(),
            DeviceEnd::Failed(also) => format!("{e}; {also}"),
        },
    };
    Account::mark_leaving(&state_dir, &record.id, Leaving::NotEnded(why.clone())).map_err(|e| e.to_string())?;
    Ok(Leave::Pending(why))
}

/// The bridge's own copies of a drive that it left: the index, and the records of replacing copies and moves.
fn forget_files(state: &Path, drive: &str) {
    #[cfg(feature = "encryption")]
    let index = azul_storage::meta::MetaIndexProvider::drive_cache_dir_in(Some(&state.join(config::INDEX_CACHE_DIR)), drive);
    #[cfg(not(feature = "encryption"))]
    let index = None;
    for folder in index.into_iter().chain([SwapRecords::folder_of(state, &swaps_label(drive))]) {
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => say(&format!("AZUL_BRIDGE_COPY_LEFT {}: {e}", folder.display())),
        }
    }
}

/// Sets the bridge up for a window: a device of the drive of `code` (none: it is one already, [`device_of`]), the settings
/// and the password, the login item, and it serves. The password is not said: the window reads it from the keyring when the
/// person copies it. A drive that it served before is left: what that came to is in [`leaving`].
///
/// # Errors
///
/// The step that failed, as a sentence. What was done before it stays, and a next run goes on from it.
pub fn set_up(options: &Options, code: Option<&JoinCode>, by_device: ByDevice<'_>) -> Result<(), String> {
    set_up_at(options, code, by_device, endpoints(options).0)
}

/// [`set_up`], with the code spent at `token_url` ([`device_at`] says why a test names it).
fn set_up_at(options: &Options, code: Option<&JoinCode>, by_device: ByDevice<'_>, token_url: Option<String>) -> Result<(), String> {
    let Opened { state, state_dir, choice, secrets } = open_state(options)?;
    let _lock = lock_drives(&state_dir)?;
    let token_url = token_url.ok_or("no token server")?;
    let load = || AccountFile::load(&state_dir.account_file()).map_err(|e| e.to_string());
    let drive_before = load()?.get(None).map(|record| record.id.clone());
    // One that serves ends first: it has the settings of before, writes into the folder of the account of before, and
    // would open the drive of the code with them.
    let served = single::now(&state) != Now::Free;
    single::stop(&state)?;
    let ready = || -> Result<(), String> {
        if let Some(code) = code {
            join(options, &state_dir, &*secrets, &token_url, code)?;
        }
        // The settings last: they are what says that the bridge is set up.
        configure(options, &state, &*secrets, choice).map(|_| ())
    };
    if let Err(why) = ready() {
        let back = || -> Result<(), String> {
            if let Some(drive) = &drive_before {
                Account::go_back_to(&state_dir, drive).map_err(|e| e.to_string())?;
            }
            if served { turn_on(options) } else { Ok(()) }
        };
        return Err(match back() {
            Ok(()) => why,
            Err(also) => format!("{why}; the bridge of before did not start again: {also}"),
        });
    }
    let file = load()?;
    let served = file.get(None).map(|record| record.id.clone());
    let left: Vec<&DriveRecord> = file.drives.iter().filter(|record| Some(&record.id) != served.as_ref()).collect();
    // Before the start: when that fails, the page still says that the bridge has access to the drive of before.
    for record in left.iter().filter(|record| record.leaving.is_none()) {
        Account::mark_leaving(&state_dir, &record.id, Leaving::NotAsked).map_err(|e| e.to_string())?;
    }
    turn_on(options)?;
    for record in left {
        // The page reads what is left ([`leaving`]).
        match end_membership(options, record, by_device)? {
            Leave::NotThere | Leave::Ended | Leave::Pending(_) | Leave::MailWaits(_) => {}
        }
    }
    Ok(())
}

/// A new password; a bridge that serves is started again with it. It is not said.
///
/// # Errors
///
/// The keyring's refusal, or the bridge does not start again.
pub fn renew_password(options: &Options) -> Result<(), String> {
    let Opened { state, secrets, .. } = open_state(options)?;
    secrets.set(PASSWORD_ENTRY, &auth::new_password()?).map_err(|e| e.to_string())?;
    match single::now(&state) {
        Now::Free => Ok(()),
        Now::Serves(_) | Now::Starting => {
            single::stop(&state)?;
            turn_on(options)
        }
    }
}

fn login_places() -> Option<(autostart::System, PathBuf, PathBuf)> {
    Some((autostart::System::current()?, dirs::home_dir()?, dirs::config_dir()?))
}

/// Whether a login starts the bridge.
#[must_use]
pub fn at_login() -> bool {
    login_places().is_some_and(|(system, home, config)| autostart::is_enabled(system, &home, &config))
}

/// Brings the login item in step with where this program is now ([`autostart::refresh`]). Asks no keyring.
pub fn follow_program(options: &Options) {
    let (Some((system, home, config)), Ok(state)) = (login_places(), state_of(options)) else { return };
    let done = autostart::Program::this(&options.before, true)
        .and_then(|program| autostart::refresh(system, &home, &config, &program, &state).map_err(|e| e.to_string()));
    if let Err(why) = done {
        eprintln!("azul-bridge: the login item was not brought up to date: {why}");
    }
}

/// The bridge serves from now on and at every login.
///
/// # Errors
///
/// The login item or the start failed.
pub fn turn_on(options: &Options) -> Result<(), String> {
    let state = state_of(options)?;
    let item = Options { action: Some(String::from("enable")), quiet: true, ..options.clone() };
    autostart(&item, &state)?;
    match single::now(&state) {
        Now::Serves(_) => return Ok(()),
        Now::Free => {}
        // One that a login started waits for something: this start may ask the person.
        Now::Starting => single::stop(&state)?,
    }
    let program = autostart::Program::this(&options.before, false)?;
    single::start(&program, &state)
}

/// How the bridge is to be turned off when mail waits to be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffWith {
    /// Only when none waits: else the person is asked ([`Off::MailWaits`]).
    NoMail,
    /// The mail is sent first.
    MailSent,
    /// The mail stays and goes out after the next start.
    MailKept,
}

/// What came of turning it off.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Off {
    Off,
    /// Off, and this mail waits for the next start.
    OffWithMail(Waiting),
    /// Still on: this mail waits, and nobody has said what is to become of it.
    MailWaits(Waiting),
    /// Still on: this mail could not be sent.
    NotSent(Waiting),
    /// Still on: it is sending.
    StillSending,
}

/// The mail of the bridge that waits to be sent. An entry that cannot be read counts: nobody knows that it went out. So does all the mail
/// in the folder when the settings cannot be read, which say whose it is: the bridge can be turned off and removed all the same.
///
/// # Errors
///
/// The folder of the mail cannot be read.
pub fn waiting(options: &Options) -> Result<Waiting, String> {
    let state = state_of(options)?;
    let accounts = match BridgeConfig::load(&state) {
        Ok(Some(config)) => vec![config.account],
        Ok(None) => Vec::new(),
        Err(_) => accounts_in_spool(&state)?,
    };
    let mut all = Waiting::default();
    for account in accounts {
        let left = waiting_of(&state, &account)?;
        all.mails += left.mails;
        if all.why.is_empty() {
            all.why = left.why;
        }
    }
    Ok(all)
}

/// Every account that has a folder in the spool.
fn accounts_in_spool(state: &Path) -> Result<Vec<String>, String> {
    let entries = entries_of(&state.join(config::SPOOL_DIR))?;
    Ok(entries.iter().filter(|entry| entry.is_dir()).filter_map(|entry| Some(entry.file_name()?.to_str()?.to_string())).collect())
}

/// What is in `folder`; nothing when it is not there.
fn entries_of(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
    match std::fs::read_dir(folder) {
        Ok(entries) => entries.map(|entry| entry.map(|entry| entry.path()).map_err(failed)).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(failed(e)),
    }
}

fn waiting_of(state: &Path, account: &str) -> Result<Waiting, String> {
    use azmail_core::send::{outbox_dir, outbox_entries, OutboxState, RecipientProgress};
    let spool = azmail_core::store::DriveFolder::outside(state.join(config::SPOOL_DIR));
    let count = |folder: &Path, kind: &str| -> Result<usize, String> {
        Ok(entries_of(folder)?.iter().filter(|file| file.extension().is_some_and(|ext| ext == kind)).count())
    };
    let mut mails = count(&outbox_dir(&spool, account).path(), "json")?;
    let mut why = String::new();
    for entry in outbox_entries(&spool, account) {
        match entry.state {
            // Nobody waits for it any more: the report about it is in the Inbox, or counted below.
            OutboxState::Failed => mails = mails.saturating_sub(1),
            OutboxState::Queued => {
                let pending = entry.recipients.iter().filter(|r| r.state == RecipientProgress::Pending);
                if let Some(said) = pending.map(|r| r.reason.trim()).find(|reason| !reason.is_empty()) {
                    why = said.to_string();
                }
            }
        }
    }
    // The report that a mail was refused waits for the drive: nobody has heard of it yet.
    mails += count(&azmail_core::account::account_dir(&spool, account).child(REPORTS_DIR).path(), "eml")?;
    Ok(Waiting { mails, why })
}

/// The bridge ends, and no login starts it: as `with` says when mail waits.
///
/// # Errors
///
/// The mail cannot be counted, the login item cannot be removed, or the bridge does not end.
pub fn turn_off(options: &Options, with: OffWith) -> Result<Off, String> {
    let state = state_of(options)?;
    let left = waiting(options)?;
    match with {
        OffWith::NoMail if left.mails > 0 => return Ok(Off::MailWaits(left)),
        OffWith::MailSent if left.mails > 0 => {
            // Only one that serves can send.
            turn_on(options)?;
            match single::send_then_stop(&state)? {
                Sent::AllAndStopped => {}
                Sent::Left(left) => return Ok(Off::NotSent(left)),
                Sent::StillSending => return Ok(Off::StillSending),
            }
        }
        OffWith::NoMail | OffWith::MailSent | OffWith::MailKept => {}
    }
    end(options, &state)?;
    // Counted when nothing takes mail any more: one may have come in the meantime.
    let left = waiting(options)?;
    Ok(if left.mails == 0 { Off::Off } else { Off::OffWithMail(left) })
}

/// "Send first, then off" taken back ([`Off::StillSending`]): the bridge stays on.
///
/// # Errors
///
/// It cannot be told.
pub fn stay_on(options: &Options) -> Result<(), String> {
    single::go_on(&state_of(options)?)
}

/// The bridge ends, and no login starts it.
fn end(options: &Options, state: &Path) -> Result<(), String> {
    single::stop(state)?;
    autostart(&Options { action: Some(String::from("disable")), ..options.clone() }, state)?;
    // macOS keeps a job it loaded at the login until it is told, and would start it again after a crash.
    #[cfg(target_os = "macos")]
    {
        use azlin_run_program::{Env, Program, Run, Time, SYSTEM};
        let launchctl = |word: &str| {
            let limit = Time::AtMost(std::time::Duration::from_secs(20));
            Run::new(Program::file("/bin/launchctl"), [word, autostart::LABEL], Env::ours(&[SYSTEM]), limit).run().map(|ran| ran.end).map_err(|e| e.to_string())
        };
        let loaded = || launchctl("list").and_then(autostart::loaded);
        // `remove` ends a job a moment after it returned.
        if loaded()? == autostart::Loaded::Yes {
            launchctl("remove")?;
            if !single::until(|| loaded() == Ok(autostart::Loaded::No)) {
                return Err(String::from("macOS keeps the login item until the next login"));
            }
        }
    }
    Ok(())
}

fn state_of(options: &Options) -> Result<PathBuf, String> {
    config::state_dir(options.state_dir.clone(), std::env::var(config::HOME_VAR).ok(), dirs::config_dir())
        .ok_or_else(|| String::from("no state folder: pass --state-dir or set AZUL_BRIDGE_HOME"))
}

/// The whole program: reads `args`, runs, and answers the exit code. `before`: what stands before them on the command
/// line (`bridge` for AzDrive).
#[must_use]
pub fn main_of(args: &[String], before: &[String]) -> i32 {
    // Every request to the Azlin services says which app and contract sent it.
    if let Some(hello) = azcloud_kit::hello::of_app("azul-bridge", env!("CARGO_PKG_VERSION")) {
        azcloud_kit::hello::announce(hello);
    }
    let options = match parse_args(args) {
        Ok(options) => Options { before: before.to_vec(), ..options },
        Err(why) => {
            if why != "help" {
                eprintln!("azul-bridge: {why}");
            }
            eprintln!("{USAGE}");
            return if why == "help" { 0 } else { 3 };
        }
    };
    // As a part of another program it serves and says how it is; what makes or shows a secret is that program's window.
    if !before.is_empty() && !matches!(options.command.as_str(), "serve" | "status" | "stop" | "autostart") {
        eprintln!("azul-bridge: \"{}\" is done in the window: Options > Drives", options.command);
        return 3;
    }
    match run(&options) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("azul-bridge: {why}");
            match why {
                Failed::PortTaken { .. } => PORT_TAKEN,
                // 0 at a login: what is wrong is the same in ten seconds, when macOS would start it again. A crash is
                // another matter.
                Failed::Said(_) => i32::from(!options.quiet),
            }
        }
    }
}

/// The exit code when another program has a port of the bridge.
const PORT_TAKEN: i32 = 4;

/// Lets the bridge send as AzMail does for this address, when AzMail has an account of it: the same way out, and its keys
/// under the account's name.
fn send_as_azmail(config: &mut BridgeConfig, root: &azmail_core::store::DriveFolder) {
    let (accounts, _) = azmail_core::account::load_all(root);
    let Some(account) = accounts.iter().find(|a| a.email.trim().eq_ignore_ascii_case(&config.address)) else { return };
    let file = azmail_core::account::account_dir(root, &account.id).path().join(azmail_core::send::SETTINGS_FILE);
    if file.is_file() {
        config.account.clone_from(&account.id);
        config.sending_file = Some(file);
    }
}

/// The mail that waits in the spool goes along when the account gets another name: under the old one nobody sends it.
fn take_along(state: &Path, old: &str, new: &str) -> std::io::Result<()> {
    let spool = azmail_core::store::DriveFolder::outside(state.join(config::SPOOL_DIR));
    let folder = |id: &str| azmail_core::account::account_dir(&spool, id).path();
    let (from, to) = (folder(old), folder(new));
    if old == new || old.is_empty() || !from.is_dir() {
        return Ok(());
    }
    if !to.exists() {
        return std::fs::rename(from, to);
    }
    for part in [azmail_core::send::OUTBOX_DIR, REPORTS_DIR] {
        let (from, to) = (from.join(part), to.join(part));
        if !from.is_dir() {
            continue;
        }
        std::fs::create_dir_all(&to)?;
        let mut files: Vec<PathBuf> = std::fs::read_dir(&from)?.map(|entry| entry.map(|e| e.path())).collect::<Result<_, _>>()?;
        // the message before the line that names it
        files.sort_by_key(|file| file.extension().is_some_and(|ext| ext == "json"));
        for file in files {
            if let Some(name) = file.file_name() {
                std::fs::rename(&file, to.join(name))?;
            }
        }
    }
    Ok(())
}

/// The settings before could not be read: they stay beside the new ones. Whose mail waits stood in them, so all of it goes along to
/// `account`.
fn put_unreadable_aside(state: &Path, account: &str) -> Result<(), String> {
    for other in accounts_in_spool(state)? {
        take_along(state, &other, account).map_err(|e| format!("the mail that waits: {e}"))?;
    }
    let file = state.join(config::CONFIG_FILE);
    std::fs::rename(&file, file.with_extension("json.unreadable")).map_err(|e| format!("{}: {e}", file.display()))
}

/// The first free port from `port` on: Proton's bridge has the same first ones, and so has the bridge of another person of
/// this computer.
fn free_port(port: u16, taken: &[u16]) -> u16 {
    (port..port.saturating_add(200))
        .find(|port| !taken.contains(port) && net::bind_loopback(*port).is_ok())
        .unwrap_or(port)
}

/// Every port that another program has is changed for the next free one, the others stay. Answers what changed.
fn free_ports(config: &mut BridgeConfig) -> Vec<NewPort> {
    let ports = [&mut config.imap_port, &mut config.smtp_port, &mut config.dav_port, &mut config.pim_port];
    let mut taken: Vec<u16> =
        ports.iter().map(|port| **port).filter(|port| net::bind_loopback(*port).is_ok()).collect();
    let mut changed = Vec::new();
    for (port, server) in ports.into_iter().zip(SERVERS) {
        if !taken.contains(port) {
            let before = std::mem::replace(port, free_port(*port, &taken));
            taken.push(*port);
            changed.push(NewPort { server, before, now: *port });
        }
    }
    changed
}

fn port_of(config: &BridgeConfig, server: Server) -> u16 {
    match server {
        Server::Imap => config.imap_port,
        Server::Smtp => config.smtp_port,
        Server::WebDav => config.dav_port,
        Server::CalDav => config.pim_port,
    }
}

/// Writes the settings of this run and makes the password when there is none; answers the new password. Settings that cannot be read do
/// not stop it: setting the bridge up again is the way out of them.
fn configure(
    options: &Options,
    state: &Path,
    secrets: &dyn KeyringStore,
    keyring: KeyringChoice,
) -> Result<(Option<String>, BridgeConfig), String> {
    let address = options.address.clone().unwrap_or_default();
    if !address.contains('@') {
        return Err(format!("{address} is not an address"));
    }
    let before = BridgeConfig::load(state);
    let mut config = match &before {
        Ok(Some(config)) => config.clone(),
        Ok(None) | Err(_) => BridgeConfig::new(&address),
    };
    // One that runs holds its ports itself.
    let mut changed = if single::now(state) == Now::Free { free_ports(&mut config) } else { Vec::new() };
    // `init` again (a new port) keeps the account it was set up with: the mails waiting in the
    // spool are that account's, and under another name nobody sends them.
    let same_address = config.address.eq_ignore_ascii_case(address.trim());
    let account_before = config.account.clone();
    if !same_address {
        // how the other address sends
        config.sending_file = None;
    }
    config.address = address.trim().to_string();
    config.account = match &options.account {
        Some(account) => account.clone(),
        None if same_address => config.account,
        None => config.address.clone(),
    };
    if !options.aliases.is_empty() {
        config.aliases = options.aliases.clone();
    }
    if let Some(sending) = &options.sending {
        let full = std::fs::canonicalize(sending).map_err(|e| format!("{}: {e}", sending.display()))?;
        config.sending_file = Some(full);
    }
    if let Some(port) = options.imap_port {
        config.imap_port = port;
    }
    if let Some(port) = options.smtp_port {
        config.smtp_port = port;
    }
    if let Some(port) = options.dav_port {
        config.dav_port = port;
    }
    if let Some(port) = options.pim_port {
        config.pim_port = port;
    }
    config.keyring = keyring.name().to_string();
    if options.allow_plain_secrets {
        config.plain_secrets = true;
    }
    if let Some((folder, data_root)) = &options.mail_folder {
        send_as_azmail(&mut config, &azmail_core::store::DriveFolder::of(folder, data_root));
    }
    // The password first: settings without one would say that the bridge is set up, and it could not serve.
    let password = match secrets.get(PASSWORD_ENTRY).map_err(|e| e.to_string())? {
        // The mail programs have the password and the ports of before, and another program listens there.
        Some(_) => {
            if !changed.is_empty() {
                // the person may have named another one for this run
                for port in &mut changed {
                    port.now = port_of(&config, port.server);
                }
                LastStart::ports_changed(state, changed)?;
            }
            None
        }
        None => {
            let password = auth::new_password()?;
            secrets.set(PASSWORD_ENTRY, &password).map_err(|e| e.to_string())?;
            Some(password)
        }
    };
    take_along(state, &account_before, &config.account).map_err(|e| format!("the mail that waits: {e}"))?;
    if before.is_err() {
        put_unreadable_aside(state, &config.account)?;
    }
    config.save(state).map_err(|e| e.to_string())?;
    Ok((password, config))
}

fn new_password(secrets: &dyn KeyringStore) -> Result<(), String> {
    let password = auth::new_password()?;
    secrets.set(PASSWORD_ENTRY, &password).map_err(|e| e.to_string())?;
    print_password(&password, None);
    Ok(())
}

/// What the bridge serves: the first space of an account on Azlin servers, whose files are sealed below the drive that it gives; an Azlin drive
/// in a bucket - its account's bytes, a `PlainBucket` (no drive: nothing reads or writes a
/// file through it) over which no gate has been made yet - or a drive of this computer. The two were one `Arc<dyn Drive>`
/// in a tuple beside an `Option` id and an `Option` restore source, and the arm `_ => (drive, None)` of the match that made
/// the gate returned the bare account drive for any pair that was not `(Some, Some)` (X-DELTA-STRUCT4-6): an Azlin drive
/// without its restore source would have been served in the clear. An `Azlin` has only one way on - the encryption's gate
/// (or, in a build without it, the mail's drive that refuses every call) - and a `Local` is no Azlin drive.
enum Backing {
    /// An Azlin drive: the account's bucket, its id (the keyring's and the swap records' key) and where its restore
    /// announcement comes from.
    Azlin {
        bucket: azmail_core::azlin::PlainBucket,
        id: String,
        restore: azul_storage::meta::RestoreSource,
    },
    /// An account on Azlin servers.
    #[cfg(feature = "encryption")]
    Space(Arc<azmail_core::space_account::Mailbox>),
    /// A folder on this computer, or the demo's memory: no Azlin drive, no encryption.
    Local(Arc<dyn Drive>),
}

/// The drive the bridge serves for `backing`, and the hook that files the drops an Azlin drive's mail server left (none for a
/// drive of this computer). An `Azlin` has ONE way on: the encryption's gate (the mail's `wrap_auto`) - or, in a build without
/// the encryption, the mail's drive that refuses every call, because the bare account drive would serve the mail and the
/// WebDAV files in the clear (X-DELTA-AZDRIVE-KEYS-23). There is no arm that hands the account's bytes out as they are
/// (X-DELTA-STRUCT4-6).
fn served_drive(
    backing: Backing,
    secrets: &Arc<dyn KeyringStore>,
) -> (Arc<dyn Drive>, Option<crate::store::Incoming>) {
    #[cfg(feature = "encryption")]
    {
        match backing {
            Backing::Azlin {
                bucket,
                id,
                restore,
            } => {
                let auto =
                    azmail_core::mail_drive::wrap_auto(bucket, &id, secrets.clone(), restore);
                let incoming = crate::store::drops_incoming(Arc::clone(&auto), secrets.clone());
                (auto as Arc<dyn Drive>, Some(incoming))
            }
            Backing::Space(mailbox) => {
                let files = Arc::clone(mailbox.mail().files());
                (files as Arc<dyn Drive>, Some(crate::space::incoming(mailbox)))
            }
            Backing::Local(drive) => (drive, None),
        }
    }
    #[cfg(not(feature = "encryption"))]
    {
        match backing {
            Backing::Azlin {
                bucket,
                id,
                restore,
            } => (
                azmail_core::mail_drive::wrap(bucket, &id, secrets.clone(), restore),
                None,
            ),
            Backing::Local(drive) => (drive, None),
        }
    }
}

/// What the records of replacing copies and moves of an Azlin drive are kept under.
fn swaps_label(drive_id: &str) -> String {
    format!("azlin:{drive_id}")
}

/// Where `serve` keeps the records of the replacing COPYs and MOVEs of the drive it serves ([`SwapRecords`]): the ONE
/// function that decides it, so a test enters it for each kind of drive. `--memory` is a drive that is gone with the
/// process, and so are its records; `--folder DIR` is a folder of this computer, keyed by its canonical path; an
/// Azlin account's drive (`drive_id`) is keyed by its id. Each of the last two has a folder of its own below
/// `<state>/dav-swaps/`, so a record is never settled on another drive than the one it was made on - and a process that
/// starts again finds the records of the one that was killed. An account's drive without an id has no place to keep
/// them: an error, never records in memory (the swap's intent would be lost with the process, the strays and the
/// half-swapped destination of X-DELTA-APPS3-14 would be back, and nothing would say so). The records are made under
/// `instance`, the lock of the state folder ([`crate::single::claim`]): the `Dav` that gets them knows no other bridge
/// serves the folder, so it settles a record of another process at its first request ([`SwapRecords::guarded_by`]).
///
/// # Errors
///
/// The drive is an account's and `drive_id` is `None`.
fn swap_records_for(
    options: &Options,
    state: &Path,
    drive_id: Option<&str>,
    instance: &crate::single::Instance,
) -> Result<SwapRecords, String> {
    let records = if options.memory {
        SwapRecords::of_drive(state, None)
    } else if let Some(folder) = &options.folder {
        let whole = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.clone());
        SwapRecords::of_drive(state, Some(&format!("folder:{}", whole.display())))
    } else {
        let id = drive_id.ok_or_else(|| {
            String::from(
                "the drive has no id: the records of its replacing copies and moves cannot be kept",
            )
        })?;
        SwapRecords::of_drive(state, Some(&swaps_label(id)))
    };
    Ok(records.guarded_by(instance))
}

/// The ports of the bridge, held from the first moment on: while one is free another account of this computer can listen
/// there, and a mail program sends it the password.
#[derive(Default)]
struct Ports([Option<std::net::TcpListener>; 4]);

const SERVERS: [Server; 4] = [Server::Imap, Server::Smtp, Server::WebDav, Server::CalDav];

impl Ports {
    /// Takes those that it does not hold yet, `ports` in the order of [`SERVERS`]. The free ones are held also when another
    /// one is not.
    fn take(&mut self, ports: [u16; 4]) -> Result<(), Failed> {
        let mut failed = None;
        for ((held, server), port) in self.0.iter_mut().zip(SERVERS).zip(ports) {
            if held.is_some() {
                continue;
            }
            match net::bind_loopback(port) {
                Ok(listener) => *held = Some(listener),
                Err(e) if is_taken(&e) => failed = Some(Failed::PortTaken { server, port }),
                Err(e) => {
                    failed.get_or_insert(Failed::Said(format!("{} on 127.0.0.1:{port}: {e}", name_of(server))));
                }
            }
        }
        match failed {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    fn number(&self, at: usize) -> u16 {
        // 0 for a socket that has no address: it is not one that anybody reaches
        self.0[at].as_ref().and_then(|listener| listener.local_addr().ok()).map_or(0, |address| address.port())
    }
}

/// Whether the port belongs to another program. Windows says "no access" when that program is another account's.
fn is_taken(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::AddrInUse || (cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// How often a bridge that a login started tries again what did not go.
const START_AGAIN: Duration = Duration::from_secs(60);

/// Whether the wait came to its end, or the bridge was told to end.
enum Wait {
    Over,
    Told,
}

/// Waits `time`, and looks meanwhile whether the bridge is told to end.
fn wait(state: &Path, account: &str, time: Duration) -> Wait {
    let end = std::time::Instant::now() + time;
    while std::time::Instant::now() < end {
        match single::take_stop(state) {
            Ok(Asked::Nothing | Asked::GoOn) => std::thread::sleep(Duration::from_millis(500)),
            Ok(Asked::Stop) => return Wait::Told,
            // It does not serve, so it does not send.
            Ok(Asked::SendThenStop) => {
                let said = waiting_of(state, account).and_then(|left| single::say_left(state, &left));
                if let Err(why) = said {
                    eprintln!("azul-bridge: {why}");
                }
            }
            // asked all the same; the next start says it too
            Err(why) => {
                eprintln!("azul-bridge: {why}");
                return Wait::Told;
            }
        }
    }
    Wait::Over
}

/// Serves until a listener stops or somebody ends it. A bridge that a login started (`--quiet`) does not give up when a port is
/// taken, the keyring is closed or the drive cannot be opened: it holds its ports and tries again every minute.
fn serve(options: &Options) -> Result<(), Failed> {
    let state = state_of(options)?;
    // makes the folder, for this person only
    StateDir::open(&state).map_err(|e| e.to_string())?;
    let config = BridgeConfig::load(&state)
        .map_err(|e| e.to_string())?
        .ok_or("not set up: azul-bridge init --address <your address>")?;
    // One bridge per user: refused here, before a port is taken, naming the one that serves.
    let instance = single::claim_to_serve(&state)?;
    let mut ports = Ports::default();
    let mut password = LastLook::at(&state).password();
    loop {
        let why = match prepare(options, &state, &config, &instance, &mut ports, &mut password) {
            Ok(ready) => return ready.serve(&state, &config, &instance, ports, password),
            Err(why) => why,
        };
        if matches!(why, Failed::PortTaken { .. }) {
            password = PasswordNote::Exposed;
        }
        let saved = LastStart::write(&state, why.clone().into(), password);
        if let Err(also) = &saved {
            eprintln!("azul-bridge: how this start went cannot be written down: {also}");
        }
        if !options.quiet {
            return Err(match (why, saved) {
                // The next start would go on with the password that a stranger may have.
                (Failed::PortTaken { .. }, Err(also)) => Failed::Said(format!(
                    "another program may have got the bridge's password, and this cannot be written down ({also}): \
                     make a new password"
                )),
                (why, Ok(()) | Err(_)) => why,
            });
        }
        eprintln!("azul-bridge: {why}; it tries again in a minute");
        if let Wait::Told = wait(&state, &config.account, START_AGAIN) {
            return Ok(());
        }
    }
}

/// Everything `serve` needs beside its ports.
struct Ready {
    imap: Arc<Imap>,
    smtp: Arc<Smtp>,
    dav: Arc<Dav>,
    pim: Arc<Dav>,
    submitter: Arc<AzMailSubmitter>,
}

/// The account on Azlin servers that the bridge is in, when it is in one.
#[cfg(feature = "encryption")]
fn account_here(state_dir: &StateDir, secrets: &Arc<dyn KeyringStore>) -> Result<Option<Backing>, String> {
    let Some(mailbox) = crate::space::open(state_dir, secrets).map_err(|why| why.to_string())? else {
        return Ok(None);
    };
    say(&format!("AZUL_BRIDGE_DRIVE {}", mailbox.mail().drive().id()));
    Ok(Some(Backing::Space(Arc::new(mailbox))))
}

#[cfg(not(feature = "encryption"))]
fn account_here(_: &StateDir, _: &Arc<dyn KeyringStore>) -> Result<Option<Backing>, String> {
    Ok(None)
}

fn prepare(
    options: &Options,
    state: &Path,
    config: &BridgeConfig,
    instance: &single::Instance,
    ports: &mut Ports,
    note: &mut PasswordNote,
) -> Result<Ready, Failed> {
    ports.take([
        options.imap_port.unwrap_or(config.imap_port),
        options.smtp_port.unwrap_or(config.smtp_port),
        options.dav_port.unwrap_or(config.dav_port),
        options.pim_port.unwrap_or(config.pim_port),
    ])?;
    let Opened { state_dir, secrets, .. } = open_state(options)?;
    let password = match note {
        PasswordNote::Exposed => {
            let password = auth::new_password()?;
            secrets.set(PASSWORD_ENTRY, &password).map_err(|e| e.to_string())?;
            *note = PasswordNote::Renewed;
            say("AZUL_BRIDGE_PASSWORD_RENEWED another program listened on the bridge's port: the mail programs need the new password");
            password
        }
        PasswordNote::Known | PasswordNote::Renewed => {
            secrets.get(PASSWORD_ENTRY).map_err(|e| e.to_string())?.ok_or("no password yet: azul-bridge init")?
        }
    };
    let credentials = Credentials::new(&config.address, &password);
    let mut limits = Limits::default();
    if let Some(secs) = options.idle_poll {
        limits.idle_poll = Duration::from_secs(secs);
    }
    // The Azlin drive (its id and where its restore announcement comes from: the device account's last refresh, asked at
    // every poll of the drive index, X-DELTA-AZDRIVE-SYNC-3) or a drive of this computer. (The records of its replacing
    // COPYs and MOVEs are made below: `swap_records_for`.)
    let (backing, uids): (Backing, UidMaps) = if options.memory {
        (
            Backing::Local(Arc::new(MemoryDrive::new())),
            UidMaps::in_memory(),
        )
    } else if let Some(folder) = &options.folder {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        (
            Backing::Local(Arc::new(LocalDrive::without_manifest(folder.clone()))),
            UidMaps::in_folder(state.join(UIDS_DIR)),
        )
    } else if let Some(account) = account_here(&state_dir, &secrets)? {
        (account, UidMaps::in_folder(state.join(UIDS_DIR)))
    } else {
        let (token_url, s3_url) = endpoints(options);
        let token_url = token_url.ok_or("no token server: pass --token-url or set AZLIN_TOKEN_URL")?;
        let drive = AccountDrive::open(&state_dir, &token_url, transports(&root_certs(options)?), s3_url)
            .map_err(|e| e.to_string())?;
        // iroh to the nodes first when this build dials it, HTTPS with the failover after.
        let drive = match iroh_dialer() {
            Some(dialer) => drive.with_iroh(dialer, settings(options).relay()),
            None => drive,
        };
        let id = drive.drive_id();
        say(&format!("AZUL_BRIDGE_DRIVE {id}"));
        let bucket = Arc::new(drive);
        let announcer = Arc::clone(&bucket);
        (
            Backing::Azlin {
                bucket: azmail_core::azlin::PlainBucket::from(bucket),
                id,
                restore: azul_storage::meta::RestoreSource::new(move || announcer.restore_notice()),
            },
            UidMaps::in_folder(state.join(UIDS_DIR)),
        )
    };
    // The id of the account's drive: the key of its swap records, below (a `Backing::Local` has none).
    let drive_id: Option<String> = match &backing {
        Backing::Azlin { id, .. } => Some(id.clone()),
        #[cfg(feature = "encryption")]
        Backing::Space(mailbox) => Some(mailbox.mail().drive().id().to_string()),
        Backing::Local(_) => None,
    };
    // An Azlin drive goes through the encryption, as AzMail's does (azlin-mail-core's mail_drive:
    // AutoEncrypted with the drive index, its copy in the state folder; the drive key from the
    // bridge's keyring; a drive that is not encrypted is neither read nor written), and the drops
    // the mail server leaves are filed before a folder is listed. IMAP, SMTP, WebDAV, CalDAV and
    // CardDAV all use this drive. The settings of its index are the process's and are made before
    // the gate is (`served_drive`: no arm of it returns the account's bytes - an `Azlin` is wrapped
    // or refused, whatever else it holds: X-DELTA-STRUCT4-6).
    #[cfg(feature = "encryption")]
    if matches!(backing, Backing::Azlin { .. }) {
        azmail_core::mail_drive::set_device_name(crate::space::PROGRAM.name);
        azmail_core::mail_drive::set_index_cache_root(Some(state.join(config::INDEX_CACHE_DIR)));
    }
    #[cfg(feature = "encryption")]
    if matches!(backing, Backing::Azlin { .. } | Backing::Space(_)) {
        // The poison pill of the analysis of a file and of the decode of a stored transform:
        // the bridge serves the JPEGs, PDFs and archives any member of the drive wrote over
        // WebDAV, and a crafted stream that ended it three times is stored as it is from then
        // on (X-DELTA-AZDRIVE-KEYS-44; AzDrive names its folder the same way).
        azul_storage::crypto::codec::set_analysis_marker_dir(Some(state.join("analysis")));
    }
    let (drive, incoming) = served_drive(backing, &secrets);
    let mut mail_store = DriveMailStore::new(drive.clone());
    if let Some(incoming) = incoming {
        mail_store = mail_store.with_incoming(incoming);
    }
    let store: Arc<dyn MailStore> = Arc::new(mail_store);
    let gate = Arc::new(FailureGate::new(
        limits.auth_failures_free,
        limits.auth_window,
        limits.auth_delay,
    ));
    let sent = Arc::new(SentRegistry::new());
    let submitter = Arc::new(
        AzMailSubmitter::new(
            state.join(config::SPOOL_DIR),
            &config.account,
            config.sending_file.clone(),
            secrets,
            store.clone(),
            sent.clone(),
        )
        .trusting(trusted_roots(options)?),
    );
    // The records of a replacing COPY or MOVE (WebDAV): files in the state folder beside the UID maps - never in the
    // drive, which refuses its own bookkeeping's names (X-DELTA-APPS4-1) - one folder for each drive, made under the
    // lock of the state folder: no other bridge serves this state folder, so a record of another process is a dead process's
    // and the first request settles it (X-DELTA-APPS5-5). ONE function makes them (X-DELTA-APPS5-4: nothing pinned that
    // `serve` kept them there, and records handed to the wrong arm lose the swap's intent with the process, without
    // a word).
    let swaps = swap_records_for(options, state, drive_id.as_deref(), instance)?;
    let imap = Arc::new(Imap::new(
        store,
        Arc::new(uids),
        credentials.clone(),
        gate.clone(),
        limits.clone(),
        sent,
    ));
    let smtp = Arc::new(Smtp {
        submitter: submitter.clone(),
        credentials: credentials.clone(),
        gate: gate.clone(),
        limits: limits.clone(),
        senders: config.senders(),
    });
    // AzCalendar's data folder: the drive's `calendar/`, or a folder of this computer.
    let calendar: Arc<dyn Drive> = match &options.calendar_folder {
        Some(folder) => Arc::new(LocalDrive::new(folder.clone())) as Arc<dyn Drive>,
        None => Arc::new(
            ScopedDrive::new(drive.clone(), pim::CALENDAR_FOLDER, true).map_err(|e| e.to_string())?,
        ) as Arc<dyn Drive>,
    };
    let names = if options.memory {
        Names::in_memory()
    } else {
        Names::in_file(state.join(pim::NAMES_FILE))
    };
    let pim = Arc::new(Dav::for_pim(
        Pim::new(drive.clone(), calendar, names, &config.address),
        credentials.clone(),
        gate.clone(),
        limits.clone(),
        ports.number(3),
    ));
    let dav = Arc::new(Dav::new(drive, credentials, gate, limits, ports.number(2), swaps));
    Ok(Ready { imap, smtp, dav, pim, submitter })
}

impl Ready {
    /// Serves on `ports` until a listener stops.
    fn serve(
        self,
        state: &Path,
        config: &BridgeConfig,
        instance: &single::Instance,
        ports: Ports,
        password: PasswordNote,
    ) -> Result<(), Failed> {
        let [imap_port, smtp_port, dav_port, pim_port] = [0, 1, 2, 3].map(|at| ports.number(at));
        let [Some(imap_listener), Some(smtp_listener), Some(dav_listener), Some(pim_listener)] = ports.0 else {
            return Err("a port of the bridge is not open".into());
        };
        let Ready { imap, smtp, dav, pim, submitter } = self;
        let threads = vec![
            std::thread::spawn(move || imap::serve(imap, imap_listener)),
            std::thread::spawn(move || smtp::serve(smtp, smtp_listener)),
            std::thread::spawn(move || dav::serve(dav, dav_listener, net::Doors::OwnAndFilesService)),
            std::thread::spawn(move || dav::serve(pim, pim_listener, net::Doors::Own)),
        ];
        let again = submitter.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(RETRY_EVERY);
            again.retry(Which::Due);
        });
        LastStart::write(state, StartEnd::Serves, password)?;
        instance.announce(&single::Running {
            pid: std::process::id(),
            imap: imap_port,
            smtp: smtp_port,
            dav: dav_port,
            pim: pim_port,
            started: azul_storage::time::now_unix(),
        })?;
        let (asked, account) = (state.to_path_buf(), config.account.clone());
        std::thread::spawn(move || {
            until_told(&asked, &account, &submitter);
            // 0: the login item of macOS starts it again after a crash only
            std::process::exit(0);
        });
        say(&format!("AZUL_BRIDGE_READY imap={imap_port} smtp={smtp_port} dav={dav_port} pim={pim_port}"));
        for thread in threads {
            let _ = thread.join();
        }
        Err("a listener stopped".into())
    }
}

/// Comes back when the bridge is to end.
fn until_told(state: &Path, account: &str, submitter: &AzMailSubmitter) {
    loop {
        match single::take_stop(state) {
            Ok(Asked::Nothing | Asked::GoOn) => std::thread::sleep(Duration::from_secs(2)),
            Ok(Asked::Stop) => return,
            Ok(Asked::SendThenStop) => {
                submitter.retry(Which::All);
                match waiting_of(state, account) {
                    Ok(left) if left.mails == 0 => match single::all_sent(state) {
                        AllSent::End => return,
                        AllSent::GoOn => {}
                    },
                    Ok(left) => {
                        if let Err(why) = single::say_left(state, &left) {
                            eprintln!("azul-bridge: {why}");
                        }
                    }
                    // It goes on: whoever asked sees that it still runs.
                    Err(why) => eprintln!("azul-bridge: {why}"),
                }
            }
            // asked all the same; the next start says it too
            Err(why) => {
                eprintln!("azul-bridge: {why}");
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "cli_start_test.rs"]
mod cli_start_test;

#[cfg(test)]
#[path = "cli_leave_test.rs"]
mod cli_leave_test;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::FileKeyring;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    /// Every drive is encrypted as it is made: the bridge's own development drive too, and a
    /// plaintext one is refused with why.
    /// X-DELTA-KEYS2-4: `signup --recovery-out F` names the file the code goes into; the file is made
    /// before the drive is (see azlin-cloud-kit's `OutFile`).
    #[test]
    fn x_delta_keys2_4_signup_takes_a_file_for_the_recovery_code() {
        let options = parse_args(&args("signup --recovery-out /tmp/code.txt")).unwrap();
        assert_eq!(
            options.recovery_out.as_deref(),
            Some(Path::new("/tmp/code.txt"))
        );
        assert!(
            parse_args(&args("signup --recovery-out")).is_err(),
            "a value is missing"
        );
        assert_eq!(parse_args(&args("signup")).unwrap().recovery_out, None);
    }

    /// The folder a drive's records are in: `<state>/dav-swaps/` and the first 32 hex digits of the SHA-256 of the drive's
    /// label - written here a second time on purpose, so that a change of the scheme (which would strand the records of a
    /// bridge that was killed before the upgrade) is a red test and not a silent move.
    /// `init` with a new port alone put the account back to the address: the spool of the account
    /// named at the first `init` was left behind with its unsent mail.
    #[test]
    fn a_second_init_keeps_the_account_unless_the_address_changes() {
        let dir = azul_storage::testing::TempDir::new("bridge-cli-init");
        let secrets = FileKeyring(azcloud_kit::secrets::FileSecrets::new(dir.0.join("secrets.json")));
        let run = |line: &str| {
            let options = parse_args(&args(line)).unwrap();
            init(&options, &dir.0, &secrets, KeyringChoice::File).unwrap();
            BridgeConfig::load(&dir.0).unwrap().unwrap()
        };
        let first = run("init --address ada@example.org --account work");
        assert_eq!(first.account, "work");
        let again = run("init --address ada@example.org --imap-port 2143");
        assert_eq!((again.account.as_str(), again.imap_port), ("work", 2143));
        let other_case = run("init --address Ada@Example.org --smtp-port 2125");
        assert_eq!(other_case.account, "work", "the same address in another case");
        let sending = dir.0.join("sending.json");
        std::fs::write(&sending, "{}").unwrap();
        let sends = run(&format!("init --address ada@example.org --sending {}", sending.display()));
        assert!(sends.sending_file.is_some());
        // the mail that waits goes along, also into a folder that is there already
        let outbox = |account: &str| dir.0.join(config::SPOOL_DIR).join(account).join(azmail_core::send::OUTBOX_DIR);
        std::fs::create_dir_all(outbox("work")).unwrap();
        std::fs::write(outbox("work").join("1.eml"), "one").unwrap();
        let moved = run("init --address ben@example.org");
        assert_eq!(moved.account, "ben@example.org");
        assert_eq!(moved.sending_file, None, "the way of the other address");
        assert!(outbox("ben@example.org").join("1.eml").is_file() && !outbox("work").exists());
        std::fs::create_dir_all(outbox("work")).unwrap();
        std::fs::write(outbox("work").join("2.json"), "{}").unwrap();
        run("init --address ben@example.org --account work");
        assert!(outbox("work").join("1.eml").is_file() && outbox("work").join("2.json").is_file());
    }

    fn swaps_of(state: &Path, label: &str) -> PathBuf {
        let hash = azul_storage::sigv4::sha256_hex(label.as_bytes());
        state.join("dav-swaps").join(&hash[..32])
    }

    /// X-DELTA-APPS5-4, RED on the code before it was pinned: nothing entered the line of `serve` that gives the swap its
    /// records. The mutant that hands `SwapRecords::in_memory()` to the folder arm or to the Azlin arm kept all 196 tests of
    /// the bridge green, because every swap test makes its own records - and in production the intent of a replacing COPY
    /// or MOVE then died with the process (the strays and the half-swapped destination of X-DELTA-APPS3-14 are back, with
    /// no word). Each arm of the function `serve` calls, by the options it is given: `--memory` keeps them in memory (no
    /// file anywhere); `--folder DIR` a file in a folder of its own below `<state>/dav-swaps/`, keyed by the canonical
    /// path; an account's drive another folder, keyed by its id; and an account's drive with no id is refused - it is never
    /// the memory arm. X-DELTA-APPS5-5: the records of the two arms that are files are made under the lock of the state
    /// folder (`Instance`), which is what lets the `Dav` settle a record of another process at once; memory has none.
    #[test]
    fn x_delta_apps5_4_serve_keeps_the_records_of_a_swap_in_the_state_folder_by_the_drive_it_serves(
    ) {
        let state = azul_storage::testing::TempDir::new("bridge-cli-swaps-state");
        let documents = azul_storage::testing::TempDir::new("bridge-cli-swaps-documents");
        let options = |line: &str| parse_args(&args(line)).unwrap();
        let instance = crate::single::claim(&state.0).unwrap();

        // `--memory`: records that die with the process, and not one file below the state folder.
        let memory =
            swap_records_for(&options("serve --memory"), &state.0, None, &instance).unwrap();
        memory.put("1000-4242-0", b"{}").unwrap();
        assert_eq!(memory.folder(), None, "memory");
        assert_eq!(memory.stamps().unwrap(), vec![String::from("1000-4242-0")]);
        assert!(!state.0.join("dav-swaps").exists(), "no file for --memory");
        assert!(!memory.guarded(), "no other process can see them");

        // `--folder DIR`: a file in the folder of that directory's records, keyed by its canonical path.
        let line = format!("serve --folder {}", documents.0.display());
        let folder = swap_records_for(&options(&line), &state.0, None, &instance).unwrap();
        folder.put("1000-4242-0", b"{}").unwrap();
        let whole = std::fs::canonicalize(&documents.0).unwrap();
        let place = swaps_of(&state.0, &format!("folder:{}", whole.display()));
        assert_eq!(folder.folder(), Some(place.as_path()), "folder");
        assert!(place.join("1000-4242-0.json").is_file(), "{place:?}");
        assert!(folder.guarded(), "made under the lock of the state folder");

        // An account's drive: a folder of its own, keyed by its id.
        let account =
            swap_records_for(&options("serve"), &state.0, Some("d_42"), &instance).unwrap();
        account.put("1000-4242-0", b"{}").unwrap();
        let place = swaps_of(&state.0, "azlin:d_42");
        assert_eq!(account.folder(), Some(place.as_path()), "account");
        assert!(place.join("1000-4242-0.json").is_file(), "{place:?}");
        assert!(account.guarded(), "made under the lock of the state folder");
        assert_ne!(
            account.folder(),
            folder.folder(),
            "one folder for each drive"
        );
        let other = swap_records_for(&options("serve"), &state.0, Some("d_43"), &instance).unwrap();
        assert_eq!(
            other.folder(),
            Some(swaps_of(&state.0, "azlin:d_43").as_path()),
            "another account: another folder"
        );
        assert!(
            other.stamps().unwrap().is_empty(),
            "its records are not d_42's"
        );

        // The same account in a process that starts again finds the record of the one that was killed.
        let again = swap_records_for(&options("serve"), &state.0, Some("d_42"), &instance).unwrap();
        assert_eq!(again.stamps().unwrap(), vec![String::from("1000-4242-0")]);

        // An account's drive that has no id has no place to keep them: refused, never the memory arm.
        let none = swap_records_for(&options("serve"), &state.0, None, &instance).unwrap_err();
        assert!(none.contains("has no id"), "{none}");
    }

    /// X-DELTA-STRUCT4-6. The bridge serves an Azlin drive through the encryption's gate and no other way (`served_drive`, the
    /// step of `serve` that makes the drive): a backing over a bucket nobody encrypted takes no write and the bucket is as it was;
    /// one set up under its key serves its files as objects of AZL1 and none of them in the clear, and gets the hook that files
    /// the drops; a folder of this computer is served as it is, with no hook.
    #[cfg(feature = "encryption")]
    #[test]
    fn x_delta_struct4_6_an_azlin_backing_is_served_through_the_gate_and_never_as_the_plain_bucket()
    {
        use azmail_core::azlin::PlainBucket;
        use azul_storage::{
            crypto::{device, keys::RecoveryKdf},
            keyring::MemoryKeyring,
            meta::{MemoryBucket, RestoreSource},
            DriveError,
        };

        let secrets: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
        let none = || RestoreSource::none("a test has no token server to ask");
        // A drive nobody encrypted: nothing is read or written through the gate, and nothing reached the bucket.
        let plain = Arc::new(MemoryBucket::new());
        let (drive, incoming) = served_drive(
            Backing::Azlin {
                bucket: PlainBucket::from(plain.clone()),
                id: String::from("d_new"),
                restore: none(),
            },
            &secrets,
        );
        assert!(incoming.is_some(), "the drops of an Azlin drive are filed");
        assert!(
            matches!(
                drive.put("mail/Inbox/1.eml", b"hello plain text"),
                Err(DriveError::Denied { .. })
            ),
            "a drive that is not encrypted takes no write"
        );
        assert!(plain.objects().is_empty(), "nothing reached the bucket");
        // A drive set up under its key: its files are objects of AZL1, none holds the mail in the clear.
        let sealed = Arc::new(MemoryBucket::new());
        device::setup_new_drive(
            sealed.as_ref(),
            secrets.as_ref(),
            "d_enc",
            RecoveryKdf::with_cost(64, 1, 1).unwrap(),
        )
        .unwrap();
        let (drive, incoming) = served_drive(
            Backing::Azlin {
                bucket: PlainBucket::from(sealed.clone()),
                id: String::from("d_enc"),
                restore: none(),
            },
            &secrets,
        );
        assert!(incoming.is_some());
        drive.put("mail/Inbox/1.eml", b"hello plain text").unwrap();
        assert_eq!(drive.get("mail/Inbox/1.eml").unwrap(), b"hello plain text");
        for (name, bytes) in sealed.objects() {
            assert!(
                !String::from_utf8_lossy(&bytes).contains("hello plain text"),
                "{name} holds the mail in the clear"
            );
        }
        // A folder of this computer is served as it is.
        let folder = Arc::new(MemoryBucket::new());
        let (drive, incoming) = served_drive(Backing::Local(folder.clone()), &secrets);
        assert!(incoming.is_none(), "no drops in a folder");
        drive.put("a.txt", b"as it is").unwrap();
        assert_eq!(folder.get("a.txt").unwrap(), b"as it is");
    }

    #[test]
    fn a_signup_makes_an_encrypted_drive_and_refuses_a_plaintext_one() {
        assert_eq!(parse_args(&args("signup --name Bridge")).unwrap().command, "signup");
        let refused = parse_args(&args("signup --plaintext")).expect_err("no plaintext drive");
        assert!(refused.contains("encrypted"), "{refused}");
    }

    #[test]
    fn the_command_line_reads_commands_flags_and_ports() {
        let options = parse_args(&args(
            "--state-dir /tmp/b init --address ada@example.org --alias info@example.org --imap-port 0",
        ))
        .unwrap();
        assert_eq!(options.command, "init");
        assert_eq!(options.state_dir, Some(PathBuf::from("/tmp/b")));
        assert_eq!(options.address.as_deref(), Some("ada@example.org"));
        assert_eq!(options.aliases, vec!["info@example.org"]);
        assert_eq!(options.imap_port, Some(0));
        let on = parse_args(&args("autostart enable")).unwrap();
        assert_eq!((on.command.as_str(), on.action.as_deref()), ("autostart", Some("enable")));
        assert!(parse_args(&args("autostart")).is_err());
        assert!(parse_args(&args("autostart sometimes")).is_err());
        let serve = parse_args(&args("serve --memory --dav-port 8080")).unwrap();
        assert!(serve.memory && serve.dav_port == Some(8080));
        let joins = parse_args(&args("join --out /tmp/shown.json")).unwrap();
        assert_eq!((joins.code_file, joins.out), (None, Some(PathBuf::from("/tmp/shown.json"))));
        assert_eq!(parse_args(&args("join")).unwrap().out, None);
        let out = parse_args(&args("sign-out --closed")).unwrap();
        assert_eq!((out.command.as_str(), out.closed), ("sign-out", true));
        assert!(!parse_args(&args("sign-out")).unwrap().closed);
        assert!(parse_args(&args("join --closed")).is_err(), "only a sign-out ends something");
        let pim = parse_args(&args("serve --pim-port 0 --calendar-folder /data/AzCalendar")).unwrap();
        assert_eq!(pim.pim_port, Some(0));
        assert_eq!(pim.calendar_folder, Some(PathBuf::from("/data/AzCalendar")));
        for bad in [
            "",
            "init",
            "join --out",
            "join --code-file /x --out /y",
            "serve --imap-port 70000",
            "serve --folder /x --memory",
            "serve status",
            "frobnicate",
            "serve --nope",
            "serve --state-dir",
        ] {
            assert!(parse_args(&args(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn init_makes_the_password_once_and_keeps_it_in_the_secret_store() {
        let dir = azul_storage::testing::TempDir::new("bridge-cli");
        let state = dir.0.join("state");
        let options = parse_args(&[
            String::from("--state-dir"),
            state.display().to_string(),
            String::from("init"),
            String::from("--address"),
            String::from("ada@example.org"),
            // Never the OS keyring in a test, whatever the build links.
            String::from("--keyring"),
            String::from("file"),
        ])
        .unwrap();
        run(&options).unwrap();
        let secrets = FileKeyring(StateDir::open(&state).unwrap().secrets());
        let first = secrets.get(PASSWORD_ENTRY).unwrap().unwrap();
        assert_eq!(first.len(), 64, "52 characters of 256 bits in 13 groups of four");
        run(&options).unwrap();
        assert_eq!(secrets.get(PASSWORD_ENTRY).unwrap().unwrap(), first, "init keeps it");
        let config = BridgeConfig::load(&state).unwrap().unwrap();
        assert_eq!((config.address.as_str(), config.imap_port), ("ada@example.org", config::IMAP_PORT));
        assert_eq!(config.keyring, "file");
        let text = std::fs::read_to_string(state.join(config::CONFIG_FILE)).unwrap();
        assert!(!text.contains(&first), "the password is not in bridge.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(state_dir_secrets(&state)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "the secrets file is this user's only: {mode:o}");
        }
    }

    /// AZ-K7: the secrets file is a plain file, and the bridge keeps a drive's key in it only when
    /// the user said so - `init --allow-plain-secrets` writes the word into bridge.json, so a later
    /// run needs no flag - and a run that was not told refuses the key and says why. (A drive's key
    /// exists only in a build with the encryption: without it this test cannot even be compiled.)
    #[cfg(feature = "encryption")]
    #[test]
    fn az_k7_the_secrets_file_keeps_a_drives_key_only_when_the_user_said_it_may() {
        use azul_storage::{
            crypto::{device::plan_drive_key, DriveKey},
            footprint::Protection,
        };
        let dir = azul_storage::testing::TempDir::new("bridge-plain-secrets");
        let state = dir.0.join("state");
        let line = |rest: &str| format!("--state-dir {} --keyring file {rest}", state.display());
        let key = DriveKey::generate().unwrap();

        // Set up without the word: the file says it is plain, and takes no key.
        let init = parse_args(&args(&line("init --address ada@example.org"))).unwrap();
        run(&init).unwrap();
        assert!(!BridgeConfig::load(&state).unwrap().unwrap().plain_secrets);
        let opened = open_state(&init).unwrap();
        assert_eq!(
            opened.secrets.protection(),
            Protection::PlainFile { allow: Allow::Nothing }
        );
        let refused = plan_drive_key(&*opened.secrets, "d_1", &key).unwrap_err().to_string();
        assert!(refused.contains("plain file"), "{refused}");
        assert!(refused.contains("--allow-plain-secrets"), "{refused}");

        // The flag for one run.
        let once = parse_args(&args(&line("--allow-plain-secrets status"))).unwrap();
        let opened = open_state(&once).unwrap();
        plan_drive_key(&*opened.secrets, "d_1", &key).unwrap();

        // The word at init is written down; the later runs have it without the flag.
        let init = parse_args(&args(&line("--allow-plain-secrets init --address ada@example.org")))
            .unwrap();
        run(&init).unwrap();
        assert!(BridgeConfig::load(&state).unwrap().unwrap().plain_secrets);
        let text = std::fs::read_to_string(state.join(config::CONFIG_FILE)).unwrap();
        assert!(text.contains("\"plain_secrets\": true"), "{text}");
        let later = parse_args(&args(&line("status"))).unwrap();
        assert_eq!(
            open_state(&later).unwrap().secrets.protection(),
            Protection::PlainFile { allow: Allow::PlainSecrets }
        );
    }

    #[cfg(unix)]
    fn state_dir_secrets(state: &Path) -> PathBuf {
        StateDir::open(state).unwrap().secrets().path().to_path_buf()
    }
}

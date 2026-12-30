//! `azdrive cloud <verb>`: the Azlin cloud client on the command line, the verbs of the former
//! `azcloud` - the end-to-end test of azlin-cloud-kit when it runs against a local stack, and the tool
//! that shows where every endpoint came from (`azdrive cloud config`). See [`usage::USAGE`]. With
//! `--json` every command prints one JSON object (`"ok": false` and the error when it failed); exit
//! code 0 ok, 1 failed, 2 usage.
//!
//! These verbs act on the person's own encrypted drive through the drive index, on the account of
//! the hosted Azlin drive (signup at the token server, devices by join code, the recovery code,
//! rotate). They are not `azdrive put|get|ls|rm|login`, which seal a file to a public key for a bucket
//! that a backup host may write and never read.
//!
//! Everything but the transport is azlin-cloud-kit's: the account, the state folder, the settings, the
//! bucket, the sync, the links. This program brings the HTTPS of the kit ([`https`]: ureq under
//! azlin-tls, hybrid key exchange only). It has no S3 over iroh: `azdrive cloud transport` says
//! `iroh in this build: false`, as a build of the former `azcloud` without the feature `iroh` did.
//!
//! | module | what it holds |
//! |---|---|
//! | [`usage`], [`args`] | the text of `--help` and the flags, as azcloud had them; the rows of the table of the program ([`crate::tools::spec_cloud`]) say the same, and `spec_test.rs` compares the two |
//! | [`account`] | `config`, `signup`, `invite`, `join`, `status`, `info`, `refresh`, `transport`, `lockdown`, `restore`, `gc` |
//! | [`operator`] | `operator add`, `list`, `remove`, `test`, `prices`: storage operators other than Azlin, and the way to the server of a drive |
//! | `servers` (feature `encryption`) | the same commands for an account on storage servers (azlin/1): `signup --storage`, `join`, `invite`, `devices`, `lockdown`, the files |
//! | [`files`] | `up`, `down`, `ls`, `rm`, and the encrypted drive and the drive index they open |
//! | `folder` (test builds only, feature `test-hooks`) | `sync`: one pass of AzDrive's sync, for `azctl test native` |
//! | `keys` (feature `encryption`) | `encryption`, `encrypt`, `unlock`, `recover`, `rotate`, `reencrypt`, `packs`, `leaving`, `git-remote` |
//! | `people` (feature `encryption`) | `people`, `share`: who is in an account on storage servers, and with whom its files are shared |
//! | `new_key` (feature `encryption`) | `new-key`: the key of a person whom a colleague has let in again |
//! | `notice` (feature `encryption`) | the line with which every command says that the paid time of the account ends |
//! | `mail_server` (feature `encryption`) | `mail-server`: lets a mail server of the person store a copy of each mail |
//! | [`https`] | the transport of the kit: HTTPS with the trusted roots of the shared config |
//!
//! No global state: the transports and the dialer are handed in.

use std::sync::Arc;

use anyhow::{bail, Result};
use azcloud_kit::{
    drive::TransportFactory,
    settings::{OsDirs, Settings},
    transport::IrohDialer,
    CloudError,
};
use azul_storage::{operator::OperatorTrust, Transport};
use serde_json::{json, Value};

mod account;
mod args;
mod files;
#[cfg(all(feature = "encryption", feature = "test-hooks"))]
mod folder;
pub mod https;
#[cfg(feature = "encryption")]
mod keys;
#[cfg(feature = "encryption")]
mod mail_server;
#[cfg(feature = "encryption")]
mod new_key;
#[cfg(feature = "encryption")]
mod notice;
mod operator;
#[cfg(feature = "encryption")]
mod people;
#[cfg(feature = "encryption")]
mod servers;
mod usage;

use args::Args;
use https::{HttpsTransport, HTTPS_TIMEOUT};
use usage::USAGE;

/// What a command prints: its JSON and its text.
type Output = (Value, String);

/// How the commands reach the network: HTTPS for the token server and the bucket. The dialer of S3
/// over iroh is this program's `None`: the kit says so in `transport`.
struct Net {
    transports: TransportFactory,
    dialer: Option<Arc<dyn IrohDialer>>,
    /// The transports of a storage operator's drives: to the hosts of its card and no others.
    of_operator: Box<dyn Fn(&OperatorTrust) -> TransportFactory>,
}

/// This user's OS folders (azul's `FilePath` returns the same ones: both use `dirs`), so the data
/// root here is the one the apps write.
#[must_use]
pub fn os_dirs() -> OsDirs {
    OsDirs {
        home: dirs::home_dir(),
        config: dirs::config_dir(),
        data: dirs::data_dir(),
    }
}

/// The commands that read `--dry-run`: they say what they would do and change nothing.
static DRY_RUN_COMMANDS: &[&str] = &["gc"];

/// `--dry-run` is a switch of the whole command line (the switches of [`args`]), and one command reads it: a command
/// that is not in [`DRY_RUN_COMMANDS`] would take the flag and do its whole work for real - `azdrive cloud
/// reencrypt --erase-old-versions --yes --dry-run` erased the old versions (X-DELTA-SYNC7-3). Every
/// other command refuses it, before anything is read or written, and says that it has no preview.
fn refuse_dry_run_where_it_is_not_read(command: &str, args: &Args) -> Result<()> {
    if args.on("--dry-run") && !DRY_RUN_COMMANDS.contains(&command) {
        bail!(
            "azdrive cloud {command}: has no --dry-run - it would do its work for real, and nothing was \
             done. Only {} takes --dry-run",
            DRY_RUN_COMMANDS.join(", ")
        );
    }
    Ok(())
}

/// The commands that act on an account. In a state folder with an account on storage servers all of them go there, or are refused there: none
/// may ask a token server about another drive by mistake.
#[cfg(feature = "encryption")]
static WITH_AN_ACCOUNT: &[&str] = &[
    "signup", "invite", "join", "status", "devices", "encryption", "encrypt", "unlock", "recover", "way-back", "mail-server", "people", "new-key", "rotate", "reencrypt",
    "packs", "leaving", "git-remote", "info", "refresh", "transport", "up", "down", "ls", "rm", "sync", "share", "lockdown",
    "lockdown-cancel", "sign-out", "restore", "restore-status", "gc",
];

fn run_verb(args: &Args, net: &Net) -> Result<Output> {
    let settings = Settings::from_process(&args.flags(), &os_dirs());
    let command = args
        .positional
        .first()
        .map(String::as_str)
        .unwrap_or("help");
    refuse_dry_run_where_it_is_not_read(command, args)?;
    #[cfg(feature = "encryption")]
    if WITH_AN_ACCOUNT.contains(&command) && servers::takes(command, &settings, args)? {
        return servers::run(command, &settings, args);
    }
    match command {
        "config" => account::cmd_config(&settings),
        "signup" => account::cmd_signup(&settings, net, args),
        "invite" => account::cmd_invite(&settings, net, args),
        "join" => account::cmd_join(&settings, net, args),
        "status" => account::cmd_status(&settings, net, args),
        #[cfg(feature = "encryption")]
        "encryption" => keys::cmd_encryption(&settings, net, args),
        #[cfg(feature = "encryption")]
        "encrypt" => keys::cmd_encrypt(&settings, net, args),
        #[cfg(feature = "encryption")]
        "unlock" => keys::cmd_unlock(&settings, net, args),
        #[cfg(feature = "encryption")]
        "recover" => keys::cmd_recover(&settings, net, args),
        #[cfg(feature = "encryption")]
        "rotate" => keys::cmd_rotate(&settings, net, args),
        #[cfg(feature = "encryption")]
        "reencrypt" => keys::cmd_reencrypt(&settings, net, args),
        #[cfg(feature = "encryption")]
        "packs" => keys::cmd_packs(&settings, net, args),
        #[cfg(feature = "encryption")]
        "leaving" => keys::cmd_leaving(&settings, net, args),
        #[cfg(feature = "encryption")]
        "git-remote" => keys::cmd_git_remote(&settings, net, args),
        #[cfg(not(feature = "encryption"))]
        "encryption" | "encrypt" | "unlock" | "recover" | "rotate" | "reencrypt"
        | "packs" | "leaving" | "git-remote" => {
            bail!("{command}: this azdrive was built without the feature `encryption`")
        }
        "info" => account::cmd_info(&settings, net, args),
        "refresh" => account::cmd_refresh(&settings, net, args),
        "transport" => account::cmd_transport(&settings, net, args),
        "up" => files::cmd_up(&settings, net, args),
        "down" => files::cmd_down(&settings, net, args),
        "ls" => files::cmd_ls(&settings, net, args),
        "rm" => files::cmd_rm(&settings, net, args),
        // a test build has the sync of AzDrive here, so that a test can start it as a process
        #[cfg(all(feature = "encryption", feature = "test-hooks"))]
        "sync" => folder::cmd_sync(&settings, net, args),
        #[cfg(not(all(feature = "encryption", feature = "test-hooks")))]
        "sync" => account::cmd_not_through_the_encryption(command),
        "share" => account::cmd_not_through_the_encryption(command),
        "devices" | "way-back" | "sign-out" | "mail-server" | "people" | "new-key" => {
            bail!("{command}: this state folder has no account on storage servers (azdrive cloud signup --storage)")
        }
        "lockdown" => account::cmd_lockdown(&settings, net, args),
        "lockdown-cancel" => account::cmd_lockdown_cancel(&settings, net, args),
        "restore" => account::cmd_restore(&settings, net, args),
        "restore-status" => account::cmd_restore_status(&settings, net, args),
        "gc" => account::cmd_gc(&settings, net, args),
        "operator" => operator::cmd_operator(&settings, net, args),
        "help" => Ok((json!({"ok": true, "usage": USAGE}), USAGE.to_string())),
        other => bail!("unknown command {other:?} (azdrive cloud help)"),
    }
}

/// Why a command did not do its work: `why` in its JSON. A script can tell a device that was taken out from a
/// line that is broken without reading the sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Why {
    /// The storage takes nothing from this device any more: it was taken out, or everything was locked. Another
    /// try does not help.
    SignedOut,
    /// A pass of the sync has done a part of its work.
    #[cfg_attr(not(all(feature = "encryption", feature = "test-hooks")), allow(dead_code))]
    Unfinished,
    Other,
}

impl Why {
    fn of(e: &anyhow::Error) -> Why {
        let signed_out = e
            .chain()
            .any(|cause| cause.downcast_ref::<CloudError>().is_some_and(CloudError::is_sign_in) || is_out_of_the_account(cause));
        if signed_out {
            Why::SignedOut
        } else {
            Why::Other
        }
    }
}

/// Whether the storage servers have said that this computer is signed out.
#[cfg(feature = "encryption")]
fn is_out_of_the_account(cause: &(dyn std::error::Error + 'static)) -> bool {
    use azcloud_kit::devices::Fault;
    matches!(cause.downcast_ref::<Fault>(), Some(Fault::SignedOut(_)))
}

#[cfg(not(feature = "encryption"))]
fn is_out_of_the_account(_cause: &(dyn std::error::Error + 'static)) -> bool {
    false
}

/// The error as printed: its chain, and what to do when the storage does not know this device any more.
fn error_text(e: &anyhow::Error, why: Why) -> String {
    match why {
        Why::SignedOut => {
            format!("{e:#}; this device must join the drive again (azdrive cloud join)")
        }
        Why::Unfinished | Why::Other => format!("{e:#}"),
    }
}

/// The network of this run: HTTPS always (one client: every bucket and token server call shares its
/// connections), and no iroh.
fn net_on(args: &Args) -> Result<Net> {
    // The shared config's trusted roots; a root it names that cannot be read stops the run rather
    // than trust more than the user asked for.
    let settings = Settings::from_process(&args.flags(), &os_dirs());
    let named = |why| anyhow::anyhow!("the trusted roots: {why}");
    let trust = settings.trust.map_err(named)?;
    let roots = trust.certificates_pem().map_err(named)?;
    let blocked = azlin_tls::trust::Blocked::keys_of(&trust.distrusted).map_err(named)?;
    let https = HttpsTransport::trusting(HTTPS_TIMEOUT, Some(&roots), blocked)?;
    let base = https.clone();
    let transports: TransportFactory =
        Arc::new(move || Box::new(https.clone()) as Box<dyn Transport>);
    let of_operator = Box::new(move |operator: &OperatorTrust| -> TransportFactory {
        let https = base.for_operator(operator);
        Arc::new(move || Box::new(https.clone()) as Box<dyn Transport>)
    });
    Ok(Net {
        transports,
        dialer: None,
        of_operator,
    })
}

/// Runs `azdrive cloud` with the arguments after `cloud` and returns its exit code: 0 ok, 1 failed,
/// 2 usage. The answer goes to standard output, a failure to standard error.
#[must_use]
pub fn run(argv: &[String]) -> i32 {
    // Every request to the Azlin services says which app and contract sent it. The name is the one
    // the command line has always had: the services know it.
    if let Some(hello) = azcloud_kit::hello::of_app("azcloud", env!("CARGO_PKG_VERSION")) {
        azcloud_kit::hello::announce(hello);
    }
    let args = match Args::parse(argv) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("azdrive cloud: {e}\n\n{USAGE}");
            return 2;
        }
    };
    if args.on("--help") || args.on("-h") || args.positional.is_empty() {
        print!("{USAGE}");
        return 0;
    }
    let json_mode = args.on("--json");
    match net_on(&args).and_then(|net| run_verb(&args, &net)) {
        Ok((value, text)) => {
            let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(true);
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).unwrap_or_default()
                );
            } else {
                print!("{text}");
            }
            // A command that says its own exit code (sync: 3 a held mass delete, 2 refused).
            match value.get("exit").and_then(Value::as_u64) {
                Some(code) => i32::from(u8::try_from(code).unwrap_or(1)),
                None if ok => 0,
                None => 1,
            }
        }
        Err(e) => {
            let why = Why::of(&e);
            let text = error_text(&e, why);
            if json_mode {
                println!("{}", json!({"ok": false, "why": why, "error": text}));
            }
            eprintln!("azdrive cloud: {text}");
            1
        }
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;

#[cfg(test)]
#[path = "spec_test.rs"]
mod spec_test;

//! The account of this device: what `config` reports, `signup`, the join codes (`invite`, `join`),
//! `status`, `info`, `refresh`, `transport`, the lockdown, the restores and the garbage collection of a
//! drive. Everything but the transports is azlin-cloud-kit's: the account, the state folder, the
//! settings, the bucket, the sync, the links.

use std::io::Read;

use anyhow::{anyhow, bail, Context, Result};
use azcloud_kit::{
    account::{Account, AccountFile, JoinCode},
    settings::Settings,
    share,
    state::{write_atomic, StateDir, ACCOUNT_FILE},
    sync,
    transport::CloudDrive,
};
use azul_appkit_config::azlin_config::Endpoint;
use azul_storage::footprint::Allow;
use serde_json::json;

#[cfg(feature = "encryption")]
use super::keys::{give_recovery_code, prepare_code_file, recovery_code_argument};
use super::{
    args::Args,
    operator::{way_of_code, way_of_drive, way_of_signup},
    Net, Output,
};

pub(super) fn rfc3339(unix: i64) -> String {
    if unix <= 0 {
        String::from("never (a long-lived key)")
    } else {
        azcloud_kit::rfc3339(unix)
    }
}

/// The state folder of this device. Its secrets file takes a drive's keys only when
/// `--allow-plain-secrets` was given (AZ-K7): the command line cannot reach the OS keyring.
pub(super) fn open_state(settings: &Settings, args: &Args) -> Result<StateDir> {
    let allow = if args.on("--allow-plain-secrets") {
        Allow::PlainSecrets
    } else {
        Allow::Nothing
    };
    Ok(StateDir::open(settings.state_path()?)?.allowing_plain_secrets(allow))
}

/// The account of this device's state folder, its credentials renewed when
/// they are due (unless `--no-refresh`).
pub(super) fn open_account(settings: &Settings, net: &Net, args: &Args) -> Result<Account> {
    let state = open_state(settings, args)?;
    let way = way_of_drive(settings, net, &state, args.value("--drive"))?;
    let mut account =
        Account::open(&state, &way.token_url, way.transports, args.value("--drive"))?;
    if !args.on("--no-refresh") {
        account.ensure_fresh()?;
    }
    Ok(account)
}

pub(super) fn open_drive(settings: &Settings, net: &Net, account: &Account, args: &Args) -> Result<CloudDrive> {
    let drive = CloudDrive::open(account, settings, net.dialer.clone())?;
    if let Some(parallel) = args.number::<usize>("--parallel")? {
        drive.set_parallel(parallel);
    }
    Ok(drive)
}

pub(super) fn token_note(account: &Account) -> Option<String> {
    account.token_url_moved().map(|(drive, now)| {
        format!("this drive came from the token server {drive}; this run is configured with {now}")
    })
}

pub(super) fn cmd_config(settings: &Settings) -> Result<Output> {
    // Read-only: no state folder is made for a question.
    let record = settings
        .state_dir
        .path
        .as_deref()
        .and_then(|dir| AccountFile::load(&dir.join(ACCOUNT_FILE)).ok())
        .and_then(|file| file.get(None).cloned());
    let (mut value, mut text) = settings.report(record.as_ref().map(|r| r.endpoint.as_str()));
    if let Some(r) = &record {
        value["drive"] = json!({"id": r.id, "bucket": r.bucket, "endpoint": r.endpoint,
                                "token_url": r.token_url});
        text.push_str(&format!(
            "drive      {} (bucket {}) from {}\n",
            r.id, r.bucket, r.token_url
        ));
    }
    // The command line reaches no keyring: say where the drive token and the credentials are.
    let secrets = settings.state_dir.path.as_deref().map(|dir| dir.join(azcloud_kit::state::SECRETS_FILE));
    if let Some(file) = secrets.filter(|file| file.is_file()) {
        value["secrets"] = json!({"in": "file", "path": file.display().to_string()});
        text.push_str(&format!(
            "secrets    in a file that every program of this user can read: {}\n",
            file.display()
        ));
    }
    Ok((value, text))
}

pub(super) fn cmd_signup(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    // Before the first call of the token server (X-DELTA-KEYS2-4): a path that cannot be written
    // stops the command while no drive was made.
    #[cfg(feature = "encryption")]
    let code_file = prepare_code_file(args.path("--recovery-out"))?;
    let state = open_state(settings, args)?;
    let device = state.device(args.value("--device-name"))?;
    let tier = args.value("--tier").unwrap_or("100GB");
    let name = args.value("--name").unwrap_or("Azlin Storage");
    let way = way_of_signup(settings, net, &state, args)?;
    let token_url = way.token_url.as_str();
    let token_source = match &way.operator {
        Some(_) => String::from("the operator's card"),
        None => settings.endpoints.get(Endpoint::Token).source.label(),
    };
    // Encrypted as it is made: the keys reach the bucket where this run's S3 endpoint says. A
    // build without encryption makes no drive (the kit refuses, saying why).
    #[cfg(feature = "encryption")]
    let (account, recovery) = {
        let secrets = state.secrets();
        let keys = azcloud_kit::encryption::NewKeys {
            keyring: &secrets,
            s3_endpoint: settings.endpoints.url(Endpoint::S3),
            kdf: azul_storage::crypto::keys::RecoveryKdf::fresh()?,
        };
        Account::signup(&state, token_url, way.transports.clone(), tier, name, keys)?
    };
    #[cfg(not(feature = "encryption"))]
    let account = Account::signup(&state, token_url, way.transports.clone(), tier, name)?;
    let r = account.record();
    #[allow(unused_mut)]
    let mut value = json!({
        "ok": true, "drive": r.id, "bucket": r.bucket, "endpoint": r.endpoint, "tier": r.tier,
        "token_url": token_url, "token_url_source": token_source,
        "expires_at": rfc3339(r.expires_at), "nodes": r.nodes.len(), "device": device.name,
        "state_dir": state.path().display().to_string(), "operator": way.json(),
    });
    #[allow(unused_mut)]
    let mut text = format!(
        "{}signed up: drive {} (bucket {}, {}) at {}\ntoken server {} ({token_source}); \
         credentials until {}; {} nodes\nthis device: {}; state in {}\n",
        way.line(),
        r.id,
        r.bucket,
        r.tier.as_deref().unwrap_or("?"),
        r.endpoint,
        token_url,
        rfc3339(r.expires_at),
        r.nodes.len(),
        device.name,
        state.path().display()
    );
    #[cfg(feature = "encryption")]
    {
        value["encrypted"] = json!(true);
        text.push_str("The drive is encrypted on this device.\n");
        give_recovery_code(&recovery, code_file.as_ref(), &mut value, &mut text);
    }
    Ok((value, text))
}

pub(super) fn cmd_invite(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let account = open_account(settings, net, args)?;
    // An encrypted drive's code carries its key, sealed for the joining device (once).
    #[cfg(feature = "encryption")]
    let code = {
        let account = account.with_s3_endpoint(settings.endpoints.url(Endpoint::S3));
        account.invite_with_key(args.value("--member"), &account.state().secrets())?
    };
    #[cfg(not(feature = "encryption"))]
    let code = account.invite(args.value("--member"))?;
    let carries_key = code.key_seal.is_some();
    let key_note = if carries_key {
        "\nit also carries the drive key: the other device reads the drive's files"
    } else {
        ""
    };
    let encoded = code.encode();
    match args.path("--out") {
        Some(path) => {
            write_atomic(&path, format!("{encoded}\n").as_bytes(), true)
                .with_context(|| format!("{}", path.display()))?;
            let value = json!({"ok": true, "member": code.member, "drive": code.drive_id,
                               "code_file": path.display().to_string(),
                               "carries_key": carries_key});
            let text = format!(
                "a join code for member {} is in {} (readable by you only): on the other device, \
                 azdrive cloud join --code-file <it>{key_note}\n",
                code.member,
                path.display()
            );
            Ok((value, text))
        }
        None => {
            let value = json!({"ok": true, "member": code.member, "drive": code.drive_id,
                               "code": encoded, "carries_key": carries_key});
            let text = format!(
                "{encoded}\n(a secret: whoever has it joins the drive once; azdrive cloud join --code-file \
                 <file>, or azdrive cloud join - and paste it){key_note}\n"
            );
            Ok((value, text))
        }
    }
}

/// A code from `--code-file F` or `-` (stdin), never from the command line itself: a join code
/// (it carries a drive token) and a recovery code (it opens the drive) in the arguments are
/// visible to every program that lists processes and stay in the shell's history (AZ-K16).
/// `what` names it in errors ("join", "recovery"), `command` in the usage.
pub(super) fn code_argument(args: &Args, what: &str, command: &str) -> Result<String> {
    Ok(
        match (
            args.path("--code-file"),
            args.rest().first().map(String::as_str),
        ) {
            (Some(path), _) => std::fs::read_to_string(&path)
                .with_context(|| format!("the {what} code file {}", path.display()))?,
            (None, Some("-")) => {
                let mut text = String::new();
                std::io::stdin().read_to_string(&mut text)?;
                text
            }
            (None, Some(_)) => bail!(
                "the {what} code is a secret: a code on the command line shows in ps and in the \
                 shell's history. azdrive cloud {command} --code-file <file>, or azdrive cloud {command} - \
                 (stdin)"
            ),
            (None, None) => bail!("azdrive cloud {command} --code-file <file> | - (stdin)"),
        },
    )
}

pub(super) fn cmd_join(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let text = code_argument(args, "join", "join")?;
    let code = JoinCode::decode(&text)?;
    let state = open_state(settings, args)?;
    let device = state.device(args.value("--device-name"))?;
    let way = way_of_code(settings, net, &state, &code)?;
    let token_url = way.token_url.as_str();
    // Before the code is spent: a keyring that keeps no key refuses the code's key afterwards, and
    // a retry presents a token that was rotated already (X-DELTA-AZDRIVE-KEYS-25).
    #[cfg(feature = "encryption")]
    Account::check_join_key_can_be_kept(&code, &state.secrets())?;
    let account = Account::join(&state, token_url, way.transports.clone(), &code)?;
    // The drive key, when the code carries it: this device enrols itself (once).
    #[cfg(feature = "encryption")]
    let account = account.with_s3_endpoint(settings.endpoints.url(Endpoint::S3));
    #[cfg(feature = "encryption")]
    let adopted = account.adopt_join_key_reporting(&code, &account.state().secrets())?;
    #[cfg(feature = "encryption")]
    let got_key = adopted.is_some();
    // The device has the key; an invite that could not be deleted is said, not a failure.
    #[cfg(feature = "encryption")]
    let invite_left = adopted
        .and_then(|adopted| adopted.invite_left)
        .map(|why| why.to_string());
    #[cfg(not(feature = "encryption"))]
    let got_key = false;
    #[cfg(not(feature = "encryption"))]
    let invite_left: Option<String> = None;
    let key_note = match (code.key_seal.is_some(), got_key) {
        (_, true) => "the drive key came with the code: this device reads the drive's files\n",
        (true, false) => {
            "the code carries the drive key, and this azdrive was built without the feature \
             `encryption`: the key was left for a build that has it\n"
        }
        (false, false) => "",
    };
    let invite_note = invite_left
        .as_deref()
        .map(|why| {
            format!(
                "warning: the join code's key could not be deleted from the drive ({why}): the \
                 code still opens the drive key until the keys are changed (azdrive cloud rotate)\n"
            )
        })
        .unwrap_or_default();
    let r = account.record();
    let moved =
        (code.token_url.trim_end_matches('/') != token_url.trim_end_matches('/')).then(|| {
            format!(
                "the code came from {}, this device asked {token_url}",
                code.token_url
            )
        });
    let value = json!({"ok": true, "drive": r.id, "bucket": r.bucket, "member": r.member,
                       "device": device.name, "note": moved, "drive_key": got_key,
                       "invite_left": invite_left, "operator": way.json()});
    let text = format!(
        "{}joined drive {} (bucket {}) as member {}; this device: {}\n{}{key_note}{invite_note}",
        way.line(),
        r.id,
        r.bucket,
        r.member,
        device.name,
        moved.map(|m| format!("note: {m}\n")).unwrap_or_default()
    );
    Ok((value, text))
}

pub(super) fn cmd_status(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let state = open_state(settings, args)?;
    let way = way_of_drive(settings, net, &state, args.value("--drive"))?;
    let account =
        Account::open(&state, &way.token_url, way.transports.clone(), args.value("--drive"))?;
    let r = account.record();
    let s3 = match settings.endpoints.url(Endpoint::S3) {
        Some(url) => format!(
            "{url} ({})",
            settings.endpoints.get(Endpoint::S3).source.label()
        ),
        None => format!("{} (the drive's grant)", r.endpoint),
    };
    let due = account.needs_refresh(azcloud_kit::now());
    let note = token_note(&account);
    let value = json!({
        "ok": true, "drive": r.id, "name": r.name, "bucket": r.bucket, "member": r.member,
        "s3": s3, "token_url": account.token_url(), "drive_token_url": r.token_url,
        "expires_at": rfc3339(r.expires_at), "refresh_due": due,
        "refreshed_at": rfc3339(r.refreshed_at), "nodes": r.nodes, "failover": r.failover,
        "read_only": r.read_only, "quota_bytes": r.quota_bytes, "note": note,
        "operator": way.json(),
    });
    let mut text = format!(
        "{}drive {} \"{}\" (bucket {}), member {}\nS3 {s3}\ncredentials until {}{}\nnodes:\n",
        way.line(),
        r.id,
        r.name,
        r.bucket,
        r.member,
        rfc3339(r.expires_at),
        if due {
            " (renewed at the next command)"
        } else {
            ""
        }
    );
    for node in &r.nodes {
        text.push_str(&format!(
            "  {} {} ready={}\n",
            node["name"].as_str().unwrap_or("?"),
            node["url"].as_str().unwrap_or("?"),
            node["ready"]
        ));
    }
    if let Some(note) = note {
        text.push_str(&format!("note: {note}\n"));
    }
    Ok((value, text))
}

pub(super) fn cmd_info(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let account = open_account(settings, net, args)?;
    let mut info = account.info()?;
    let text = format!("{}\n", serde_json::to_string_pretty(&info)?);
    info["ok"] = json!(true);
    Ok((info, text))
}

pub(super) fn cmd_refresh(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let state = open_state(settings, args)?;
    let way = way_of_drive(settings, net, &state, args.value("--drive"))?;
    let mut account =
        Account::open(&state, &way.token_url, way.transports, args.value("--drive"))?;
    account.refresh()?;
    let r = account.record();
    let value = json!({"ok": true, "drive": r.id, "expires_at": rfc3339(r.expires_at),
                       "nodes": r.nodes.len(), "failover": r.failover});
    let text = format!(
        "new credentials for {} until {}; {} nodes\n",
        r.id,
        rfc3339(r.expires_at),
        r.nodes.len()
    );
    Ok((value, text))
}

pub(super) fn cmd_transport(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let account = open_account(settings, net, args)?;
    let drive = open_drive(settings, net, &account, args)?;
    let report = drive.transport();
    drive.close();
    let mut value = serde_json::to_value(&report)?;
    value["ok"] = json!(true);
    let target = report
        .iroh_target
        .as_ref()
        .map(|t| {
            format!(
                "{}{} ({})",
                t.id,
                if t.addrs.is_empty() {
                    String::new()
                } else {
                    format!(" at {}", t.addrs.join(", "))
                },
                t.source
            )
        })
        .unwrap_or_else(|| String::from("none"));
    let text = format!(
        "transport {:?} (asked: {})\nwhy: {}\niroh in this build: {}\niroh node: {target}\nrelay: \
         {}\nS3 endpoint: {} ({})\n",
        report.lane,
        report.preference.name(),
        report.reason,
        report.iroh_built,
        report.relay.as_deref().unwrap_or("-"),
        report.endpoint,
        report.endpoint_source
    );
    Ok((value, text))
}

/// `sync` and `share` of the command line: refused. Both stored plaintext in the bucket
/// (the folder's files, a presigned link to a file in the clear), and an Azlin drive is
/// encrypted, always: AzDrive's sync and Share go through the encryption, these do not yet.
pub(super) fn cmd_not_through_the_encryption(command: &str) -> Result<Output> {
    bail!(
        "{command} of the command line does not go through the encryption yet (AzDrive's sync and \
         Share do): an Azlin drive is encrypted, so nothing here stores its files in the clear"
    )
}

pub(super) fn cmd_lockdown(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    if !args.on("--yes") {
        bail!(
            "a lockdown revokes every other device, key and public link of the drive at once; \
             run again with --yes"
        );
    }
    if args.on("--erase") {
        bail!("--erase is for an account on storage servers. This drive cannot order its devices to delete files. Nothing was done");
    }
    let mut account = open_account(settings, net, args)?;
    let value = share::lockdown(&mut account)?;
    let text = format!(
        "locked down: {}; this device continues with new credentials, every other one must join \
         again\n",
        account.record().id
    );
    Ok((value, text))
}

/// F12, "the recovery code always wins": a recovery-key lockdown is cancelled with the
/// recovery code (its key signs; this device's token alone cancels nothing).
#[cfg(feature = "encryption")]
pub(super) fn cmd_lockdown_cancel(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let code = recovery_code_argument(args, "lockdown-cancel")?;
    let account = open_account(settings, net, args)?;
    let mut value = share::lockdown_cancel(&account, code.as_bytes())?;
    if !value.is_object() {
        value = json!({});
    }
    value["ok"] = json!(true);
    Ok((value, String::from("the pending lockdown was cancelled\n")))
}

#[cfg(not(feature = "encryption"))]
pub(super) fn cmd_lockdown_cancel(_settings: &Settings, _net: &Net, _args: &Args) -> Result<Output> {
    bail!(
        "a lockdown is cancelled with the drive's recovery code, which this azdrive (built \
         without the encryption feature) cannot read"
    )
}

pub(super) fn cmd_restore(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let prefix = args
        .rest()
        .first()
        .ok_or_else(|| anyhow!("azdrive cloud restore <prefix> --as-of <RFC 3339>"))?;
    let as_of = args
        .value("--as-of")
        .ok_or_else(|| anyhow!("azdrive cloud restore <prefix> --as-of <RFC 3339>"))?;
    let account = open_account(settings, net, args)?;
    let mut value = share::restore(&account, prefix, as_of)?;
    let text = format!(
        "restore of {prefix:?} as of {as_of} queued: {} (azdrive cloud restore-status <it>)\n",
        value["request_id"].as_str().unwrap_or("?")
    );
    value["ok"] = json!(true);
    Ok((value, text))
}

pub(super) fn cmd_restore_status(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let id = args
        .rest()
        .first()
        .ok_or_else(|| anyhow!("azdrive cloud restore-status <request id>"))?;
    let account = open_account(settings, net, args)?;
    let mut value = share::restore_status(&account, id)?;
    let text = format!("{}\n", serde_json::to_string_pretty(&value)?);
    value["ok"] = json!(true);
    Ok((value, text))
}

pub(super) fn cmd_gc(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let prefixes: Vec<String> = if args.on("--azlin") {
        vec![sync::DATA_PREFIX.to_string(), sync::HOME_PREFIX.to_string()]
    } else {
        vec![args
            .rest()
            .first()
            .cloned()
            .ok_or_else(|| anyhow!("azdrive cloud gc <prefix> | gc --azlin"))?]
    };
    let grace = args.number::<i64>("--grace-hours")?.unwrap_or(24) * 3600;
    let account = open_account(settings, net, args)?;
    let drive = open_drive(settings, net, &account, args)?;
    let mut reports = Vec::new();
    let mut text = String::new();
    for prefix in prefixes {
        let report = match sync::collect_garbage(&drive, &prefix, grace, args.on("--dry-run")) {
            Ok(report) => report,
            Err(e) => {
                drive.close();
                return Err(e.into());
            }
        };
        text.push_str(&format!(
            "{}: {} blobs, {} named by the index, {} too young, {} {} ({} bytes)\n",
            report.prefix,
            report.blobs,
            report.referenced,
            report.kept_young,
            if report.dry_run {
                "would be deleted"
            } else {
                "deleted"
            },
            report.deleted,
            report.bytes_freed
        ));
        reports.push(report);
    }
    drive.close();
    Ok((json!({"ok": true, "reports": reports}), text))
}

#[cfg(test)]
#[path = "account_test.rs"]
mod account_test;

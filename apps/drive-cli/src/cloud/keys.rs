//! The keys of an encrypted drive: `encryption`, `encrypt`, `unlock`, `recover`, `rotate`,
//! `reencrypt`, `packs`, `leaving`, `mail-drop`, `git-remote`, and the recovery code every one of them that
//! makes one shows once. The whole module is the feature `encryption`.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use azcloud_kit::state::OutFile;
use serde_json::{json, Value};

use azcloud_kit::{account::Account, settings::Settings};

use super::{
    account::code_argument,
    args::Args,
    files::{announced_restore, encrypted_account, encrypted_drive, index_provider},
    Net, Output,
};

/// Makes the file the new recovery code is to go into ([`OutFile`]) before anything else of the
/// command happens: `None` without a path; an error when the path cannot be written - with nothing
/// done yet (X-DELTA-KEYS2-4).
pub(super) fn prepare_code_file(path: Option<PathBuf>) -> Result<Option<OutFile>> {
    path.map(|path| OutFile::prepare(&path).with_context(|| format!("{}", path.display())))
        .transpose()
}

/// A new recovery code for the user, shown once: into the file `out` (readable by the user
/// only) when there is one, else into the JSON and the text. A file that cannot be written does not
/// lose the code - it exists nowhere else, and the old one is dead: it is shown in the JSON and
/// the text as without a file, with the file's error as the warning beside it.
pub(super) fn give_recovery_code(
    code: &azul_storage::crypto::keys::RecoveryCode,
    out: Option<&OutFile>,
    value: &mut Value,
    text: &mut String,
) {
    let code = code.to_text();
    let show = |value: &mut Value, text: &mut String| {
        value["recovery_code"] = json!(code.as_str());
        text.push_str(&format!(
            "RECOVERY CODE (shown once, stored nowhere: write it down and keep it apart from \
             this computer; Azlin cannot reset it):\n\n    {}\n\n",
            code.as_str()
        ));
    };
    match out {
        Some(file) => match file.write(format!("{}\n", code.as_str()).as_bytes()) {
            Ok(()) => {
                value["recovery_code_file"] = json!(file.path().display().to_string());
                text.push_str(&format!(
                    "Its RECOVERY CODE is in {} (readable by you only): print it or write it down, \
                     keep it apart from this computer, then delete the file. Azlin cannot reset it.\n",
                    file.path().display()
                ));
            }
            Err(e) => {
                value["recovery_code_file_error"] =
                    json!(format!("{}: {e}", file.path().display()));
                text.push_str(&format!(
                    "warning: the recovery code could not be written to {}: {e}. It is shown here \
                     instead.\n",
                    file.path().display()
                ));
                show(value, text);
            }
        },
        None => show(value, text),
    }
}

/// The recovery code from the command line ([`code_argument`]).
pub(super) fn recovery_code_argument(
    args: &Args,
    command: &str,
) -> Result<azul_storage::crypto::keys::RecoveryCode> {
    let text = azul_storage::crypto::Zeroizing::new(code_argument(args, "recovery", command)?);
    azul_storage::crypto::keys::RecoveryCode::parse(&text)
        .ok_or_else(|| anyhow!("that is not a recovery code (26 letters and digits, in groups)"))
}

pub(super) fn cmd_encryption(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    use azul_storage::trust::{EncState, Via, Why};
    let account = encrypted_account(settings, net, args)?;
    let state = account.encryption_state(&account.state().secrets())?;
    let id = account.record().id.clone();
    let (name, encrypted, here) = match state {
        EncState::Encrypted {
            via: Via::KeyInKeyring,
            ..
        } => ("encrypted", true, true),
        EncState::Encrypted { .. } => ("locked", true, false),
        EncState::SetupPending => ("setup_pending", false, false),
        EncState::Unencrypted(Why::New) => ("new", false, false),
        EncState::Unencrypted(Why::HiddenOrAbsent) => ("not_encrypted", false, false),
        EncState::Undecided => ("undecided", false, false),
    };
    let value = json!({"ok": true, "drive": id, "state": name, "encrypted": encrypted,
                       "key_here": here});
    let text = match state {
        EncState::Encrypted {
            via: Via::KeyInKeyring,
            ..
        } => format!("drive {id} is encrypted; this device keeps its key\n"),
        EncState::Encrypted { .. } => format!(
            "drive {id} is encrypted; this device has no key: azdrive cloud unlock, a join code from a \
             device that has it, or azdrive cloud recover --code-file <file>\n"
        ),
        EncState::SetupPending => format!(
            "drive {id}: a setup of this device stopped halfway; azdrive cloud encrypt --yes finishes it\n"
        ),
        EncState::Unencrypted(Why::New) => {
            format!("drive {id} is new and not encrypted yet (azdrive cloud encrypt --yes)\n")
        }
        EncState::Unencrypted(Why::HiddenOrAbsent) | EncState::Undecided => format!(
            "drive {id} is not encrypted - or its storage hides its key files, which cannot be \
             told apart from here: no command reads or writes it until it is (azdrive cloud encrypt \
             --yes)\n"
        ),
    };
    Ok((value, text))
}

pub(super) fn cmd_encrypt(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    if !args.on("--yes") {
        bail!(
            "azdrive cloud encrypt --yes [--out F]: the drive's keys are made here and its recovery \
             code is shown ONCE (Azlin cannot reset it). The files commands (up, down, ls, rm) \
             go through the encryption afterwards. Files already in the drive stay as they are \
             (AzDrive's \"Encrypt this drive\" moves them)"
        );
    }
    // Before the first call of the token server or the bucket (X-DELTA-KEYS2-4).
    let code_file = prepare_code_file(args.path("--out"))?;
    let account = encrypted_account(settings, net, args)?;
    let kdf = azul_storage::crypto::keys::RecoveryKdf::fresh()?;
    let code = account.setup_encryption(&account.state().secrets(), kdf)?;
    let id = account.record().id.clone();
    let mut value = json!({"ok": true, "drive": id, "encrypted": true});
    let mut text = format!("drive {id} is encrypted from this device.\n");
    give_recovery_code(&code, code_file.as_ref(), &mut value, &mut text);
    Ok((value, text))
}

pub(super) fn cmd_unlock(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let account = encrypted_account(settings, net, args)?;
    let id = account.record().id.clone();
    if account.unlock_key(&account.state().secrets())?.is_none() {
        bail!(
            "this device has no key for drive {id}: a join code from a device that has it \
             (azdrive cloud invite there), or azdrive cloud recover --code-file <file>"
        );
    }
    let value = json!({"ok": true, "drive": id, "key_here": true});
    Ok((value, format!("the key of drive {id} is on this device\n")))
}

pub(super) fn cmd_recover(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let code = recovery_code_argument(args, "recover")?;
    let account = encrypted_account(settings, net, args)?;
    account.recover_key(&code, &account.state().secrets())?;
    let id = account.record().id.clone();
    let value = json!({"ok": true, "drive": id, "key_here": true});
    Ok((
        value,
        format!("the recovery code opened drive {id}: its key is on this device\n"),
    ))
}

/// git's remote helper for this account's drive: `git clone azlin::drive://<drive id>` runs
/// azlin-storage's `git-remote-azlin`, which hands the URL here as `azdrive cloud --drive <id>
/// git-remote <remote> <url>`. The drive index in the drive's bucket is served over this
/// run's signed S3 requests, with the key this device keeps. stdin and stdout belong to git's
/// protocol, so the command prints nothing else (errors go to stderr).
pub(super) fn cmd_git_remote(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let account = encrypted_account(settings, net, args)?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    account.serve_git_remote(
        &account.state().secrets(),
        stdin.lock(),
        stdout.lock(),
        &mut azul_storage::meta::git::index_pack,
    )?;
    Ok((json!({"ok": true}), String::new()))
}

pub(super) fn cmd_rotate(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    if !args.on("--yes") {
        bail!(
            "azdrive cloud rotate --yes [--out F]: locks the drive down (every other device, key and \
             link loses access at once; the other devices join again with new codes), then makes \
             a new drive key and a new RECOVERY CODE, shown once. Then run azdrive cloud reencrypt"
        );
    }
    // Before the lockdown and the first write of the bucket (X-DELTA-KEYS2-4): the old code is dead
    // once the new wrap is in, and a path that cannot be written must not find that out then.
    let code_file = prepare_code_file(args.path("--out"))?;
    let mut account = encrypted_account(settings, net, args)?;
    let device = account.state().device(args.value("--device-name"))?;
    let provider = index_provider(account.state(), &device.name, announced_restore(account.record().restore.clone()));
    let keyring = account.state().secrets();
    let kdf = azul_storage::crypto::keys::RecoveryKdf::fresh()?;
    let rotated = account.rotate_drive_key(&keyring, provider.as_ref(), kdf)?;
    let id = account.record().id.clone();
    let drop = rotated.drop_key.map(|k| k.to_hex());
    let mut value = json!({"ok": true, "drive": id, "rotated": true,
                           "rewrapped": rotated.rewrapped,
                           "members_removed": rotated.members_removed,
                           "codes_removed": rotated.codes_removed,
                           "shares_revoked": rotated.shares_revoked,
                           "left_over": rotated.left_over,
                           "drop_public_key": drop});
    let mut text = format!(
        "drive {id} is locked down and has a new key ({} files re-wrapped; {} other devices and \
         invites removed, {} further recovery codes removed, {} shares revoked).\n",
        rotated.rewrapped, rotated.members_removed, rotated.codes_removed, rotated.shares_revoked
    );
    text.push_str("The drive has a NEW recovery code; the old one opens nothing.\n");
    if !rotated.left_over.is_empty() {
        // The rotation is done; what it could not clean up afterwards is said, not hidden.
        text.push_str(&format!(
            "warning: the rotation is done, and {} of its leftovers could not be removed: {}\n",
            rotated.left_over.len(),
            rotated.left_over.join("; ")
        ));
    }
    give_recovery_code(&rotated.recovery_code, code_file.as_ref(), &mut value, &mut text);
    if let Some(drop) = drop {
        text.push_str(&format!(
            "Incoming mail has a new drop key: azdrive cloud mail-drop sets it on your mail Worker \
             ({drop}).\n"
        ));
    }
    text.push_str(
        "Recommended after a compromise: azdrive cloud reencrypt (every file into a new object, so the \
         files as they are now no longer open with the old key; the older versions and the trash \
         of a drive that keeps its history do, until they expire).\n",
    );
    Ok((value, text))
}

/// Whether `azdrive cloud reencrypt` also erases the old versions (X-DELTA-SYNC6-3). The erase cannot be
/// taken back - the history before it is gone - so it takes both words, as every destructive command
/// here does: `--erase-old-versions` alone is refused and says what it would do.
pub(super) fn erase_old_versions_asked(args: &Args) -> Result<bool> {
    match (args.on("--erase-old-versions"), args.on("--yes")) {
        (false, _) => Ok(false),
        (true, true) => Ok(true),
        (true, false) => bail!(
            "azdrive cloud reencrypt --erase-old-versions --yes: once every file is in a new object, \
             erases the old versions too - the objects the old drive key still opens - for good; \
             they cannot be restored afterwards. Without it they stay restorable until the \
             history's retention is over"
        ),
    }
}

pub(super) fn cmd_reencrypt(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    // Before anything is read or written: the words are checked first.
    let erase = erase_old_versions_asked(args)?;
    let account = encrypted_account(settings, net, args)?;
    let device = account.state().device(args.value("--device-name"))?;
    let provider = index_provider(account.state(), &device.name, announced_restore(account.record().restore.clone()));
    let keyring = account.state().secrets();
    let on_the_account = OnTheAccount {
        account: &account,
        keyring: &keyring,
        provider: provider.as_ref(),
    };
    let (state, done, erased) =
        reencrypt_sequence(&on_the_account, erase, azul_storage::time::now_unix())?;
    Ok(reencrypt_output(&account.record().id, done, &state, erased))
}

/// What the order of `azdrive cloud reencrypt` needs of an account: the pass, and the erase after it.
pub(super) trait Reencrypting {
    /// "Re-encrypt everything" into `state`; whether every file is done.
    fn pass(&self, state: &mut azul_storage::rotation::ReencryptState) -> Result<bool>;
    /// The erase of the old versions on `state`'s word: the report, or the sentence of the refusal.
    fn erase(
        &self,
        state: &azul_storage::rotation::ReencryptState,
    ) -> std::result::Result<azul_storage::meta::reclaim::ReclaimReport, String>;
}

/// The drive of the command: its account, this device's keyring, the drive index.
pub(super) struct OnTheAccount<'a, K: azul_storage::keyring::KeyringStore> {
    account: &'a Account,
    keyring: &'a K,
    provider: &'a dyn azcloud_kit::encryption::IndexProvider,
}

impl<K: azul_storage::keyring::KeyringStore> Reencrypting for OnTheAccount<'_, K> {
    fn pass(&self, state: &mut azul_storage::rotation::ReencryptState) -> Result<bool> {
        Ok(self
            .account
            .reencrypt(self.keyring, self.provider, state, &mut |_| Ok(()), &|| {
                false
            })?)
    }

    fn erase(
        &self,
        state: &azul_storage::rotation::ReencryptState,
    ) -> std::result::Result<azul_storage::meta::reclaim::ReclaimReport, String> {
        self.account
            .erase_old_versions(self.keyring, self.provider, state)
            .map_err(|refused| refused.to_string())
    }
}

/// The order of `azdrive cloud reencrypt` (X-DELTA-SYNC7-5): the confirmation is recorded FIRST when the user
/// asked for the erase - what the pass replaces after the click is what the erase is for, and the erase
/// takes only what was confirmed - then the pass; the erase is asked only when the pass is over (a stopped
/// pass erases nothing), and the kit's one licence ([`ReencryptState::erase_licence`]: the confirmation, the
/// end of the pass, no file left that could not be read) decides whether anything is erased: what it
/// refuses is the answer, said after the pass's own line (X-DELTA-SYNC7-2). The state, whether the pass is
/// over, and what became of the erase when it was asked.
pub(super) fn reencrypt_sequence(
    run: &dyn Reencrypting,
    erase: bool,
    now: u64,
) -> Result<(
    azul_storage::rotation::ReencryptState,
    bool,
    Option<std::result::Result<azul_storage::meta::reclaim::ReclaimReport, String>>,
)> {
    let mut state = azul_storage::rotation::ReencryptState::new(now);
    if erase {
        state.confirm_purge(now);
    }
    let done = run.pass(&mut state)?;
    let erased = (erase && done).then(|| run.erase(&state));
    Ok((state, done, erased))
}

/// What `azdrive cloud reencrypt` prints, in the order it happened (X-DELTA-SYNC7-2): the pass's own line
/// first - the files in new objects and how many it could not read - and only then what became of the
/// erase of the old versions. An erase that was refused is no success: `"ok": false`, exit code 1, and
/// the sentence says nothing was erased.
pub(super) fn reencrypt_output(
    id: &str,
    done: bool,
    state: &azul_storage::rotation::ReencryptState,
    erased: Option<std::result::Result<azul_storage::meta::reclaim::ReclaimReport, String>>,
) -> Output {
    let mut value = json!({"ok": done, "drive": id, "reencrypted": state.done, "failed": state.failed});
    let mut text = format!(
        "drive {id}: {} files in new objects{}\n",
        state.done,
        if state.failed > 0 {
            format!(", {} damaged ones left as they were", state.failed)
        } else {
            String::new()
        }
    );
    match erased {
        None => {}
        Some(Ok(report)) => {
            value["erased"] = json!({
                "objects": report.deleted,
                "bytes": report.deleted_bytes,
                "failed": report.failed,
                "stopped": report.stopped.as_ref().map(|why| format!("{why:?}")),
            });
            text.push_str(&format!("{}\n", report.line()));
            // A purge that stopped (the lease, the fence, the clock ...), whose deletes the bucket refused or that a
            // cap cut short has erased some of the old versions at the most: no success a script could take for
            // "the old versions are gone" - `ok: false`, exit 1, and the sentence says what is left to do
            // (X-DELTA-SYNC8-3).
            let why = match (&report.stopped, report.failed, report.capped) {
                (Some(why), _, _) => Some(format!("it stopped: {why}")),
                (None, failed, _) if failed > 0 => {
                    Some(format!("the storage refused {failed} deletes"))
                }
                (None, _, true) => Some(String::from("a cap cut the scan short")),
                _ => None,
            };
            if let Some(why) = why {
                value["ok"] = json!(false);
                value["erased"]["complete"] = json!(false);
                text.push_str(&format!(
                    "the old versions are NOT all erased from drive {id}: {why}; run the command again to go on\n"
                ));
            }
        }
        Some(Err(refused)) => {
            value["ok"] = json!(false);
            value["erased"] = json!({"refused": refused});
            text.push_str(&format!("{refused}\n"));
            // The files the refusal is about: the user restores or deletes them, the only way to lift it.
            if !state.failed_paths.is_empty() {
                value["erased"]["damaged"] = json!(state.failed_paths);
                let more = state.failed.saturating_sub(state.failed_paths.len() as u64);
                text.push_str(&format!(
                    "the files that could not be read: {}{}\n",
                    state.failed_paths.join(", "),
                    if more > 0 {
                        format!(" (and {more} more, not named here)")
                    } else {
                        String::new()
                    }
                ));
            }
        }
    }
    (value, text)
}

/// What `azdrive cloud leaving` was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeavingAsked {
    Look,
    Keep,
    GoOn,
    Clean,
}

pub(super) fn leaving_asked(args: &Args) -> Result<LeavingAsked> {
    match (args.on("--keep"), args.on("--go-on"), args.on("--clean")) {
        (false, false, false) => Ok(LeavingAsked::Look),
        (true, false, false) => Ok(LeavingAsked::Keep),
        (false, true, false) => Ok(LeavingAsked::GoOn),
        (false, false, true) => Ok(LeavingAsked::Clean),
        _ => bail!("azdrive cloud leaving: only one of --keep, --go-on and --clean"),
    }
}

/// `azdrive cloud leaving`: the old versions and deleted files that leave the drive next.
pub(super) fn cmd_leaving(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let asked = leaving_asked(args)?;
    let account = encrypted_account(settings, net, args)?;
    let device = account.state().device(args.value("--device-name"))?;
    let restore = announced_restore(account.record().restore.clone());
    let provider = index_provider(account.state(), &device.name, restore);
    let keyring = account.state().secrets();
    match asked {
        LeavingAsked::Look => {
            // A copy of the index on this device, so that a later --clean knows how new the drive is.
            encrypted_drive(settings, net, args)?;
            let leaves = account.leaves(&keyring, provider.as_ref())?;
            Ok(leaves_output(&leaves))
        }
        LeavingAsked::Keep | LeavingAsked::GoOn => {
            let keep = asked == LeavingAsked::Keep;
            account.keep_leaving(&keyring, provider.as_ref(), keep)?;
            let text = if keep {
                "every old version and deleted file stays for 90 days more\n"
            } else {
                "old versions and deleted files leave after 90 days again\n"
            };
            Ok((json!({"ok": true, "keep": keep}), text.to_string()))
        }
        LeavingAsked::Clean => {
            encrypted_drive(settings, net, args)?;
            let done = account.upkeep(&keyring, provider.as_ref())?;
            clean_output(done)
        }
    }
}

/// The list as JSON and as text.
pub(super) fn leaves_output(leaves: &azul_storage::meta::Leaves) -> Output {
    let day = |secs: u64| azul_storage::time::iso8601(secs)[..10].to_string();
    let files: Vec<Value> = leaves
        .files
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "size": file.size,
                "deleted": file.deleted,
                "released_at": file.released,
                "leaves_at": file.leaves,
            })
        })
        .collect();
    let value = json!({
        "ok": true,
        "count": leaves.count,
        "bytes": leaves.bytes,
        "first_leaves_at": leaves.first,
        "kept_until": leaves.kept_until,
        "counting_since": leaves.counting_since,
        "files": files,
    });
    let mut text = String::new();
    if leaves.count == 0 {
        text.push_str(
            "nothing leaves the drive in the next week; old versions and deleted files stay for 90 days\n",
        );
    } else {
        for file in &leaves.files {
            let what = if file.deleted { "deleted" } else { "replaced" };
            let released = u64::try_from(file.released).unwrap_or(0);
            text.push_str(&format!(
                "{}  {:>12}  {}  ({what} {})\n",
                day(file.leaves),
                file.size,
                file.path,
                day(released)
            ));
        }
        if leaves.count > leaves.files.len() {
            text.push_str(&format!(
                "and {} more\n",
                leaves.count - leaves.files.len()
            ));
        }
        text.push_str(&format!(
            "{} old versions and deleted files, {} bytes, leave from {}\n",
            leaves.count,
            leaves.bytes,
            day(leaves.first.unwrap_or(0))
        ));
    }
    if let Some(until) = leaves.kept_until {
        text.push_str(&format!("everything is kept until {}\n", day(until)));
    }
    if let Some(since) = leaves.counting_since {
        text.push_str(&format!("the days are counted since {}\n", day(since)));
    }
    (value, text)
}

/// What `azdrive cloud leaving --clean` did.
pub(super) fn clean_output(done: Option<azul_storage::encrypted::Upkept>) -> Result<Output> {
    let Some(done) = done else {
        bail!("another device is tidying the drive: try again in a few minutes");
    };
    let report = match done.reclaim {
        Some(Ok(report)) => report,
        Some(Err(why)) => bail!("{why}"),
        None => {
            return Ok((
                json!({"ok": true, "deleted": 0, "bytes": 0, "today": true}),
                String::from("the drive was cleaned in the last day already\n"),
            ))
        }
    };
    let held = report
        .held
        .as_ref()
        .map(ToString::to_string)
        .or_else(|| report.stopped.as_ref().map(ToString::to_string));
    let mut text = format!(
        "{} objects deleted, {} bytes free again\n",
        report.deleted, report.deleted_bytes
    );
    if let Some(why) = &held {
        text.push_str(&format!("nothing more is deleted yet: {why}\n"));
    }
    if let Some(since) = report.link_since {
        text.push_str(&format!(
            "a link of {} keeps every old version since then\n",
            &azul_storage::time::iso8601(since)[..10]
        ));
    }
    Ok((
        json!({
            "ok": report.failed == 0,
            "deleted": report.deleted,
            "bytes": report.deleted_bytes,
            "failed": report.failed,
            "listed": report.listed,
            "held": held,
            "link_since": report.link_since,
            "counting_since": report.counting_since,
        }),
        text,
    ))
}

/// The upkeep of an encrypted drive's packs of small files: what an idle AzDrive does every six
/// hours, now.
pub(super) fn cmd_packs(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let drive = encrypted_drive(settings, net, args)?;
    let before = drive.pack_summary()?;
    let upkeep = drive.maintain_packs(azul_storage::time::now_unix())?;
    let after = drive.pack_summary()?;
    let repack = &upkeep.repack;
    let summary = |s: &azul_storage::packing::PackSummary| {
        json!({
            "packed_files": s.packed_files,
            "packs": s.packs,
            "own_objects": s.own_objects,
            "pack_bytes": s.pack_bytes,
            "live_bytes": s.live_bytes,
        })
    };
    let value = json!({
        "ok": true,
        "before": summary(&before),
        "after": summary(&after),
        "recovered": upkeep.recovered,
        "packs_read": repack.packs_read,
        "packs_written": repack.packs_written,
        "packs_emptied": repack.packs_emptied,
        "files_moved": repack.files_moved,
        "files_damaged": repack.files_damaged,
        "bytes_before": repack.bytes_before,
        "bytes_after": repack.bytes_after,
    });
    let text = format!(
        "before: {} files in {} packs ({} of {} bytes live), {} files in objects of their own\n\
         {} stale uploads cleared up; {} packs repacked into {} ({} files moved, {} -> {} \
         bytes), {} packs with no file left\n\
         after: {} files in {} packs ({} of {} bytes live)\n",
        before.packed_files,
        before.packs,
        before.live_bytes,
        before.pack_bytes,
        before.own_objects,
        upkeep.recovered,
        repack.packs_read,
        repack.packs_written,
        repack.files_moved,
        repack.bytes_before,
        repack.bytes_after,
        repack.packs_emptied,
        after.packed_files,
        after.packs,
        after.live_bytes,
        after.pack_bytes
    );
    Ok((value, text))
}

pub(super) fn cmd_mail_drop(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    use azcloud_kit::cloudflare::{Cloudflare, DEFAULT_WORKER, DROP_KEY_VARIABLE};
    let worker = args
        .string("--worker")
        .unwrap_or_else(|| DEFAULT_WORKER.to_string());
    let cloudflare = match (
        args.string("--cloudflare-account"),
        args.path("--cloudflare-token-file"),
    ) {
        (Some(account_id), Some(token_file)) => {
            let token = azul_storage::crypto::Zeroizing::new(
                std::fs::read_to_string(&token_file)
                    .with_context(|| format!("the Cloudflare token file {}", token_file.display()))?,
            );
            Some(Cloudflare::new((net.of_others)(), &account_id, &token)?)
        }
        (None, None) => None,
        _ => bail!("--cloudflare-account and --cloudflare-token-file go together"),
    };
    let account = encrypted_account(settings, net, args)?;
    let key = account.enable_worker_mail_drop(&account.state().secrets(), args.on("--classic"))?;
    let public = key.value();
    let id = account.record().id.clone();
    // It names its drive: AzWorkspace refuses the key of another one, whose copies nobody could open.
    let own_server = (key.suite() != 1).then(|| drop_file(&id, &public)).transpose()?;
    if let Some(cloudflare) = &cloudflare {
        cloudflare.set_worker_secret(&worker, DROP_KEY_VARIABLE, &public)?;
    }
    let value = json!({"ok": true, "drive": id, "drop_public_key": public, "drop_suite": key.suite(),
                       "drop_file": own_server, "worker": worker, "worker_updated": cloudflare.is_some()});
    let mut text = if cloudflare.is_some() {
        format!(
            "incoming mail of drive {id} is sealed to its drop key; the Worker {worker} has the \
             key now\n"
        )
    } else {
        format!(
            "incoming mail of drive {id} is sealed to its drop key. Give your mail Worker the \
             public half (suite {}):\n\n    python3 -I scripts/workers/cloudflare.py set-secret {worker} {DROP_KEY_VARIABLE}    # {public}\n\nor \
             run this again with --cloudflare-account ID --cloudflare-token-file F\n",
            key.suite()
        )
    };
    if let Some(file) = own_server {
        text.push_str(&format!(
            "\nFor a mail server of your own, paste this as the public key of the drive in AzWorkspace:\n\n    {file}\n"
        ));
    }
    Ok((value, text))
}

/// The public key `record` with the drive it belongs to, on one line, as AzWorkspace takes it.
fn drop_file(drive: &str, record: &str) -> Result<String> {
    let record: serde_json::Value = serde_json::from_str(record).context("the drop key of the drive")?;
    Ok(json!({ "drive": drive, "drop": record }).to_string())
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod keys_test;

//! The drive's files through the encryption and the drive index: `up`, `down`, `ls`, `rm`, and what
//! they and the key commands open (the encrypted drive, the account that reaches its bucket, the
//! drive index of this device).

use std::path::PathBuf;

#[cfg(feature = "encryption")]
use std::{io::Read, path::Path, sync::Arc};

use anyhow::{anyhow, bail, Context, Result};
#[cfg(feature = "encryption")]
use azcloud_kit::{account::Account, state::StateDir, sync::local::hash_file};
use azcloud_kit::{settings::Settings, sync};
#[cfg(feature = "encryption")]
use azul_appkit_config::azlin_config::Endpoint;
use serde_json::json;

#[cfg(feature = "encryption")]
use super::account::open_account;
use super::{args::Args, Net, Output};

/// A listing's time as S3 writes it (`2026-10-08T09:15:00.000Z`).
#[cfg(feature = "encryption")]
pub(super) fn listing_time(unix: Option<u64>) -> String {
    match unix {
        Some(secs) => {
            let stamp = azul_storage::time::iso8601(secs);
            format!("{}.000Z", stamp.trim_end_matches('Z'))
        }
        None => String::new(),
    }
}

pub(super) fn cmd_up(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let file = args
        .rest()
        .first()
        .ok_or_else(|| anyhow!("azdrive cloud up <file> [--key K]"))?;
    let path = PathBuf::from(file);
    // Streamed: the file is never read whole; a big one goes up in parts, resumably.
    let bytes = std::fs::metadata(&path)
        .with_context(|| format!("{}", path.display()))?
        .len();
    let key = match args.value("--key") {
        Some(key) => key.to_string(),
        None => format!(
            "uploads/{}",
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or_else(|| anyhow!("{} has no file name; pass --key", path.display()))?
        ),
    };
    sync::remote::check_key(&key)?;
    #[cfg(feature = "encryption")]
    {
        // The drive is opened before the file is read: a drive that cannot be shown to be
        // encrypted is refused here, and nothing is written.
        let encrypted = encrypted_drive(settings, net, args)?;
        // Streamed through the encryption: one segment of plaintext in memory at a time.
        let blake3 = hash_file(&path).with_context(|| format!("{}", path.display()))?;
        let mut file =
            std::fs::File::open(&path).with_context(|| format!("{}", path.display()))?;
        let info = encrypted.write_from(&key, &mut file, azul_storage::encrypted::Expect::Any)?;
        let etag = info.etag.unwrap_or_default();
        let value = json!({"ok": true, "key": key, "bytes": bytes, "blake3": blake3, "etag": etag,
                           "transport": "https", "encrypted": true});
        let text = format!("up {key}: {bytes} bytes, encrypted, over https (BLAKE3 {blake3})\n");
        Ok((value, text))
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = (settings, net, bytes);
        Err(without_encryption("up"))
    }
}

/// A download goes over nothing: a file that is there stays unless `replace` (`--yes`) says so,
/// and a folder is never the name of a file. Asked before the drive is.
pub(super) fn refuse_a_file_that_is_there(file: &std::path::Path, replace: bool) -> Result<()> {
    if file.is_dir() {
        bail!(
            "{} is a folder: name the file, too. Nothing was downloaded",
            file.display()
        );
    }
    if !replace && std::fs::symlink_metadata(file).is_ok() {
        bail!(
            "{} is there already. Nothing was downloaded. --yes replaces it",
            file.display()
        );
    }
    Ok(())
}

pub(super) fn cmd_down(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let (key, file) = match args.rest() {
        [key, file, ..] => (key.clone(), PathBuf::from(file)),
        _ => bail!("azdrive cloud down <key> <file>"),
    };
    refuse_a_file_that_is_there(&file, args.on("--yes"))?;
    #[cfg(feature = "encryption")]
    {
        let encrypted = encrypted_drive(settings, net, args)?;
        let bytes = save_encrypted(&encrypted, &key, &file, args.on("--yes"))?;
        let blake3 = hash_file(&file).with_context(|| format!("{}", file.display()))?;
        let value = json!({"ok": true, "key": key, "bytes": bytes, "blake3": blake3,
                           "file": file.display().to_string(), "transport": "https",
                           "encrypted": true});
        let text = format!(
            "down {key}: {bytes} bytes, decrypted, over https into {} (BLAKE3 {blake3})\n",
            file.display()
        );
        Ok((value, text))
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = (settings, net, key, file);
        Err(without_encryption("down"))
    }
}

pub(super) fn cmd_ls(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    #[cfg(feature = "encryption")]
    {
        let prefix = args.rest().first().map(String::as_str).unwrap_or("");
        // The drive index's names: the bucket holds random object ids only.
        let encrypted = encrypted_drive(settings, net, args)?;
        let objects = azul_storage::ops::list_all(&encrypted, prefix)?;
        let mut text = String::new();
        for o in &objects {
            text.push_str(&format!(
                "{:>12} {} {}\n",
                o.size,
                listing_time(o.modified),
                o.key
            ));
        }
        text.push_str(&format!("{} objects under {prefix:?}\n", objects.len()));
        let value = json!({"ok": true, "prefix": prefix, "objects": objects.iter().map(|o| json!({
            "key": o.key, "size": o.size, "etag": o.etag.clone().unwrap_or_default(),
            "last_modified": listing_time(o.modified),
        })).collect::<Vec<_>>()});
        Ok((value, text))
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = (settings, net, args);
        Err(without_encryption("ls"))
    }
}

pub(super) fn cmd_rm(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let key = args
        .rest()
        .first()
        .ok_or_else(|| anyhow!("azdrive cloud rm <key>"))?;
    #[cfg(feature = "encryption")]
    {
        use azul_storage::Drive as _;
        let encrypted = encrypted_drive(settings, net, args)?;
        match encrypted.delete(key) {
            Ok(()) | Err(azul_storage::DriveError::NotFound { .. }) => {}
            Err(e) => return Err(e.into()),
        }
        Ok((
            json!({"ok": true, "key": key, "encrypted": true}),
            format!("deleted {key}\n"),
        ))
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = (settings, net, key);
        Err(without_encryption("rm"))
    }
}

/// What a command that needs the encryption says in a build without it.
#[cfg(not(feature = "encryption"))]
pub(super) fn without_encryption(command: &str) -> anyhow::Error {
    anyhow!(
        "{command}: this azdrive was built without the feature `encryption`, and an Azlin drive \
         is encrypted: nothing is stored in the clear"
    )
}

/// The drive index of encrypted drives: the bucket's encrypted metadata repository, this
/// device's copy of it in the state folder (`<state>/drive-index`), named in its commits by the
/// device's name.
#[cfg(feature = "encryption")]
pub(super) fn index_provider(
    state: &StateDir,
    device: &str,
    restore: azul_storage::meta::RestoreSource,
) -> Box<dyn azcloud_kit::encryption::IndexProvider> {
    // The poison pill of the decoders, as AzDrive, AzMail and the bridge name theirs: a file of a
    // member that ended this program three times is refused by name.
    azul_storage::crypto::codec::set_analysis_marker_dir(Some(state.path().join("analysis")));
    Box::new(azul_storage::meta::MetaIndexProvider::new(
        azul_storage::meta::IndexProfile {
            device_name: device.to_string(),
            cache_root: Some(state.path().join("drive-index")),
            lazy: false,
            packing: true,
            restore,
            // As AzDrive's own profile: the days are counted and listed, and nothing is deleted yet.
            reclaim: azul_storage::meta::ReclaimOptions::shadow(),
        },
    ))
}

/// Where the account's drive restore announcement comes from for the drive index: the token
/// server's word as the last sign-in recorded it (`DriveRecord::restore`). The copy of the index
/// this command line keeps in the state folder refuses a drive the operator restored, for good,
/// without it (X-DELTA-AZDRIVE-SYNC-3).
#[cfg(feature = "encryption")]
pub(super) fn announced_restore(
    notice: Option<azcloud_kit::sync::RestoreNotice>,
) -> azul_storage::meta::RestoreSource {
    azul_storage::meta::RestoreSource::new(move || notice.clone())
}

/// Decrypts the encrypted drive's `key` into `file` through a hidden file next to it that is
/// renamed when the whole file is there. A big file comes a segment at a time (its BLAKE3
/// checked by the reader at the end); a small one shares a pack with others and has no
/// segments of its own, so it comes whole, in one ranged GET checked against its BLAKE3. The
/// bytes written. Without `replace` a file that another program made meanwhile stays, and the download is
/// an error.
#[cfg(feature = "encryption")]
pub(super) fn save_encrypted<D: azul_storage::Drive>(
    drive: &azul_storage::encrypted::EncryptedDrive<D>,
    key: &str,
    file: &Path,
    replace: bool,
) -> Result<u64> {
    let missing = |e: azul_storage::DriveError| match e {
        azul_storage::DriveError::NotFound { .. } => anyhow!("the drive has no {key}"),
        e => e.into(),
    };
    let entry = drive.entry(key).map_err(missing)?;
    let packed = entry.object.as_ref().is_some_and(|o| o.packed.is_some());
    let mut source: Box<dyn Read + '_> = if packed {
        let plain = azul_storage::Drive::get(drive, key).map_err(missing)?;
        Box::new(std::io::Cursor::new(plain))
    } else {
        Box::new(drive.open_reader(key).map_err(missing)?)
    };
    let partial = file.with_file_name(format!(
        ".{}.azcloud-part",
        file.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    let mut out =
        std::fs::File::create(&partial).with_context(|| format!("{}", partial.display()))?;
    let saved = std::io::copy(&mut source, &mut out)
        .and_then(|bytes| out.sync_all().map(|()| bytes))
        .with_context(|| format!("{key} into {}", partial.display()));
    drop(out);
    let saved = saved.and_then(|bytes| {
        put_in_place(&partial, file, replace).with_context(|| format!("{}", file.display()))?;
        Ok(bytes)
    });
    if saved.is_err() {
        // Half a file of the drive in the clear, under a hidden name, helps nobody.
        let _ = std::fs::remove_file(&partial);
    }
    saved
}

/// Gives the finished file its name. Without `replace` a name that is taken is an error in the step that
/// makes the file visible (a second link to a taken name fails); a disk without links is asked first.
#[cfg(feature = "encryption")]
pub(super) fn put_in_place(partial: &Path, file: &Path, replace: bool) -> std::io::Result<()> {
    if replace {
        return std::fs::rename(partial, file);
    }
    match std::fs::hard_link(partial, file) {
        Ok(()) => std::fs::remove_file(partial),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if std::fs::symlink_metadata(file).is_ok() => Err(std::io::ErrorKind::AlreadyExists.into()),
        Err(_) => std::fs::rename(partial, file),
    }
}

/// The drive's files through the encryption and the drive index (HTTPS). There is no other way to
/// the files of an Azlin drive: a drive this device cannot show to be encrypted - a new one, an
/// older one, a bucket that hides its key files, which cannot be told apart - is refused, and so is
/// one this device holds no key for.
#[cfg(feature = "encryption")]
pub(super) fn encrypted_drive(
    settings: &Settings,
    net: &Net,
    args: &Args,
) -> Result<azul_storage::encrypted::EncryptedDrive<Arc<dyn azul_storage::Drive>>> {
    use azcloud_kit::encryption::OpenRefusal;
    let account = encrypted_account(settings, net, args)?;
    let keyring = account.state().secrets();
    let device = account.state().device(args.value("--device-name"))?;
    let provider = index_provider(account.state(), &device.name, announced_restore(account.record().restore.clone()));
    account
        .open_encrypted_only(&keyring, provider.as_ref())
        .map_err(|refusal| match refusal {
            OpenRefusal::Locked { drive, .. } => anyhow!(
                "drive {drive} is encrypted and this device has no key for it: a join code from a \
                 device that has it (azdrive cloud invite there), or azdrive cloud recover --code-file <file>"
            ),
            OpenRefusal::NotEncrypted(_) => anyhow!("{refusal} (azdrive cloud encrypt --yes)"),
            other => anyhow::Error::new(other),
        })
}

/// The account, reaching its bucket where this run's S3 endpoint says (the keys live there).
#[cfg(feature = "encryption")]
pub(super) fn encrypted_account(settings: &Settings, net: &Net, args: &Args) -> Result<Account> {
    Ok(open_account(settings, net, args)?.with_s3_endpoint(settings.endpoints.url(Endpoint::S3)))
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;

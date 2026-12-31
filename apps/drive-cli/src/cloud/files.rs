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

/// The file of `cloud up` and its name on the drive.
pub(super) fn up_words(args: &Args) -> Result<(PathBuf, String)> {
    let file = args
        .rest()
        .first()
        .ok_or_else(|| anyhow!("azdrive cloud up <file> [--key K]"))?;
    let path = PathBuf::from(file);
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
    Ok((path, key))
}

pub(super) fn cmd_up(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let (path, key) = up_words(args)?;
    // Streamed: the file is never read whole; a big one goes up in parts, resumably.
    let bytes = std::fs::metadata(&path)
        .with_context(|| format!("{}", path.display()))?
        .len();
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

/// The name on the drive of `cloud down`, and the file here.
pub(super) fn down_words(args: &Args) -> Result<(&str, PathBuf)> {
    let [key, file, ..] = args.rest() else {
        bail!("azdrive cloud down <key> <file>");
    };
    let file = PathBuf::from(file);
    refuse_a_file_that_is_there(&file, args.on("--yes"))?;
    Ok((key, file))
}

pub(super) fn cmd_down(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let (key, file) = down_words(args)?;
    #[cfg(feature = "encryption")]
    {
        let encrypted = encrypted_drive(settings, net, args)?;
        let Saved { bytes, blake3 } = save_encrypted(&encrypted, key, &file, args.on("--yes"))?;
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

/// What `cloud ls` prints.
#[cfg(feature = "encryption")]
pub(super) fn listed(prefix: &str, objects: &[azul_storage::ObjectInfo]) -> Output {
    let mut text = String::new();
    for o in objects {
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
    (value, text)
}

pub(super) fn cmd_ls(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    #[cfg(feature = "encryption")]
    {
        let prefix = args.rest().first().map(String::as_str).unwrap_or("");
        // The drive index's names: the bucket holds random object ids only.
        let encrypted = encrypted_drive(settings, net, args)?;
        let objects = azul_storage::ops::list_all(&encrypted, prefix)?;
        Ok(listed(prefix, &objects))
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
            new_files: azul_storage::content::NewFiles::Chunks,
            restore,
            // As AzDrive's own profile: the days are counted and listed, and nothing is deleted yet.
            reclaim: azul_storage::meta::ReclaimOptions::mark(),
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

/// What [`save`] wrote.
#[cfg(feature = "encryption")]
#[derive(Debug)]
pub(super) struct Saved {
    pub bytes: u64,
    /// The BLAKE3 of the bytes that were written, as hex.
    pub blake3: String,
}

/// Decrypts the encrypted drive's `key` into `file` through a new file next to it that is
/// renamed when the whole file is there. A big file comes a segment at a time (its BLAKE3
/// checked by the reader at the end); a small one shares a pack with others and has no
/// segments of its own, so it comes whole, in one ranged GET checked against its BLAKE3.
#[cfg(feature = "encryption")]
pub(super) fn save_encrypted<D: azul_storage::Drive>(
    drive: &azul_storage::encrypted::EncryptedDrive<D>,
    key: &str,
    file: &Path,
    replace: bool,
) -> Result<Saved> {
    let missing = |e: azul_storage::DriveError| match e {
        azul_storage::DriveError::NotFound { .. } => anyhow!("the drive has no {key}"),
        e => e.into(),
    };
    let entry = drive.entry(key).map_err(missing)?;
    let packed = entry.object().is_some_and(|o| o.packed.is_some());
    let mut source: Box<dyn Read + '_> = if packed {
        let plain = azul_storage::Drive::get(drive, key).map_err(missing)?;
        Box::new(std::io::Cursor::new(plain))
    } else {
        Box::new(drive.open_reader(key).map_err(missing)?)
    };
    save(&mut *source, key, file, replace)
}

/// Writes what `source` gives into `file`. Without `replace` a file that another program made meanwhile stays, and the download is an error.
///
/// The folder can be one that somebody else writes into, and this can run as root: the folder is opened once, the
/// new file gets a random name that must not be there yet, and no link in the place of `file` is followed (S0042).
#[cfg(feature = "encryption")]
pub(super) fn save(source: &mut dyn Read, key: &str, file: &Path, replace: bool) -> Result<Saved> {
    use azul_storage::{
        beneath::Dir,
        ctl::Quiet,
        durable::{publish, Expect, Mode, Publish, PublishError},
    };
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("{} has no file name that is text", file.display()))?;
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let folder = Dir::open_following(parent).with_context(|| format!("{}", parent.display()))?;
    let expect = if replace { Expect::Any } else { Expect::Absent };
    match publish(&folder, name, source, Publish::new(expect, Mode::Keep, &Quiet)) {
        Ok(landed) => {
            let hash = landed.blake3.ok_or_else(|| anyhow!("{}: its checksum is not known", file.display()))?;
            Ok(Saved {
                bytes: landed.len,
                blake3: hash.iter().map(|byte| format!("{byte:02x}")).collect(),
            })
        }
        Err(PublishError::Changed) => bail!("{} is there already. It was made while the download ran, and stays as it is", file.display()),
        Err(e) => Err(e).with_context(|| format!("{key} into {}", file.display())),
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
    drive_of(&encrypted_account(settings, net, args)?, args)
}

/// The same for an account that is open already.
#[cfg(feature = "encryption")]
pub(super) fn drive_of(
    account: &Account,
    args: &Args,
) -> Result<azul_storage::encrypted::EncryptedDrive<Arc<dyn azul_storage::Drive>>> {
    use azcloud_kit::encryption::OpenRefusal;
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

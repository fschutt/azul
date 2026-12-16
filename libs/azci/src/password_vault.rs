//! `azci secret to-password-manager`: the secrets as a new vault of AzPasswordManager, in
//! its folder, so that it lists the vault and opens it with the master password. One way
//! and once: a later change on either side is not carried over.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use azlin_secrets::Zeroizing;
use azpasswordcore::{
    container::{Limits, SUFFIX},
    crypto::KdfParams,
    file::{self, CreateSpec},
    model::{Item, Kind, Vault},
};

use crate::{keychain, secrets};

const NAME: &str = "AzCI secrets";

/// Where AzPasswordManager keeps its vaults: `keys/vaults` in the data folder of the Azlin
/// apps (`AZLIN_DATA`, else `Azlin` in the system's data folder).
fn folder() -> Result<PathBuf, String> {
    let set = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let home = || set("HOME").ok_or_else(|| "HOME is not set".to_string());
    let data = match set("AZLIN_DATA") {
        Some(folder) => PathBuf::from(folder.trim()),
        None if cfg!(target_os = "macos") => {
            PathBuf::from(home()?).join("Library/Application Support/Azlin")
        }
        None if cfg!(windows) && set("LOCALAPPDATA").is_some() => {
            PathBuf::from(set("LOCALAPPDATA").unwrap_or_default().trim()).join("Azlin")
        }
        None => match set("XDG_DATA_HOME") {
            Some(folder) => PathBuf::from(folder).join("Azlin"),
            None => PathBuf::from(home()?).join(".local/share/Azlin"),
        },
    };
    Ok(data.join("keys").join("vaults"))
}

/// Writes a vault with one login per secret and returns its file.
pub fn write(
    folder: &Path,
    secrets: &[(String, Zeroizing<String>)],
    password: &str,
) -> Result<PathBuf, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut vault = Vault::new(NAME, now);
    for (title, value) in secrets {
        let mut item = Item::new(Kind::Login, title, now);
        item.password = value.to_string();
        item.tags = vec!["AzCI".to_string()];
        vault.items.push(item);
    }
    let spec = CreateSpec {
        id: &vault.id,
        name: NAME,
        password,
        kdf: KdfParams::fresh().map_err(|e| e.to_string())?,
        now,
    };
    let (bytes, _) = file::create(spec, &vault, &Limits::standard()).map_err(|e| e.to_string())?;
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = folder.join(format!("{}{SUFFIX}", vault.id));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&path)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub fn command() -> Result<(), String> {
    let all = secrets::everything()?;
    if all.is_empty() {
        return Err("there are no secrets to copy".to_string());
    }
    let password = secrets::input("a master password for the new vault")?;
    if password.chars().count() < 8 {
        return Err("a master password has at least 8 characters".to_string());
    }
    let folder = folder()?;
    keychain::for_the_user(
        "copy your secrets into a password vault".to_string(),
        Box::new(move || {
            let path = write(&folder, &all, &password)?;
            crate::say(&format!(
                "{} secret(s) copied to {}\nAzPasswordManager lists it as \"{NAME}\".",
                all.len(),
                path.display()
            ));
            Ok(())
        }),
    )
}

#[cfg(test)]
#[path = "password_vault_test.rs"]
mod tests;

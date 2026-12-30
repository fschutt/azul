//! What a press changes at a key file of this computer: the file is closed to the other users, or the key is deleted.
//!
//! A file is named by the last look at this computer ([`crate::ssh_audit`]). Between the look and the press another program may have put
//! another key there, so the file is looked at again before it is deleted.

use std::path::{Path, PathBuf};

use crate::{
    ssh_audit::{look_at, AuditFs, AuditLimits},
    ssh_keys::fingerprint_of_line,
    ssh_move::MoveFs,
    words::{Outcome, Words},
};

/// Closes a key file to the other users of the computer (`rw-------`). A system without such rights has nothing to do.
///
/// # Errors
///
/// `azworkspace-key-protect-failed` with the reason.
pub fn protect_file(path: &Path) -> Outcome<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| not_protected(path, &e))
    }
    #[cfg(not(unix))]
    {
        azul_storage::durable::make_file_private(path).map_err(|e| not_protected(path, &e))
    }
}

/// Closes the folder of the keys to the other users of the computer (`rwx------`).
///
/// # Errors
///
/// `azworkspace-key-protect-failed` with the reason.
pub fn protect_folder(path: &Path) -> Outcome<()> {
    azul_storage::durable::close_own_dir(path).map_err(|e| not_protected(path, &e))
}

fn not_protected(path: &Path, why: &std::io::Error) -> Words {
    Words::new("azworkspace-key-protect-failed").arg("path", path.display().to_string()).arg("reason", why.to_string())
}

/// Deletes the key with this fingerprint from `path`, and the public half beside it. A file that is gone already is fine. Of a
/// link the file goes that it leads to, and then the link: with the link alone the key would still be on the computer.
///
/// # Errors
///
/// `azworkspace-key-delete-changed` when another key, or none, lies there now: nothing is deleted. `azworkspace-key-delete-failed` with the
/// reason.
pub fn delete_file(look: &dyn AuditFs, fs: &dyn MoveFs, path: &Path, fingerprint: Option<&str>) -> Outcome<()> {
    if !fs.exists(path) {
        return Ok(());
    }
    let there = look_at(look, path, &AuditLimits::default());
    if there.is_none_or(|key| key.fingerprint.as_deref() != fingerprint) {
        return Err(Words::new("azworkspace-key-delete-changed").arg("path", path.display().to_string()));
    }
    let public = PathBuf::from(format!("{}.pub", path.display()));
    let is_its_half = fingerprint.is_some() && look.read(&public, 16 * 1024).is_some_and(|line| fingerprint_of_line(String::from_utf8_lossy(&line).trim()).ok().as_deref() == fingerprint);
    let failed = |e: std::io::Error| Words::new("azworkspace-key-delete-failed").arg("path", path.display().to_string()).arg("reason", e.to_string());
    let wipe = |path: &Path| {
        fs.wipe(&fs.meant(path)?)?;
        if fs.exists(path) {
            fs.wipe(path)?;
        }
        Ok(())
    };
    wipe(path).map_err(failed)?;
    if is_its_half {
        wipe(&public).map_err(failed)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "key_files_test.rs"]
mod key_files_test;

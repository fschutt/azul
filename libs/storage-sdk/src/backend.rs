//! Where an account of the SDK lives: the drive below it, the keyring of this device, and the name the
//! keys are kept under. Everything above it is azlin-space-kit.

use std::{fs, path::Path, sync::Arc, time::Duration};

use azlin_space_kit::{Host, ServiceFolder};
use azul_storage::{keyring::KeyringStore, meta::RestoreSource};

use crate::{
    limits,
    seams::{HostSettings, Seams},
    types::{SyncError, SyncErrorKind},
};

/// The most bytes of a space's name.
const SPACE_NAME_BYTES_MAX: usize = 255;
/// What the kit keeps at the top of a service folder.
const OWN_FOLDERS: [&str; 3] = ["people", "s", "links"];

/// The name of a space: one word, no slash, no dot name, within the cap.
pub(crate) fn check_space_name(name: &str) -> Result<(), SyncError> {
    limits::text("the name of a space", name, SPACE_NAME_BYTES_MAX)?;
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err(SyncError::new(
            SyncErrorKind::InvalidName,
            format!("\"{name}\" is not the name of a space: a space has a one-word name"),
        ));
    }
    azul_storage::key::check_key(name).map_err(SyncError::from)
}

/// The keyring of this device.
pub(crate) fn keyring(seams: &Seams) -> Result<Arc<dyn KeyringStore>, SyncError> {
    seams.keyring.clone().ok_or_else(|| {
        SyncError::new(
            SyncErrorKind::InvalidConfig,
            format!(
                "this computer has no keyring for the keys of an account; on a server, name a file for them with \
                 the variable {}",
                HostSettings::KEY_FILE
            ),
        )
    })
}

/// An account in a folder that stands in for the service. The folder is made when it is not there.
pub(crate) fn folder_host(seams: &Seams, root: &Path) -> Result<Host, SyncError> {
    limits::text("the path of the service folder", &root.to_string_lossy(), limits::LOCAL_PATH_BYTES_MAX)?;
    fs::create_dir_all(root)?;
    // One name for the folder, whichever way it was written: the keys are kept under it.
    let root = fs::canonicalize(root)?;
    let service = format!("folder:{}", root.display());
    Ok(Host {
        drive: Arc::new(ServiceFolder::new(&root)),
        keyring: keyring(seams)?,
        state: seams.spaces_dir(),
        service: service.clone(),
        device: seams.device.clone(),
        cache: Some(seams.spaces_dir().join("index")),
        // gate:restore-none allow: a folder has no token server that announces a restore [X-DELTA-AZDRIVE-SYNC-3]
        restore: RestoreSource::none("a folder has no token server to ask"),
        link_base: service,
        recheck: Duration::ZERO,
    })
}

/// A service folder of an earlier version kept each space as a plain folder of its name. Such a
/// folder is not taken for a space of this version, and it is not passed over in silence.
pub(crate) fn refuse_plain_space(root: &Path, name: &str) -> Result<(), SyncError> {
    if !OWN_FOLDERS.contains(&name) && root.join(name).is_dir() {
        return Err(SyncError::new(
            SyncErrorKind::InvalidConfig,
            format!(
                "the folder {} holds the space \"{name}\" of an earlier version, without encryption: move it \
                 away and put its files into a new space",
                root.display()
            ),
        ));
    }
    Ok(())
}

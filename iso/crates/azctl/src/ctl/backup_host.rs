//! The two files a server that makes backups gets (`azctl key create --perms wo --backup-host DIR`):
//! `drive.json`, where the drive is, and `credentials.json`, the key. `azdrive login --from-link
//! drive.json --credentials credentials.json` reads them; AzDrive writes the same two for a drive's
//! owner (azul, `libs/cloud-kit/src/token/keys.rs`: the forms are held to each other by one written
//! sample, [`tests`]). Both are the owner's alone (mode 0600), neither replaces a file that is there,
//! and nothing of the key is printed.

use std::io::Write;
use std::path::{Path, PathBuf};

use azlin_proto::creds::KeyRights;

/// Where the drive is.
pub const LINK_FILE: &str = "drive.json";
/// The key.
pub const CREDENTIALS_FILE: &str = "credentials.json";

/// A key as the two files name it.
pub struct HostKey<'a> {
    pub endpoint: &'a str,
    pub bucket: &'a str,
    pub rights: &'a KeyRights,
    pub access_key_id: &'a str,
    pub secret_access_key: &'a str,
    /// When the key ends.
    pub expires_at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
}

/// The text of `drive.json`. It holds no secret: the folder and the right are there for `azdrive`,
/// which names its backups below the folder and asks the drive for nothing the key may not do.
pub fn link_text(k: &HostKey<'_>) -> String {
    let id = k.bucket.strip_prefix("d-");
    let drive = id.map(|id| format!("d_{id}")).unwrap_or_default();
    pretty(&Link {
        version: 1,
        drive: &drive,
        endpoint: k.endpoint,
        region: "us-east-1",
        bucket: k.bucket,
        path_style: true,
        prefix: k.rights.prefix.as_deref().unwrap_or_default(),
        rights: k.rights.perms.as_str(),
    })
}

/// The text of `credentials.json`.
pub fn credentials_text(k: &HostKey<'_>) -> String {
    pretty(&Credentials {
        access_key_id: k.access_key_id,
        secret_access_key: k.secret_access_key.into(),
        expire: k.expires_at.max(azlin_proto::units::UnixSecs::new(0)),
    })
}

/// `drive.json`: the fields in the order they are written, which a map does not keep.
#[derive(serde::Serialize)]
struct Link<'a> {
    version: u32,
    drive: &'a str,
    endpoint: &'a str,
    region: &'a str,
    bucket: &'a str,
    path_style: bool,
    prefix: &'a str,
    rights: &'a str,
}

/// `credentials.json`.
#[derive(serde::Serialize)]
struct Credentials<'a> {
    access_key_id: &'a str,
    /// The file is the place the secret belongs in.
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    secret_access_key: azlin_proto::Secret<String>,
    expire: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
}

fn pretty(file: &impl serde::Serialize) -> String {
    let mut text = serde_json::to_string_pretty(file).unwrap_or_default();
    text.push('\n');
    text
}

/// A folder the two files can go into, looked at before the key exists.
#[derive(Debug)]
pub struct Place {
    dir: PathBuf,
}

impl Place {
    /// `dir`, made (mode 0700) when it is not there.
    ///
    /// # Errors
    ///
    /// The folder cannot be made, or one of the two files is in it.
    pub fn new(dir: &Path) -> anyhow::Result<Place> {
        if !dir.is_dir() {
            make_private_dir(dir)
                .map_err(|e| anyhow::anyhow!("{} cannot be made: {e}", dir.display()))?;
        }
        for name in [LINK_FILE, CREDENTIALS_FILE] {
            let path = dir.join(name);
            anyhow::ensure!(
                std::fs::symlink_metadata(&path).is_err(),
                "{} is there already: it is not replaced, name another folder",
                path.display()
            );
        }
        Ok(Place {
            dir: dir.to_path_buf(),
        })
    }

    /// Writes both files, the key first: a link without its key is a file to delete, a key nobody
    /// has the file of is a key to revoke, and the caller revokes it when this fails.
    ///
    /// # Errors
    ///
    /// A file cannot be written; what was written of the pair is taken away again.
    pub fn write(&self, k: &HostKey<'_>) -> anyhow::Result<[PathBuf; 2]> {
        let creds = self.dir.join(CREDENTIALS_FILE);
        let link = self.dir.join(LINK_FILE);
        write_new(&creds, &credentials_text(k))
            .map_err(|e| anyhow::anyhow!("{}: {e}", creds.display()))?;
        if let Err(e) = write_new(&link, &link_text(k)) {
            // the file this run made itself
            let _ = std::fs::remove_file(&creds);
            anyhow::bail!("{}: {e}", link.display());
        }
        Ok([link, creds])
    }
}

/// A new file for the owner alone; one that is there, or a link that leads somewhere, is refused.
fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path)?;
    let done = f.write_all(text.as_bytes()).and_then(|()| f.sync_all());
    if done.is_err() {
        // half a file of ours: `create_new` made it in this call
        let _ = std::fs::remove_file(path);
    }
    done
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

#[cfg(test)]
#[path = "backup_host_tests.rs"]
mod tests;

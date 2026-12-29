//! The node.toml of each release on a volume of the node (S0208).
//!
//! A release refuses a node.toml with a name that it does not know. So a newer release must be able to
//! write a new name without stopping the older one, which starts again after a rollback. Each slot of the
//! ESP therefore has a node.toml of its own, beside its kernel:
//!
//! ```text
//! azlin/node.toml          from the installation; for a slot that has none of its own
//! azlin/slot-a/node.toml
//! azlin/slot-b/node.toml   written by the update that filled the slot
//! ```
//!
//! An update copies the settings of the running release into the slot of the new one ([`copy`]). A change
//! that the store asks for goes into the file of the running release, and into the others as far as they
//! have a name for it (`s3d::admin::Files`).

use std::io;
use std::path::{Path, PathBuf};

use azlin_proto::node_toml::names_that_differ;

use crate::contract::files::NODE_TOML_MAX as CAP;
use crate::util::durable::DurableFile;
use crate::util::safe_fs::read_regular_string;

/// The node.toml from the installation, below the mount point.
const INSTALLED: &str = "azlin/node.toml";
const SLOTS: [&str; 2] = ["a", "b"];

fn of_slot(slot: &str) -> String {
    format!("azlin/slot-{slot}/node.toml")
}

/// The node.toml that the release in `slot` starts with, on the volume mounted at `root`: where it is, and
/// its text. An empty file counts as none: somebody is still writing the disk.
pub fn look(root: &Path, slot: &str) -> (PathBuf, io::Result<String>) {
    for name in [of_slot(slot).as_str(), INSTALLED] {
        let file = root.join(name);
        match read_regular_string(&file, CAP) {
            Ok(text) if text.trim().is_empty() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            found => return (file, found),
        }
    }
    (
        root.join(INSTALLED),
        Err(io::Error::from(io::ErrorKind::NotFound)),
    )
}

/// What to say when the release in `slot` starts with settings of its own and `azlin/node.toml` beside
/// them says something else. Example: a person writes a new gateway into `azlin/node.toml`, and the node
/// still uses the old one.
///
/// The store writes its changes into both files. A name that `azlin/node.toml` lacks it writes only into
/// the file that counts, so a name that stands only there is no change by hand.
pub fn passed_over(root: &Path, slot: &str) -> Option<String> {
    let (own, text) = look(root, slot);
    let installed = root.join(INSTALLED);
    if own == installed {
        return None;
    }
    let other = read_regular_string(&installed, CAP).ok()?;
    let differs = match names_that_differ(&other, &text.ok()?) {
        Ok(names) if names.is_empty() => return None,
        Ok(names) => format!("has something else for {}", names.join(", ")),
        Err(why) => format!("cannot be compared with it ({why})"),
    };
    Some(format!(
        "{} counts. {INSTALLED} beside it {differs}: a change by hand belongs into the first",
        of_slot(slot)
    ))
}

/// The other node.toml files of the volume at `root`: those the release in `slot` does not start with.
/// A name in the list may have no file.
pub fn others(root: &Path, slot: &str) -> Vec<PathBuf> {
    let (own, _) = look(root, slot);
    SLOTS
        .iter()
        .map(|slot| root.join(of_slot(slot)))
        .chain([root.join(INSTALLED)])
        .filter(|file| *file != own)
        .collect()
}

/// Gives the slot `to` the settings that the release in `from` runs with, on the volume at `root`. A volume
/// without a node.toml (the settings came from another place) gets none, and one that an earlier update
/// left in the slot goes.
///
/// # Errors
/// The node.toml does not read, or the new one is not written.
pub fn copy(root: &Path, from: &str, to: &str) -> io::Result<()> {
    let into = DurableFile::secret(root.join(of_slot(to)));
    match look(root, from) {
        (_, Ok(text)) => into.replace(text.as_bytes()),
        (_, Err(e)) if e.kind() == io::ErrorKind::NotFound => into.remove(),
        (file, Err(e)) => Err(io::Error::new(e.kind(), format!("{}: {e}", file.display()))),
    }
}

#[cfg(test)]
#[path = "own_settings_test.rs"]
mod tests;

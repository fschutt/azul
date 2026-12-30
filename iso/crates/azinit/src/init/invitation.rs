//! What a new server is given before its first start: `azlin/node.json` on its boot partition.
//!
//! The set-up program writes the file from the rescue system of the provider. Its form and its place are in [`node_json`], which both programs use:
//! when each had its own, a server started and waited for a file with another name.
//!
//! A node that has a `node.toml` does not look here.

use std::{io, path::Path};

use azlin_proto::node_json::{self, Given, NodeJson, Refused, FILE, MOST};

use crate::util::safe_fs::read_regular;

/// What a volume holds of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invitation {
    /// No file, or the spaces that the image brings.
    NotYet,
    Here(Box<NodeJson>),
    /// Why, for the screen. No part of the file is in it, because the file holds a secret.
    Refused(String),
}

/// Reads the file of the volume that is mounted at `root`.
#[must_use]
pub fn on(root: &Path) -> Invitation {
    match read_regular(&root.join(FILE), MOST as u64) {
        Ok(file) => given(&file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Invitation::NotYet,
        Err(e) => Invitation::Refused(format!("{FILE} cannot be read: {e}")),
    }
}

/// The same for a file that came another way, such as from the host of a virtual machine.
#[must_use]
pub fn given(file: &[u8]) -> Invitation {
    match node_json::read(file) {
        Ok(Given::Here(node)) => Invitation::Here(Box::new(node)),
        Ok(Given::NotYet) => Invitation::NotYet,
        Err(Refused::TooLong) => Invitation::Refused(format!("{FILE} is longer than {MOST} bytes")),
        Err(Refused::NotThis) => Invitation::Refused(format!(
            "{FILE} is not a file that this release knows. AzCtl makes a new one"
        )),
    }
}

#[cfg(test)]
#[path = "invitation_test.rs"]
mod tests;

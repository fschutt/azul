//! Whose disks these are (ARCH27 C36, CHAOS27 bad-config round 2). Every data directory and the
//! metadata SSD carry the id of the node that first started on them ([`OWNER_FILE`]). A
//! `node.toml` copied from another server (its node id and seed) on this server's disks would
//! start as that node over this one's metadata and shards, and two processes would speak for one
//! node. So the node takes only the directories it owns or that are new (marked now), leaves out
//! another node's (a disk moved from another server: its groups heal around it) with a `data_dir`
//! event, and does not start without one of its own, nor on another node's metadata SSD.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

use std::path::{Path, PathBuf};

use crate::util::durable::DurableFile;

/// The file in a data directory (and on the metadata SSD) naming the node it belongs to.
pub const OWNER_FILE: &str = "azlin-node-owner";

/// What a directory says about its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// This node's.
    Ours,
    /// Nobody's yet: a new disk, or one from before the mark.
    New,
    /// Another node's, by its id.
    Other(u64),
    /// A mark that cannot be read: whose it is is not known.
    Unreadable(String),
}

/// The owner `dir`'s mark names, against node `node_id`.
pub fn owner_of(dir: &Path, node_id: u64) -> Owner {
    let path = dir.join(OWNER_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => match parse(&text) {
            Some(id) if id == node_id => Owner::Ours,
            Some(id) => Owner::Other(id),
            None => Owner::Unreadable(format!("{} names no node_id", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Owner::New,
        Err(e) => Owner::Unreadable(format!("{}: {e}", path.display())),
    }
}

/// The node id of a mark's text (`node_id = <n>`).
fn parse(text: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        l.trim()
            .strip_prefix("node_id")?
            .trim()
            .strip_prefix('=')?
            .trim()
            .parse()
            .ok()
    })
}

/// Marks `dir` as node `node_id`'s (made when missing).
pub fn mark(dir: &Path, node_id: u64) -> std::io::Result<()> {
    let body = format!(
        "# The node whose disk this is: a node.toml of another node does not start on it (azinit).\nnode_id = {node_id}\n"
    );
    DurableFile::new(dir.join(OWNER_FILE)).replace_creating_dirs(body.as_bytes())
}

/// The data directories node `node_id` starts with: its own, and new ones, marked now. Another
/// node's, or one whose mark does not read, is left out with a `data_dir` event.
///
/// # Errors
/// Not one directory of this node's: the node does not start (a node.toml of another server on
/// this one's disks).
pub fn owned_dirs(dirs: Vec<PathBuf>, node_id: u64) -> anyhow::Result<Vec<PathBuf>> {
    let mut owned = Vec::new();
    let mut refused = Vec::new();
    for d in dirs {
        let why = match owner_of(&d, node_id) {
            Owner::Ours => {
                owned.push(d);
                continue;
            }
            Owner::New => {
                if let Err(e) = mark(&d, node_id) {
                    // marked at the next start; the directory is this node's either way
                    log::warn!(target: "azlin::data_dir", "{}: not marked as node {node_id}'s: {e}", d.display());
                }
                owned.push(d);
                continue;
            }
            Owner::Other(id) => format!(
                "{} belongs to node {id}, and node.toml is node {node_id}'s",
                d.display()
            ),
            Owner::Unreadable(why) => format!("{why}: whose disk it is is not known"),
        };
        crate::event!(
            log::Level::Error,
            "data_dir",
            "{why}; the node starts without it"
        );
        refused.push(why);
    }
    anyhow::ensure!(
        !owned.is_empty(),
        "node {node_id} owns none of its data directories ({}): a node.toml of another server? Put this server's node.toml back; the node does not start",
        refused.join("; ")
    );
    Ok(owned)
}

/// The metadata SSD `dir`: this node's or new (marked now).
///
/// # Errors
/// Another node's metadata, or a mark that does not read: the node does not start on it.
pub fn check_meta(dir: &Path, node_id: u64) -> anyhow::Result<()> {
    match owner_of(dir, node_id) {
        Owner::Ours => Ok(()),
        Owner::New => {
            if let Err(e) = mark(dir, node_id) {
                log::warn!(target: "azlin::data_dir", "{}: not marked as node {node_id}'s: {e}", dir.display());
            }
            Ok(())
        }
        Owner::Other(id) => anyhow::bail!(
            "the metadata SSD {} belongs to node {id}, and node.toml is node {node_id}'s: a node.toml of another server? The node does not start",
            dir.display()
        ),
        Owner::Unreadable(why) => anyhow::bail!(
            "the metadata SSD's owner mark does not read ({why}): the node does not start on metadata it may not own"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(root: &Path, n: usize) -> Vec<PathBuf> {
        (0..n)
            .map(|i| {
                let d = root.join(format!("azlin-data{i}"));
                std::fs::create_dir_all(&d).unwrap();
                d
            })
            .collect()
    }

    /// CHAOS27 bad-config round 2: a follower restarted with another node's node_id and seed on
    /// its own disks must never serve as that node.
    #[test]
    fn c36_a_node_toml_of_another_node_does_not_start_on_this_nodes_disks() {
        let root = tempfile::tempdir().unwrap();
        let ds = dirs(root.path(), 3);
        // the first start marks every disk as node 2's
        assert_eq!(owned_dirs(ds.clone(), 2).unwrap(), ds);
        for d in &ds {
            assert_eq!(owner_of(d, 2), Owner::Ours, "{}", d.display());
        }
        // a restart of node 2 takes them all again
        assert_eq!(owned_dirs(ds.clone(), 2).unwrap(), ds);
        // node 1's node.toml on node 2's disks: no start, the owner named
        let err = format!("{:#}", owned_dirs(ds.clone(), 1).unwrap_err());
        assert!(
            err.contains("belongs to node 2") && err.contains("does not start"),
            "{err}"
        );
        for d in &ds {
            assert_eq!(owner_of(d, 2), Owner::Ours, "the marks stay node 2's");
        }
    }

    #[test]
    fn c36_a_disk_of_another_node_or_with_a_mark_that_does_not_read_is_left_out() {
        let root = tempfile::tempdir().unwrap();
        let ds = dirs(root.path(), 3);
        owned_dirs(ds.clone(), 2).unwrap();
        // a disk moved in from node 7, and one whose mark rotted
        mark(&ds[1], 7).unwrap();
        std::fs::write(ds[2].join(OWNER_FILE), "\u{0}\u{1}garbage").unwrap();
        assert_eq!(owner_of(&ds[1], 2), Owner::Other(7));
        assert!(matches!(owner_of(&ds[2], 2), Owner::Unreadable(_)));
        assert_eq!(owned_dirs(ds.clone(), 2).unwrap(), vec![ds[0].clone()]);
        // neither was taken over: node 7's disk still names node 7
        assert_eq!(owner_of(&ds[1], 7), Owner::Ours);
        // a new disk beside them is marked and taken
        let fresh = root.path().join("azlin-data9");
        std::fs::create_dir_all(&fresh).unwrap();
        let got = owned_dirs(vec![ds[0].clone(), fresh.clone()], 2).unwrap();
        assert_eq!(got, vec![ds[0].clone(), fresh.clone()]);
        assert_eq!(owner_of(&fresh, 2), Owner::Ours);
    }

    #[test]
    fn c36_another_nodes_metadata_ssd_stops_the_start() {
        let root = tempfile::tempdir().unwrap();
        let meta = root.path().join("meta");
        check_meta(&meta, 4).unwrap();
        assert_eq!(owner_of(&meta, 4), Owner::Ours, "a new SSD is marked");
        check_meta(&meta, 4).unwrap();
        let err = format!("{:#}", check_meta(&meta, 5).unwrap_err());
        assert!(err.contains("belongs to node 4"), "{err}");
    }
}

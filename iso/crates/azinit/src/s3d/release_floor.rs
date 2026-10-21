//! The node's release floor: the highest release version it has run, kept in [`FILE`] on its first
//! data disk. The node never downgrades by itself, so an upgrade to a signed version below the
//! floor is refused. Otherwise anyone who can write to Turso could point `desired_release` at an
//! older signed release with a known bug. The operator can allow one exact lower version through
//! the admin port (`POST /admin/allow-downgrade`, `azctl rollback`); Turso can never grant that.
//!
//! Only ordered versions count (`azlin_proto::release::version_key`). Test labels never move the
//! floor and are never refused.

use std::path::Path;

use azlin_proto::release;
use serde::{Deserialize, Serialize};

/// The floor's file, next to `control-cache.json`.
pub const FILE: &str = "release-floor.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Floor {
    /// The highest ordered version this node ran. None before the first. [`Floor::refuses`]
    /// compares against it.
    #[serde(default)]
    pub highest: Option<String>,
    /// A lower version the operator allowed once (`azctl rollback`). Used up when it runs.
    #[serde(default)]
    pub allow: Option<String>,
}

impl Floor {
    /// The floor in `path`; none yet (or unreadable): no floor.
    pub fn load(path: &Path) -> Floor {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let body = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::util::safe_fs::write_atomic(path, &body)
    }

    /// The node runs `release`: the floor rises to it; an allowed downgrade that now runs becomes
    /// the floor and the permission is used up. Whether anything changed.
    pub fn ran(&mut self, release: &str) -> bool {
        if self.allow.as_deref() == Some(release) {
            self.highest = Some(release.to_string());
            self.allow = None;
            return true;
        }
        if release::version_key(release).is_none() {
            return false;
        }
        let higher = match &self.highest {
            Some(h) => release::is_downgrade(h, release),
            None => true,
        };
        if higher {
            self.highest = Some(release.to_string());
        }
        higher
    }

    /// Why an upgrade to `want` is refused: an ordered version below the floor that the operator
    /// did not allow.
    pub fn refuses(&self, want: &str) -> Option<String> {
        let floor = self.highest.as_deref()?;
        if !release::is_downgrade(want, floor) || self.allow.as_deref() == Some(want) {
            return None;
        }
        Some(format!(
            "{want} is below {floor}, the highest release this node ran: a downgrade needs \
             `azctl rollback {want}` (the admin port allows it), never Turso alone"
        ))
    }

    /// The operator allows `version` once (it may be below the floor).
    pub fn allow(&mut self, version: &str) {
        self.allow = Some(version.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_rises_with_every_release_run_and_never_falls_by_itself() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(FILE);
        let mut f = Floor::load(&p);
        assert_eq!(f, Floor::default(), "no file: no floor");
        assert!(f.ran("v2"));
        assert!(!f.ran("v1"), "a lower release does not lower it");
        assert!(!f.ran("v-chaos-7"), "a test label does not move it");
        assert!(f.ran("v2.1"));
        f.save(&p).unwrap();
        assert_eq!(Floor::load(&p).highest.as_deref(), Some("v2.1"));
    }

    /// Deleting nothing and corrupting one file must not remove the downgrade protection: a
    /// floor file that exists and does not read refuses every upgrade until an operator looks.
    #[test]
    fn a_floor_file_that_does_not_read_lifts_nothing_and_refuses_every_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(FILE);
        std::fs::write(&p, "not json").unwrap();
        let mut f = Floor::load(&p);
        assert!(f.refuses("v3").is_some(), "a corrupt floor is no open floor");
        assert!(f.refuses("v0.1").is_some());
        assert!(!f.ran("v9"), "running a release does not paper over it");
        assert!(f.refuses("v9.1").is_some());
        // missing: the first boot, legitimately open
        assert_eq!(Floor::load(&dir.path().join("none")).refuses("v1"), None);
    }

    #[test]
    fn a_downgrade_is_refused_unless_the_operator_allowed_that_very_version() {
        let mut f = Floor::default();
        f.ran("v2");
        let why = f.refuses("v1").expect("refused");
        assert!(why.contains("v2"), "{why}");
        assert_eq!(f.refuses("v2"), None);
        assert_eq!(f.refuses("v3"), None);
        assert_eq!(f.refuses("v-chaos-9"), None, "labels are not ordered");
        f.allow("v1");
        assert_eq!(f.refuses("v1"), None, "allowed");
        assert!(f.refuses("v1.5").is_some(), "only the allowed version");
        assert!(f.ran("v1"), "the rollback ran");
        assert_eq!(
            (f.highest.as_deref(), f.allow.as_deref()),
            (Some("v1"), None)
        );
        assert!(f.refuses("v0.9").is_some());
        assert_eq!(f.refuses("v2"), None, "forward again");
    }
}

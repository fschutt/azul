//! The node's release floor: the highest release version it has run, kept in [`FILE`] in the
//! node's state home, beside its metadata (`s3d::state_home`; before R01 the first data disk). The node never downgrades by itself, so an upgrade to a signed version below the
//! floor is refused before anything is fetched. Otherwise anyone who can write to Turso could
//! point `desired_release` at an older signed release with a known bug. The operator can allow one
//! exact lower version through the admin port (`POST /admin/allow-downgrade`, `azctl rollback`)
//! with a permission a release key signed; Turso can never grant that.
//!
//! This is s3d's early answer. init checks the same rule again before it stages a kernel, against
//! its own floor in the ESP, which s3d cannot write (`azlin_proto::release::handover_allowed`).
//!
//! Only ordered versions count (`azlin_proto::release::version_key`). Test labels never move the
//! floor.

use std::path::Path;

use azlin_proto::release;
use serde::{Deserialize, Serialize};

/// The floor's file, next to `control-cache.json`.
pub const FILE: &str = "release-floor.json";

/// How long a downgrade the operator allowed stays allowed: `azctl rollback` is for now, not a
/// standing licence that a later Turso change of `desired_release` could use (DURABLE27 round 2:
/// an allowance never expired).
pub const ALLOW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::hours(7 * 24);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Floor {
    /// The highest ordered version this node ran. None before the first. [`Floor::refuses`]
    /// compares against it.
    #[serde(default)]
    pub highest: Option<String>,
    /// A lower version the operator allowed once (`azctl rollback`). Used up when it runs.
    #[serde(default)]
    pub allow: Option<String>,
    /// The downgrade permission a release key signed for [`Floor::allow`]. s3d hands it to init
    /// with the kernel (`downgrade.sig`), which checks it again; without it init refuses.
    #[serde(default)]
    pub permission: Option<String>,
    /// Until when [`Floor::allow`] holds (unix seconds). An allowance without one (written before
    /// the expiry) holds no more.
    #[serde(default)]
    pub allow_until: Option<i64>,
    /// Set when the file exists and does not read: why. Such a floor refuses every upgrade and is
    /// never saved over, so a deleted or corrupted file cannot quietly lift the floor. Not stored.
    #[serde(skip)]
    pub unreadable: Option<String>,
}

impl Floor {
    /// The floor in `path`. No file: no floor yet (the first start, legitimately open). A file
    /// that does not read or parse: a floor that refuses everything ([`Floor::unreadable`]).
    pub fn load(path: &Path) -> Floor {
        let broken = |why: String| Floor {
            unreadable: Some(format!("{}: {why}", path.display())),
            ..Floor::default()
        };
        match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| broken(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Floor::default(),
            Err(e) => broken(e.to_string()),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(why) = &self.unreadable {
            return Err(std::io::Error::other(format!(
                "the floor did not read ({why}), it is not saved over"
            )));
        }
        let body = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        crate::util::durable::DurableFile::new(path).replace(&body)
    }

    /// The node runs `release`: the floor rises to it; an allowed downgrade that now runs becomes
    /// the floor and the permission is used up. Whether anything changed. An unreadable floor does
    /// not change.
    pub fn ran(&mut self, release: &str) -> bool {
        if self.unreadable.is_some() {
            return false;
        }
        if self.allow.as_deref() == Some(release) {
            self.highest = Some(release.to_string());
            self.allow = None;
            self.permission = None;
            self.allow_until = None;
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
    /// did not allow, or any version while the floor does not read.
    pub fn refuses(&self, want: &str) -> Option<String> {
        if let Some(why) = &self.unreadable {
            return Some(format!(
                "the release floor does not read ({why}): no upgrade until an operator allows \
                 one (`azctl rollback {want} --permission <file>` replaces the floor)"
            ));
        }
        let floor = self.highest.as_deref()?;
        if !release::is_downgrade(want, floor)
            || self.allowed(want, azlin_proto::units::UnixSecs::new(crate::util::now()))
        {
            return None;
        }
        Some(format!(
            "{want} is below {floor}, the highest release this node ran: a downgrade needs \
             `azctl rollback {want} --permission <file>` (the admin port allows it), never Turso \
             alone"
        ))
    }

    /// The operator allows `version` once (it may be below the floor), with the release key's
    /// signed `permission` for it.
    pub fn allow(&mut self, version: &str, permission: &str) {
        self.allow = Some(version.to_string());
        self.permission = Some(permission.to_string());
        self.allow_until = Some(crate::util::now().saturating_add(ALLOW_SECS.to_i64()));
    }

    /// Whether the operator allowed `version` and the allowance still holds at `now`.
    pub fn allowed(
        &self,
        version: &str,
        now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
    ) -> bool {
        let now = now.get();
        self.allow.as_deref() == Some(version) && self.allow_until.is_some_and(|until| now < until)
    }

    /// The permission to hand to init with a kernel for `version`, if the operator allowed it and
    /// the allowance still holds.
    pub fn permission_for(&self, version: &str) -> Option<&str> {
        self.allowed(
            version,
            azlin_proto::units::UnixSecs::new(crate::util::now()),
        )
        .then_some(self.permission.as_deref())
        .flatten()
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
        assert!(
            f.refuses("v3").is_some(),
            "a corrupt floor is no open floor"
        );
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
        f.allow("v1", "azlin-downgrade-v1 k v1 s");
        assert_eq!(f.permission_for("v1"), Some("azlin-downgrade-v1 k v1 s"));
        assert_eq!(f.permission_for("v1.5"), None);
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

    /// DURABLE27 round 2 (a K4 pattern): an allowed downgrade never expired, so a rollback the
    /// operator allowed once stayed a licence a later Turso change of `desired_release` could use.
    /// It holds for ALLOW_SECS; one written before the expiry holds no more.
    #[test]
    fn round2_an_allowed_downgrade_expires() {
        let mut f = Floor {
            highest: Some("2026.10.30".into()),
            ..Floor::default()
        };
        f.allow("2026.10.20", "azlin-downgrade-v1 k 2026.10.20 s");
        let now = crate::util::now();
        assert!(f.allowed("2026.10.20", azlin_proto::units::UnixSecs::new(now)));
        assert_eq!(f.refuses("2026.10.20"), None);
        assert!(
            !f.allowed(
                "2026.10.20",
                azlin_proto::units::UnixSecs::new(now + ALLOW_SECS.to_i64() + 1)
            ),
            "the allowance never expired"
        );
        f.allow_until = Some(now - 1);
        assert!(
            f.refuses("2026.10.20").is_some(),
            "an expired allowance let the downgrade through"
        );
        assert_eq!(f.permission_for("2026.10.20"), None);
        // an allowance from before the expiry, as read from an old file
        let old: Floor = serde_json::from_str(
            r#"{"highest":"2026.10.30","allow":"2026.10.20","permission":"p"}"#,
        )
        .unwrap();
        assert!(old.refuses("2026.10.20").is_some());
    }
}

//! Restore announcements: a signed word that a bucket was restored, so the clients accept the
//! older index they now see as a restore instead of refusing it as a rollback.
//!
//! A client refuses an index older than the last one it saw: a server that answers with an old
//! index (replayed, rolled back) would otherwise resurrect deleted files and turn every edit
//! since into a conflict copy. A restore from the off-site copy, which lags, looks exactly the
//! same. So each restore is announced: `azctl` (the operator, after `offsite restore`) or the
//! token server (when it queues a drive's point-in-time restore) writes a row whose `epoch` is
//! one above the bucket's newest, signed by a token-master generation. The token server answers
//! the newest verified one in every refresh and in the drive's info (`restore`); a client whose
//! base saw an older epoch takes the next older index it meets as that restore, sends again what
//! the restore lacks, and records the epoch, so the same announcement never excuses a second
//! rollback.
//!
//! ```text
//!   table     restore_announcements(bucket, epoch, kind, as_of, prefix, announced_at,
//!             announced_by, sig), primary key (bucket, epoch)
//!   signed    Msg("restore_announcements") text bucket, int epoch, text kind, int|null as_of,
//!             text prefix, int announced_at, text announced_by   (rowsig::Msg's encoding)
//!   sig       Ed25519 of a token-master generation, base64 (MasterKey::sign_row)
//!   answer    "restore": {"epoch", "kind", "as_of", "prefix", "announced_at", "generation",
//!             "sig"} or null; times RFC 3339
//! ```

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::args;
use crate::hrana::{Client, HranaError, HttpPost, Row, Stmt};
use crate::master::MasterKey;
use crate::rowsig::Msg;

/// The server was rebuilt from its off-site copy (`azctl offsite restore`).
pub const KIND_OFFSITE: &str = "offsite";
/// The drive's own restore of a prefix as of a moment (`POST /v1/drives/{id}/restore`, D38).
pub const KIND_POINT_IN_TIME: &str = "point_in_time";

/// The newest rows the answer looks through for one a master signed.
pub const SELECT_SQL: &str = "select bucket, epoch, kind, as_of, prefix, announced_at, announced_by, sig from restore_announcements where bucket = ? order by epoch desc limit 16";

/// Tries to take the next epoch before two writers' race is given up.
const RACE_TRIES: usize = 4;

/// One announcement, the fields its signature covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    pub bucket: String,
    /// One above the bucket's newest announcement when it was written; the clients compare it
    /// with the epoch their base saw.
    pub epoch: i64,
    /// [`KIND_OFFSITE`] or [`KIND_POINT_IN_TIME`].
    pub kind: String,
    /// The moment the restored data is from (unix seconds): the copy's newest version for an
    /// off-site restore, the requested moment for a point-in-time one; none when not known.
    pub as_of: Option<i64>,
    /// The key prefix the restore covered; empty for the whole bucket.
    pub prefix: String,
    pub announced_at: i64,
    /// Who announced it, as the drive's log names actors (`ctl`, `device`, `token-server`).
    pub announced_by: String,
}

impl Announcement {
    /// The bytes the signature covers.
    pub fn msg(&self) -> Vec<u8> {
        Msg::new("restore_announcements")
            .text(&self.bucket)
            .int(self.epoch)
            .text(&self.kind)
            .opt_int(self.as_of)
            .text(&self.prefix)
            .int(self.announced_at)
            .text(&self.announced_by)
            .bytes()
    }

    /// The insert of this announcement, signed by `master`. It fails on a taken epoch (the
    /// primary key), so two writers never share one.
    pub fn insert(&self, master: &MasterKey) -> Stmt {
        let sig = master.sign_row(&self.msg());
        Stmt::new(
            "insert into restore_announcements(bucket, epoch, kind, as_of, prefix, announced_at, announced_by, sig) values(?,?,?,?,?,?,?,?)",
            args![
                self.bucket.clone(),
                self.epoch,
                self.kind.clone(),
                self.as_of,
                self.prefix.clone(),
                self.announced_at,
                self.announced_by.clone(),
                sig
            ],
        )
    }

    /// The announcement of a row of [`SELECT_SQL`], and its signature.
    pub fn of_row(r: &Row<'_>) -> (Announcement, Option<String>) {
        (
            Announcement {
                bucket: r.str("bucket"),
                epoch: r.i64("epoch"),
                kind: r.str("kind"),
                as_of: r.opt_i64("as_of"),
                prefix: r.str("prefix"),
                announced_at: r.i64("announced_at"),
                announced_by: r.str("announced_by"),
            },
            r.opt_str("sig"),
        )
    }

    /// What a client gets (`restore` in the refresh and the drive's info).
    pub fn answer(&self, generation: u32, sig: &str) -> J {
        json!({
            "epoch": self.epoch,
            "kind": self.kind,
            "as_of": self.as_of.map(crate::time::rfc3339),
            "prefix": self.prefix,
            "announced_at": crate::time::rfc3339(self.announced_at),
            "generation": generation,
            "sig": sig,
        })
    }
}

/// The newest announcement among `rows` (newest first) that one of `masters` signed, with the
/// generation that signed it. A row without a valid signature is skipped: a database writer can
/// plant rows, never one that excuses a rollback.
pub fn newest_verified(
    rows: &[(Announcement, Option<String>)],
    masters: &[MasterKey],
) -> Option<(Announcement, u32, String)> {
    let mut sorted: Vec<&(Announcement, Option<String>)> = rows.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.0.epoch));
    sorted.into_iter().find_map(|(a, sig)| {
        let sig = sig.as_deref()?;
        let msg = a.msg();
        masters
            .iter()
            .find(|m| crate::keys::ed::verify_b64(&m.public_b64(), &msg, sig).is_ok())
            .map(|m| (a.clone(), m.gen, sig.to_string()))
    })
}

/// The newest verified announcement of `bucket` as a client gets it, or null: null means the table
/// was read and holds no announcement a master signed. A database that lacks the table (or a
/// column of it) is an error and no null: the answer is what excuses a rollback, so "no restore
/// was announced" read from a database that is not whole sends a customer's restored drive to a
/// refusal with no page (X-AR3-N6). The token server answers 503 (`db_err`) and its tick pages the
/// schema that is behind (`Service::schema_problems`).
pub async fn answer_for<H: HttpPost>(
    db: &Client<H>,
    bucket: &str,
    masters: &[MasterKey],
) -> Result<J, HranaError> {
    let rows = db.query(SELECT_SQL, args![bucket]).await?;
    let all: Vec<(Announcement, Option<String>)> =
        rows.iter().map(|r| Announcement::of_row(&r)).collect();
    Ok(newest_verified(&all, masters)
        .map(|(a, generation, sig)| a.answer(generation, &sig))
        .unwrap_or(J::Null))
}

/// Writes the next announcement of `bucket`, signed by `master`: its epoch one above every row
/// of the bucket (signed or not, so a planted row only pushes the epoch up and never takes the
/// one a real announcement needs). Another writer that took the epoch first makes it try the
/// next one.
#[allow(clippy::too_many_arguments)]
pub async fn announce<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    bucket: &str,
    kind: &str,
    as_of: Option<i64>,
    prefix: &str,
    by: &str,
    now: i64,
) -> Result<Announcement, HranaError> {
    let mut last = None;
    for _ in 0..RACE_TRIES {
        let rows = db
            .query(
                "select coalesce(max(epoch), 0) as e from restore_announcements where bucket = ?",
                args![bucket],
            )
            .await?;
        let a = Announcement {
            bucket: bucket.to_string(),
            epoch: rows.first().map_or(0, |r| r.i64("e")).saturating_add(1),
            kind: kind.to_string(),
            as_of,
            prefix: prefix.to_string(),
            announced_at: now,
            announced_by: by.to_string(),
        };
        let ins = a.insert(master);
        match db.execute(&ins.sql, ins.args).await {
            Ok(_) => return Ok(a),
            Err(HranaError::Stmt(msg, sql)) if msg.to_ascii_lowercase().contains("unique") => {
                last = Some(HranaError::Stmt(msg, sql));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| HranaError::Protocol("no epoch could be taken".into())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn master(gen: u32, seed: u8) -> MasterKey {
        MasterKey::new(gen, [seed; 32])
    }

    fn ann(epoch: i64) -> Announcement {
        Announcement {
            bucket: "d-x".into(),
            epoch,
            kind: KIND_OFFSITE.into(),
            as_of: Some(1_000),
            prefix: String::new(),
            announced_at: 2_000,
            announced_by: "ctl".into(),
        }
    }

    fn signed(a: Announcement, m: &MasterKey) -> (Announcement, Option<String>) {
        let sig = m.sign_row(&a.msg());
        (a, Some(sig))
    }

    /// Only a master's signature makes an announcement count, and the newest signed one wins: a
    /// planted row with a higher epoch, or one whose fields were changed after signing, does not.
    #[test]
    fn the_newest_announcement_a_master_signed_counts_and_nothing_else() {
        let m = master(1, 7);
        let other = master(1, 9);
        let mut changed = signed(ann(3), &m);
        changed.0.prefix = "photos/".into();
        let rows = vec![
            (ann(5), None),
            signed(ann(4), &other),
            changed,
            signed(ann(2), &m),
            signed(ann(1), &m),
        ];
        let (a, generation, _) =
            newest_verified(&rows, std::slice::from_ref(&m)).expect("one verifies");
        assert_eq!((a.epoch, generation), (2, 1));
        assert!(newest_verified(&rows[..3], std::slice::from_ref(&m)).is_none());
    }

    /// Every field is in the signed bytes: no two announcements that differ sign the same.
    #[test]
    fn every_field_is_signed() {
        let base = ann(1);
        let variants = [
            Announcement {
                bucket: "d-y".into(),
                ..base.clone()
            },
            Announcement {
                epoch: 2,
                ..base.clone()
            },
            Announcement {
                kind: KIND_POINT_IN_TIME.into(),
                ..base.clone()
            },
            Announcement {
                as_of: None,
                ..base.clone()
            },
            Announcement {
                prefix: "a/".into(),
                ..base.clone()
            },
            Announcement {
                announced_at: 2_001,
                ..base.clone()
            },
            Announcement {
                announced_by: "device".into(),
                ..base.clone()
            },
        ];
        for v in variants {
            assert_ne!(v.msg(), base.msg(), "{v:?}");
        }
    }

    /// The answer a client gets names the epoch, what was restored and from when, and carries
    /// the signature and its generation, so a client that pins the masters can check it itself.
    #[test]
    fn the_answer_carries_the_epoch_the_restore_and_the_signature() {
        let a = Announcement {
            as_of: Some(1_791_590_400),
            ..ann(3)
        };
        let v = a.answer(2, "c2ln");
        assert_eq!(v["epoch"], 3);
        assert_eq!(v["kind"], "offsite");
        assert_eq!(v["as_of"], crate::time::rfc3339(1_791_590_400));
        assert_eq!(v["generation"], 2);
        assert_eq!(v["sig"], "c2ln");
    }
}

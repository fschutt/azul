//! Leases (ARCH27 RF5): one holder at a time for a long control-plane operation - a bucket move,
//! a token-master rotation, a block rekey, a node replace, the token server's tick - so two
//! operators, or a run beside the remains of a crashed one, never interleave their steps.
//!
//! A lease is a `leases` row: its name, its holder (random per run) and the time it ends. It is
//! taken when there is none, when the one there has ended (a crashed run's), or when it is the
//! holder's own; renewed by its holder while the operation runs; and released at its end. A write
//! that must happen only under the lease carries [`Lease::held`] as a check of its transaction,
//! so a holder whose lease ended (and another took it) writes nothing.

use crate::args;
use crate::hrana::{Check, Client, HranaError, HttpPost};

/// A lease this run holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub name: String,
    pub holder: String,
}

/// What [`take`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// Taken (or renewed: it was the holder's own).
    Ours(Lease),
    /// Another run holds it until `until`.
    Held { holder: String, until: i64 },
}

/// A holder name for this run: what it is and a random part, so two runs never share one.
pub fn holder(what: &str) -> String {
    format!("{what}:{}", crate::random_id("l_"))
}

/// Takes the lease `name` for `holder` until `now + ttl`: when there is none, when the one there
/// ended before `now`, or when it is `holder`'s own already. One statement, so two runs at once
/// cannot both take it.
pub async fn take<H: HttpPost>(
    db: &Client<H>,
    name: &str,
    holder: &str,
    ttl: i64,
    now: i64,
) -> Result<Taken, HranaError> {
    let sql = "insert into leases(name, holder, until, taken_at) values(?, ?, ?, ?) \
               on conflict(name) do update set holder = excluded.holder, until = excluded.until, taken_at = excluded.taken_at \
               where leases.until < ? or leases.holder = excluded.holder";
    let until = now.saturating_add(ttl);
    let changed = db
        .execute(sql, args![name, holder, until, now, now])
        .await?;
    if changed == 1 {
        return Ok(Taken::Ours(Lease {
            name: name.to_string(),
            holder: holder.to_string(),
        }));
    }
    let found = db
        .query(
            "select holder, until from leases where name = ?",
            args![name],
        )
        .await?;
    let row = found.first();
    Ok(Taken::Held {
        holder: row.map(|r| r.str("holder")).unwrap_or_default(),
        until: row.map(|r| r.i64("until")).unwrap_or(0),
    })
}

impl Lease {
    /// Keeps it until `now + ttl`; `false` when it is no longer this holder's (it ended and
    /// another run took it): the operation stops.
    pub async fn renew<H: HttpPost>(
        &self,
        db: &Client<H>,
        ttl: i64,
        now: i64,
    ) -> Result<bool, HranaError> {
        let sql = "update leases set until = ? where name = ? and holder = ? and until >= ?";
        let changed = db
            .execute(
                sql,
                args![
                    now.saturating_add(ttl),
                    self.name.as_str(),
                    self.holder.as_str(),
                    now
                ],
            )
            .await?;
        Ok(changed == 1)
    }

    /// The check that the lease is still this holder's at `now`, for a write that happens only
    /// under it.
    pub fn held(&self, now: i64) -> Check {
        Check::Exists(
            "select 1 from leases where name = ? and holder = ? and until >= ?".into(),
            args![self.name.as_str(), self.holder.as_str(), now],
        )
    }

    /// Gives it up (only this holder's: one another run took over stays).
    pub async fn release<H: HttpPost>(&self, db: &Client<H>) -> Result<(), HranaError> {
        db.execute(
            "delete from leases where name = ? and holder = ?",
            args![self.name.as_str(), self.holder.as_str()],
        )
        .await?;
        Ok(())
    }
}

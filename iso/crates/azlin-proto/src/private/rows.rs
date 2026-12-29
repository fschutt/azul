//! The statements and reads of the drive side that only the token server and AzCtl run (ARCH29 9.12.5, 4PD-9): the token families, their re-MAC at a master
//! rotation, a drive row's insert, read and compare-and-set update. They moved here out of [`crate::rowsig`], which the node imports and which now names no
//! private table (the types, the messages that are signed and the MAC helpers stay there); the node never imports this module (the source gate
//! `private_gates_tests`). The drive row's two methods that write SQL, [`DriveRow::step`] and [`DriveRow::unchanged`], are in an `impl` block here.

use crate::args;
use crate::hrana::{Check, Client, HranaError, HttpPost, Stmt, StmtKind, Tx, TxError, Value};
use crate::master::MasterKey;
use crate::rowsig::{
    ban_msg, claim_msg, conflict, drive_mac_required, drive_msg, family_msg, mac_ok,
    recovery_key_msg, recovery_msg, row_family, row_mac, DriveFields, DriveMacs, DriveRead,
    DriveReading, DriveRow, DriveTrust, FamilyRow, RecoveryKeys, Remaced, VerifiedFamily,
    CAS_TRIES,
};

/// The insert of a new token family, MAC'd by `master`.
pub fn family_insert(master: &MasterKey, f: &FamilyRow) -> Stmt {
    let mac = row_mac(master, &family_msg(f));
    Stmt::new(
        "insert into drive_tokens(family, drive, member, current_hash, generation, used_hashes, created_at, last_used_at, revoked_at, mac, current_used) values(?,?,?,?,?,?,?,?,?,?,?)",
        args![
            f.family.as_str(),
            f.drive.as_str(),
            f.member.as_str(),
            f.current_hash.as_str(),
            f.generation,
            f.used_hashes.as_str(),
            f.created_at,
            f.last_used_at,
            f.revoked_at,
            mac,
            i64::from(f.current_used)
        ],
    )
}

/// A family's token rotated: `new` (the same family, member and drive) replaces `seen`, MAC'd by
/// `master`. A compare-and-swap: it applies to nothing when the family rotated, was revoked or
/// handed to another member since it was seen (zero rows: the caller answers "try again"), so two
/// refreshes of one token never both get a token.
pub fn family_rotate(master: &MasterKey, seen: &VerifiedFamily, new: &FamilyRow) -> Stmt {
    let mac = row_mac(master, &family_msg(new));
    let seen = seen.row();
    Stmt::new(
        "update drive_tokens set current_hash = ?, generation = ?, used_hashes = ?, last_used_at = ?, mac = ?, current_used = ? where family = ? and drive = ? and member = ? and current_hash = ? and generation = ? and revoked_at is null",
        args![
            new.current_hash.as_str(),
            new.generation,
            new.used_hashes.as_str(),
            new.last_used_at,
            mac,
            i64::from(new.current_used),
            seen.family.as_str(),
            seen.drive.as_str(),
            seen.member.as_str(),
            seen.current_hash.as_str(),
            seen.generation
        ],
    )
}

/// The first use of the family's current token, MAC'd by `master`: from then on the token
/// rotated from last is a reuse. Applies only to the row as it was seen.
pub fn family_mark_used(master: &MasterKey, seen: &VerifiedFamily) -> Stmt {
    let used = FamilyRow {
        current_used: true,
        ..seen.row().clone()
    };
    let mac = row_mac(master, &family_msg(&used));
    Stmt::new(
        "update drive_tokens set current_used = 1, mac = ? where family = ? and current_hash = ? and generation = ? and current_used = 0 and revoked_at is null",
        args![
            mac,
            used.family.as_str(),
            used.current_hash.as_str(),
            used.generation
        ],
    )
}

/// A family handed to `member` (a recovery lockdown's pending device becoming the owner), MAC'd by
/// `master`. Applies to nothing when the family rotated or was revoked meanwhile.
pub fn family_hand_over(master: &MasterKey, f: &FamilyRow, member: &str) -> Stmt {
    let to = FamilyRow {
        member: member.to_string(),
        ..f.clone()
    };
    let mac = row_mac(master, &family_msg(&to));
    Stmt::new(
        "update drive_tokens set member = ?, mac = ? where family = ? and member = ? and current_hash = ? and revoked_at is null",
        args![
            member,
            mac,
            f.family.as_str(),
            f.member.as_str(),
            f.current_hash.as_str()
        ],
    )
}

/// Revokes the families `filter` selects that are not revoked yet (`filter_args` its arguments).
/// [`mac_revoked_families`] after it MACs them as revoked.
pub fn family_revoke(filter: &str, filter_args: Vec<Value>, revoked_at: i64, reason: &str) -> Stmt {
    let sql = format!(
        "update drive_tokens set revoked_at = ?, revoked_reason = ? where revoked_at is null and ({filter})"
    );
    let mut all = args![revoked_at, reason];
    all.extend(filter_args);
    Stmt::new(sql, all)
}

/// MACs the families `filter` selects that were revoked at `revoked_at`, as revoked: then a
/// writer who clears `revoked_at` breaks the MAC. A revoked row grants nothing whatever else it
/// says, so every such row gets one (a row a writer planted too).
pub async fn mac_revoked_families<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    revoked_at: i64,
) -> Result<usize, HranaError> {
    let sql = format!("select * from drive_tokens where revoked_at = ? and ({filter})");
    let mut all = args![revoked_at];
    all.extend(filter_args);
    let mut stmts = Vec::new();
    for r in db.query(&sql, all).await?.iter() {
        let f = row_family(&r);
        let mac = row_mac(master, &family_msg(&f));
        let update = "update drive_tokens set mac = ? where family = ? and revoked_at = ?";
        stmts.push(Stmt::new(update, args![mac, f.family, revoked_at]));
    }
    for chunk in stmts.chunks(100) {
        db.execute_many(chunk).await?;
    }
    Ok(stmts.len())
}

/// MACs the token server's rows again with `master` (a rotation, an anchor, a rollout): every
/// unrevoked family and every recovery key whose MAC one of `held` verifies; a row without a MAC
/// only when `adopt` (the rows from before the MACs). Compare-and-swap on the MAC read, so a
/// concurrent rotation keeps its own. A drive with a recovery key that counts says so in its own row
/// from then on ([`RecoveryKeys::HasHad`]).
pub async fn remac_token_rows<H: HttpPost>(
    db: &Client<H>,
    held: &[MasterKey],
    master: &MasterKey,
    adopt: bool,
) -> Result<Remaced, HranaError> {
    let mut out = Remaced::default();
    let mut stmts = Vec::new();
    // the drives with a recovery key that counts
    let mut with_keys = std::collections::BTreeSet::new();
    let sql = "select * from drive_tokens where revoked_at is null";
    for r in db.query(sql, vec![]).await?.iter() {
        let (f, old) = (row_family(&r), r.opt_str("mac"));
        let msg = family_msg(&f);
        let mac = row_mac(master, &msg);
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drive_tokens set mac = ? where family = ? and mac = ?";
            stmts.push(Stmt::new(sql, args![mac, f.family, old]));
            out.families += 1;
        } else if old.is_none() && adopt {
            let sql = "update drive_tokens set mac = ? where family = ? and mac is null and current_hash = ? and generation = ?";
            let row = args![mac, f.family, f.current_hash, f.generation];
            stmts.push(Stmt::new(sql, row));
            out.adopted += 1;
        } else {
            out.left += 1;
        }
    }
    let sql =
        "select id, recovery_pubkey, recovery_mac from drives where recovery_pubkey is not null";
    for r in db.query(sql, vec![]).await?.iter() {
        let (id, key) = (r.str("id"), r.str("recovery_pubkey"));
        let old = r.opt_str("recovery_mac");
        let msg = recovery_msg(&id, Some(key.as_str()));
        let mac = row_mac(master, &msg);
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drives set recovery_mac = ? where id = ? and recovery_mac = ?";
            stmts.push(Stmt::new(sql, args![mac, id.as_str(), old]));
            with_keys.insert(id);
            out.recovery_keys += 1;
        } else if old.is_none() && adopt {
            let sql = "update drives set recovery_mac = ? where id = ? and recovery_mac is null and recovery_pubkey = ?";
            stmts.push(Stmt::new(sql, args![mac, id.as_str(), key]));
            with_keys.insert(id);
            out.adopted += 1;
        } else {
            out.left += 1;
        }
    }
    // the drives' bans (CONTRACT ban v1): born with a MAC; a database before the columns has none
    let sql = "select id, ban_reason, ban_until, ban_mac from drives where ban_until is not null";
    let bans = match db.query(sql, vec![]).await {
        Ok(rows) => rows,
        // no ban column, no ban ever written: nothing to MAC
        Err(e) if e.kind() == Some(StmtKind::NoSuchColumn) => Default::default(),
        Err(e) => return Err(e),
    };
    for r in bans.iter() {
        let (id, reason, until) = (r.str("id"), r.str("ban_reason"), r.i64("ban_until"));
        let msg = ban_msg(&id, &reason, until);
        let old = r.opt_str("ban_mac");
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drives set ban_mac = ? where id = ? and ban_mac = ?";
            stmts.push(Stmt::new(sql, args![row_mac(master, &msg), id, old]));
            out.bans += 1;
        } else {
            out.left += 1;
        }
    }
    // the paid drives' claim tickets (CASHBAN17): born with a MAC; a database before the table
    // has none
    let sql = "select drive, ticket_hash, mac from drive_claims";
    let tickets = match db.query(sql, vec![]).await {
        Ok(rows) => rows,
        // no table, no ticket ever made: nothing to MAC
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => Default::default(),
        Err(e) => return Err(e),
    };
    for r in tickets.iter() {
        let (drive, hash) = (r.str("drive"), r.str("ticket_hash"));
        let msg = claim_msg(&drive, &hash);
        let old = r.opt_str("mac");
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drive_claims set mac = ? where drive = ? and mac = ?";
            stmts.push(Stmt::new(sql, args![row_mac(master, &msg), drive, old]));
            out.claims += 1;
        } else {
            out.left += 1;
        }
    }
    // the drives' further recovery keys (D51): born with a MAC, so none is adopted; a database
    // before the table has none
    let sql = "select id, drive, pubkey, label, mac from recovery_keys";
    let keys = match db.query(sql, vec![]).await {
        Ok(rows) => rows,
        // no table, no further key ever added: nothing to MAC
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => Default::default(),
        Err(e) => return Err(e),
    };
    for r in keys.iter() {
        let (id, drive) = (r.str("id"), r.str("drive"));
        let msg = recovery_key_msg(&id, &drive, &r.str("pubkey"), &r.str("label"));
        let old = r.opt_str("mac");
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update recovery_keys set mac = ? where id = ? and mac = ?";
            stmts.push(Stmt::new(sql, args![row_mac(master, &msg), id, old]));
            with_keys.insert(drive);
            out.recovery_keys += 1;
        } else {
            out.left += 1;
        }
    }
    // the drives' entitlement (WO-1): MAC'd again with the rows above, or adopted once; a database
    // before the columns has none to MAC
    let mut drives_have_columns = true;
    match db.query("select * from drives", vec![]).await {
        Ok(rows) => {
            for r in rows.iter() {
                let Ok(mut row) = DriveRow::of(&r) else {
                    out.left += 1;
                    out.drives_left += 1;
                    continue;
                };
                let trust = row.trust(held);
                if with_keys.contains(&row.fields.id) {
                    row.fields.recovery_keys = RecoveryKeys::HasHad;
                }
                match trust {
                    DriveTrust::Signed => {
                        let msg = drive_msg(&row.fields, row.version);
                        let sql = "update drives set mac = ?, had_recovery_key = ? where id = ? and version = ? and mac = ?";
                        stmts.push(Stmt::new(
                            sql,
                            args![
                                row_mac(master, &msg),
                                row.fields.recovery_keys.stored(),
                                row.fields.id.as_str(),
                                row.version,
                                row.mac.as_deref()
                            ],
                        ));
                        out.drives += 1;
                    }
                    DriveTrust::Unsigned if adopt => {
                        let f = &row.fields;
                        let mac = row_mac(master, &drive_msg(f, 1));
                        let sql = "update drives set version = 1, mac = ?, had_recovery_key = ? where id = ? and version = 0 and mac is null and tier = ? and quota_bytes = ? and status = ? and period_until is ?";
                        stmts.push(Stmt::new(
                            sql,
                            args![
                                mac,
                                f.recovery_keys.stored(),
                                f.id.as_str(),
                                f.tier.as_str(),
                                f.quota_bytes,
                                f.status.as_str(),
                                f.period_until.map(|t| t.get())
                            ],
                        ));
                        out.adopted += 1;
                    }
                    DriveTrust::Unsigned | DriveTrust::Forged => {
                        out.left += 1;
                        out.drives_left += 1;
                    }
                }
            }
        }
        // no entitlement column, no row to require a MAC of (and none to require yet)
        Err(e) if e.kind() == Some(StmtKind::NoSuchColumn) => drives_have_columns = false,
        Err(e) => return Err(e),
    }
    for chunk in stmts.chunks(100) {
        db.execute_many(chunk).await?;
    }
    out.drives_ready = drives_have_columns && out.drives_left == 0;
    Ok(out)
}

/// A new drive row, MAC'd at version 1.
pub fn drive_insert(
    master: &MasterKey,
    d: &DriveFields,
    block_id: i64,
    created_at: crate::units::UnixSecs<crate::units::WorkerClock>,
) -> Stmt {
    let mac = row_mac(master, &drive_msg(d, 1));
    Stmt::new(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at, had_recovery_key, version, mac) values(?,?,?,?,?,?,?,?,?,1,?)",
        args![
            d.id.as_str(),
            d.bucket.as_str(),
            block_id,
            d.tier.as_str(),
            d.quota_bytes,
            d.status.as_str(),
            d.period_until.map(|t| t.get()),
            created_at.get(),
            d.recovery_keys.stored(),
            mac
        ],
    )
}

/// The drive `id` in `db`, its own database, with the rollout's knob from `knob`, the control database (A9 of ARCH29 9.12.2: two reads, the drive first, where
/// it was one joined statement before the tables moved apart). A retired drive (the pool's retirement) is read like any other: whether it is gone is the
/// verified status's to say, never the unsigned `deleted_at`'s (X-DELTA-SCHEMA-MONEY2-2). `macs` says which generations count for the knob's signature and
/// whether the caller requires MACs whatever the knob says (X-DELTA-SCHEMA-MONEY2-1); where the caller's own requirement settles it the knob is not read at all
/// ([`drive_mac_required`]). A row that does not read is its own answer ([`DriveReading::Unreadable`]), not an error of the database: the error is for a read
/// that did not run, and a failed read of the knob is one - never "no knob".
pub async fn read_drive<H: HttpPost>(
    db: &Client<H>,
    knob: &Client<H>,
    macs: DriveMacs<'_>,
    id: &str,
) -> Result<DriveReading, HranaError> {
    let rows = db
        .query("select d.* from drives d where d.id = ?", args![id])
        .await?;
    let Some(r) = rows.first() else {
        return Ok(DriveReading::Absent);
    };
    let row = match DriveRow::of(&r) {
        Ok(row) => row,
        Err(unreadable) => return Ok(DriveReading::Unreadable(unreadable)),
    };
    Ok(DriveReading::Read(DriveRead {
        row,
        required: drive_mac_required(knob, macs).await?,
    }))
}

/// What [`update_drive_in`] did.
#[derive(Debug)]
pub enum DriveWrite {
    /// Written: the fields as MAC'd, the version they are at, and the rows of the transaction's own
    /// statements in order (the drive's update among them, after `before`'s).
    Written {
        after: DriveFields,
        version: i64,
        /// The MAC the row carries now.
        mac: String,
        rows: Vec<crate::hrana::Rows>,
    },
    /// The change declined the row as it stands (its guard did not hold): nothing written.
    NotApplicable,
    /// No such drive (or it is deleted): nothing written.
    NoDrive,
    /// A check of `before` or `after` did not hold: nothing written. The check's reason.
    Refused(String),
    /// The row's MAC is not one the caller may act on (forged, or missing where MACs are required), or the row does not read
    /// at all ([`DriveReading::Unreadable`]: [`DriveTrust::Forged`]): nothing written. Say so, and do not MAC what a writer
    /// left.
    Unverified(DriveTrust),
}

/// Changes a drive row and MACs it at the next version, in one transaction with `before` (its
/// statements and checks ahead of the drive's) and `after` (behind it: a statement there reads the
/// drive's `changes()`): compare-and-set on the version, so a concurrent writer's change is neither
/// lost nor left with a MAC over other values. `change` is given the row as read and returns whether
/// to write (false: its guard did not hold, [`DriveWrite::NotApplicable`]); a row changed meanwhile is
/// read and judged again, up to [`CAS_TRIES`] times; a check that does not hold is
/// [`DriveWrite::Refused`]. A row whose MAC does not verify is never written ([`DriveWrite::Unverified`]).
pub async fn update_drive_in<H: HttpPost>(
    db: &Client<H>,
    knob: &Client<H>,
    master: &MasterKey,
    macs: DriveMacs<'_>,
    id: &str,
    before: &Tx,
    after: &Tx,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, HranaError> {
    let mine = format!("drive {id}: changed by another writer");
    for _ in 0..CAS_TRIES {
        let read = match read_drive(db, knob, macs, id).await? {
            DriveReading::Absent => return Ok(DriveWrite::NoDrive),
            DriveReading::Read(read) => read,
            // a row no reader can parse is a row nobody vouches for: never written - a MAC over what a writer left would
            // make it genuine - and the arm of one whose MAC does not verify (X-DELTA-MONEY11-1)
            DriveReading::Unreadable(_) => return Ok(DriveWrite::Unverified(DriveTrust::Forged)),
        };
        let trust = read.row.trust(macs.held);
        if !trust.allows(read.required) {
            return Ok(DriveWrite::Unverified(trust));
        }
        // a retired drive is gone: its MAC'd status says so, the unsigned `deleted_at` is no witness
        if read.row.fields.status == "retired" {
            return Ok(DriveWrite::NoDrive);
        }
        let mut wanted = true;
        let (fields, stmt) = read.row.step(master, |f| wanted = change(f));
        if !wanted {
            return Ok(DriveWrite::NotApplicable);
        }
        let mut tx = before.clone();
        tx.cas(stmt, mine.clone());
        tx.merge(after.clone());
        match db.commit(&tx).await {
            Ok(rows) => {
                let version = read.row.version + 1;
                return Ok(DriveWrite::Written {
                    mac: row_mac(master, &drive_msg(&fields, version)),
                    after: fields,
                    version,
                    rows,
                });
            }
            Err(TxError::Refused(why)) if why == mine => continue,
            Err(TxError::Refused(why)) => return Ok(DriveWrite::Refused(why)),
            Err(TxError::Failed(e)) => return Err(e),
        }
    }
    Err(conflict(&format!("drive {id}")))
}

/// [`update_drive_in`] with nothing around the drive's update.
pub async fn update_drive<H: HttpPost>(
    db: &Client<H>,
    knob: &Client<H>,
    master: &MasterKey,
    macs: DriveMacs<'_>,
    id: &str,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, HranaError> {
    update_drive_in(db, knob, master, macs, id, &Tx::new(), &Tx::new(), change).await
}

/// [`update_drive_in`] with only a `before`.
pub async fn update_drive_with<H: HttpPost>(
    db: &Client<H>,
    knob: &Client<H>,
    master: &MasterKey,
    macs: DriveMacs<'_>,
    id: &str,
    with: &Tx,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, HranaError> {
    update_drive_in(db, knob, master, macs, id, with, &Tx::new(), change).await
}

impl DriveRow {
    /// The row changed by `change`, MAC'd at the next version, as the update that applies only while
    /// the row is still at the version read (push it with [`Tx::cas`]), and the fields it writes. The
    /// id and the bucket are the row's own whatever `change` does.
    pub fn step(
        &self,
        master: &MasterKey,
        change: impl FnOnce(&mut DriveFields),
    ) -> (DriveFields, Stmt) {
        let mut after = self.fields.clone();
        change(&mut after);
        after.id.clone_from(&self.fields.id);
        after.bucket.clone_from(&self.fields.bucket);
        let next = self.version + 1;
        let mac = row_mac(master, &drive_msg(&after, next));
        let stmt = Stmt::new(
            "update drives set tier = ?, quota_bytes = ?, status = ?, period_until = ?, version = ?, mac = ?, had_recovery_key = ? where id = ? and version = ?",
            args![
                after.tier.as_str(),
                after.quota_bytes,
                after.status.as_str(),
                after.period_until.map(|t| t.get()),
                next,
                mac,
                after.recovery_keys.stored(),
                self.fields.id.as_str(),
                self.version
            ],
        );
        (after, stmt)
    }

    /// The check that the row is still at the version read, for a transaction that depends on the
    /// row without changing it.
    #[must_use]
    pub fn unchanged(&self) -> Check {
        Check::Exists(
            "select 1 from drives where id = ? and version = ?".into(),
            args![self.fields.id.as_str(), self.version],
        )
    }
}

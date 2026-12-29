//! `azctl incident drive <id>` (§18.6, §18.7): what happened to one drive, from the records the fleet
//! keeps. Metadata only: lockdowns and restores, member changes, revocations, token reuse, and the node
//! events that name the drive's bucket. `azctl incident list` is the same across every drive for the
//! last days, with the opt-in client error counts. `azctl link block|unblock <link-id>` (§7.8, DSA):
//! block one public link directly, without a report. `azctl revoke <drive>` cuts a drive or a member off.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::hrana::{Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::restore_latch as rl;
use azlin_proto::rowsig;
use azlin_proto::time::rfc3339;
use azlin_proto::units::{OperatorClock, UnixSecs, WorkerClock};
use serde::Serialize;
use serde_json::json;

use super::control::Ctl;
use super::out::{self, Action};
use super::target::{Claim, Target, TargetKind, Targets};
use azinit::util::now;

type Row = BTreeMap<String, String>;

fn col(r: &Row, c: &str) -> String {
    r.get(c).cloned().unwrap_or_default()
}

fn int(r: &Row, c: &str) -> i64 {
    r.get(c).and_then(|x| x.parse().ok()).unwrap_or(0)
}

fn opt_int(r: &Row, c: &str) -> Option<i64> {
    r.get(c).and_then(|x| x.parse().ok())
}

fn opt_str(r: &Row, c: &str) -> Option<String> {
    r.get(c).filter(|x| !x.is_empty()).cloned()
}

fn time_text(t: Option<i64>) -> String {
    t.map(rfc3339).unwrap_or_else(|| "-".into())
}

// ---- incident drive ------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct DriveDoc {
    pub drive: DriveRow,
    /// A paid drive's pick-ups (CASHBAN17), none for a drive without a claim ticket.
    pub claims: Option<ClaimState>,
    /// How many recovery keys can lock the drive down (never a key).
    pub recovery_keys: RecoveryKeys,
    pub lockdown_log: Vec<LockdownRow>,
    pub members: Vec<MemberRow>,
    pub revocations: Vec<RevocationRow>,
    pub revoked_token_families: Vec<TokenFamilyRow>,
    pub restores: Vec<RestoreRow>,
    /// The restores announced to the bucket's devices, newest first (azlin_proto::announce).
    pub restore_announcements: Vec<AnnouncementRow>,
    /// The folders it shares and the shares it took (S14), newest first.
    pub shares: Vec<ShareRow>,
    pub events: Vec<EventRow>,
}

/// A paid drive's pick-ups: each computer that opens the signup claims a token family of its own
/// (CASHBAN17), at most `max`, until `until`; the ticket's hash never shows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ClaimState {
    pub used: i64,
    pub max: i64,
    pub until: Option<i64>,
}

/// A drive's recovery keys (§18.7, D51): how many there are, whether the key from before
/// (`drives.recovery_pubkey`) still counts, the newest one's day. Never a key.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct RecoveryKeys {
    pub count: i64,
    pub legacy: bool,
    pub newest_created_at: Option<i64>,
}

/// [`ClaimState`] of `select claims, until from drive_claims where drive = ?`.
pub fn claims_of(rows: &azlin_proto::hrana::Rows) -> Option<ClaimState> {
    rows.first().map(|r| ClaimState {
        used: r.i64("claims"),
        max: azlin_token::pool::CLAIMS_MAX,
        until: r.opt_i64("until"),
    })
}

/// [`RecoveryKeys`] of `select count(*) as n, max(created_at) as newest from recovery_keys ...`.
pub fn recovery_of(rows: &azlin_proto::hrana::Rows, legacy: bool) -> RecoveryKeys {
    rows.first()
        .map(|r| RecoveryKeys {
            count: r.i64("n"),
            legacy,
            newest_created_at: r.opt_i64("newest"),
        })
        .unwrap_or(RecoveryKeys {
            legacy,
            ..RecoveryKeys::default()
        })
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveRow {
    pub id: String,
    pub bucket: String,
    pub block_id: i64,
    pub tier: String,
    pub status: String,
    pub created_at: i64,
    pub lockdown_at: Option<i64>,
    pub lockdown_by: Option<String>,
    pub lockdown_pending_until: Option<i64>,
    /// A ban (CONTRACT ban v1): the reason the app shows and the end of its grace.
    pub ban_reason: Option<String>,
    pub ban_until: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LockdownRow {
    pub at: i64,
    pub action: String,
    pub authorized_by: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemberRow {
    pub member: String,
    pub role: String,
    pub added_at: i64,
    pub removed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RevocationRow {
    pub member: Option<String>,
    pub not_before: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenFamilyRow {
    pub family: String,
    pub member: String,
    pub revoked_at: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreRow {
    pub id: i64,
    pub prefix: String,
    pub as_of: Option<i64>,
    pub requested_at: i64,
    /// What the token server's latch says (`done`, `failed`, `running`), else `queued` or `unreported`; `altered` for a row that is no request the token server signed.
    pub status: String,
    /// When the token server latched the end (its clock), never a node's `done_at`.
    pub done_at: Option<i64>,
    pub objects: Option<i64>,
    pub error: Option<String>,
    /// The node whose key signed the report the latch carries.
    pub node: Option<i64>,
    /// What the row itself says when that differs from `status`: a node's word, shown and never believed.
    pub row_says: Option<String>,
}

/// One restore announcement; `verified` when a generation the keychain holds signed it (only
/// those reach the devices).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AnnouncementRow {
    pub epoch: i64,
    pub kind: String,
    pub as_of: Option<i64>,
    pub prefix: String,
    pub announced_at: i64,
    pub announced_by: String,
    pub verified: bool,
}

/// One share of a drive (S14): given (`owner` is the drive) or taken; `verified` when a
/// generation the keychain holds signed its row (only those count at the nodes).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShareRow {
    pub id: String,
    pub owner: String,
    pub grantee: String,
    pub prefix: String,
    pub perms: String,
    /// What the grantee's writes may hold under it.
    #[serde(rename = "cap_bytes")]
    pub cap: azlin_proto::units::ByteSize,
    pub created_at: i64,
    pub accepted_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub verified: bool,
}

/// The rows of `select * from share_grants`, each checked against `masters`.
pub fn share_rows(
    rows: &azlin_proto::hrana::Rows,
    masters: &[azlin_proto::master::MasterKey],
) -> Vec<ShareRow> {
    rows.iter()
        .map(|r| {
            let g = azlin_proto::control::rows::row_share_grant(r);
            let msg = azlin_proto::rowsig::share_grant_msg(&g, r.i64("version"));
            let sig = r.opt_str("sig").unwrap_or_default();
            let verified = masters
                .iter()
                .any(|m| azlin_proto::keys::ed::verify_b64(&m.public_b64(), &msg, &sig).is_ok());
            ShareRow {
                id: g.id,
                owner: g.owner_drive,
                grantee: g.grantee_drive,
                prefix: g.prefix,
                perms: g.perms,
                cap: g.cap_bytes,
                created_at: g.created_at,
                accepted_at: g.accepted_at,
                revoked_at: g.revoked_at,
                verified,
            }
        })
        .collect()
}

/// The rows of `announce::SELECT_SQL`, each checked against `masters`.
pub fn announcement_rows(
    rows: &azlin_proto::hrana::Rows,
    masters: &[azlin_proto::master::MasterKey],
) -> Vec<AnnouncementRow> {
    use azlin_proto::announce::{newest_verified, Announcement};
    rows.iter()
        .map(|r| {
            let (a, sig) = Announcement::of_row(&r);
            let verified = newest_verified(&[(a.clone(), sig)], masters).is_some();
            AnnouncementRow {
                epoch: a.epoch,
                kind: a.kind,
                as_of: a.as_of,
                prefix: a.prefix,
                announced_at: a.announced_at,
                announced_by: a.announced_by,
                verified,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct EventRow {
    pub node_id: i64,
    pub at: i64,
    pub level: String,
    pub kind: String,
    pub message: String,
    pub count: i64,
}

/// How far a `restore_requests` row can be trusted (X-DELTA-OFFSITE4-6). The token server signs the
/// request (id, bucket, prefix, as_of, requested_at); the report beside it (status, done_at, objects, error)
/// is the leader's, and Turso grants a node's token its verbs per table and never per column, so any node
/// token can write a row of its own or edit one. The token server's poll answers `refused` and
/// [`azlin_proto::restore_status::ALTERED`] for a row it cannot verify; the operator's views say `altered`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    /// A token-master generation `azctl` holds signed the request as the row stands.
    Signed,
    /// No generation did: a node token wrote the row, or edited a signed column or the signature.
    Altered,
    /// No row could be checked: the token master could not be read (why).
    Unchecked(String),
}

impl Standing {
    /// The standing of `r`, a row of `restore_requests` as [`restores_read`] selects it, by the generations `masters` holds.
    pub(crate) fn of(
        masters: &Result<Vec<MasterKey>, String>,
        r: &azlin_proto::hrana::Row<'_>,
    ) -> Standing {
        match masters {
            Ok(held) if !held.is_empty() => {
                if rowsig::restore_signed(held, r) {
                    Standing::Signed
                } else {
                    Standing::Altered
                }
            }
            Ok(_) => Standing::Unchecked("no token-master generation is held".into()),
            Err(why) => Standing::Unchecked(why.clone()),
        }
    }

    /// The sentence to show for a row that is no signed request: a sentence, never a node's text.
    fn error(&self) -> Option<String> {
        match self {
            Standing::Altered => Some(
                "the row does not verify under any token-master generation: a node token wrote it or edited a signed column (the token server's poll answers refused)".into(),
            ),
            Standing::Unchecked(why) => Some(format!("not checked: {why}")),
            Standing::Signed => None,
        }
    }
}

/// How a request ended, as the TOKEN SERVER'S LATCH says it (ARCH29 9.11, P-C; X-DELTA-OFFSITE6-1 named this reader of the word): the furthest row of
/// `restore_outcomes` a token-master generation `azctl` holds signed for this request's digest. The word, the time, the objects and the error of the
/// request's own row are a node's to write and are never what the operator is shown; `word` is none while no latch row verifies (a restore that just ended
/// waits for the token server's tick, five minutes; an old request nobody began never gets one).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ended {
    /// `done`, `failed` or `running`.
    pub word: Option<String>,
    /// When the token server latched the report, on its clock.
    pub latched_at: Option<UnixSecs<WorkerClock>>,
    /// The node whose key signed the report the latch carries.
    pub node: Option<i64>,
    pub objects: Option<i64>,
    pub error: Option<String>,
}

/// How many requests one read of the latch names.
const ENDS_PER_READ: usize = 100;

/// The latch of every signed request among `rows`, a read per [`ENDS_PER_READ`] of them, each row verified by the generations `azctl` holds: a row that does
/// not verify is none (a node token can write the table). A database without the table has no latch; any other failure is an error, never an empty answer.
pub(crate) async fn ends_read(
    ctl: &Ctl,
    rows: &azlin_proto::hrana::Rows,
    standing: &[Standing],
) -> anyhow::Result<Vec<Ended>> {
    let mut ends = vec![Ended::default(); rows.rows.len()];
    let Ok(held) = ctl.token_masters() else {
        // no generation held: every row stands `unchecked` and has no latch to show
        return Ok(ends);
    };
    let mut asked: Vec<(usize, azlin_proto::restore_status::Request)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        if standing.get(i) == Some(&Standing::Signed) {
            if let Some(request) = azlin_proto::restore_status::Request::of_row(&r) {
                asked.push((i, request));
            }
        }
    }
    for chunk in asked.chunks(ENDS_PER_READ) {
        let sql = format!(
            "select {} from restore_outcomes o where o.request_id in ({}) and o.status in ({})",
            rl::outcome_columns_sql("o", "o_"),
            vec!["?"; chunk.len()].join(", "),
            rl::LATCH_STATUSES
        );
        let ids = chunk
            .iter()
            .map(|(_, q)| azlin_proto::hrana::Value::Text(q.id.clone()))
            .collect();
        let latch = match ctl.client.query(&sql, ids).await {
            Ok(rows) => rows,
            Err(e) if e.is_schema_gap() => continue,
            Err(e) => return Err(anyhow::anyhow!("the restore latch does not read: {e}")),
        };
        for r in latch.iter() {
            let Some(o) = rl::Outcome::of_row(&r, "o_") else {
                continue;
            };
            for (i, request) in chunk.iter().filter(|(_, q)| q.id == o.request_id) {
                let digest = rl::request_digest(request);
                if !rowsig::signed_by_any(&held, &rl::outcome_msg(&o, &digest), o.sig.as_deref()) {
                    continue;
                }
                // the furthest: an end over a running row
                let better = match ends[*i].word.as_deref() {
                    None => true,
                    Some(w) => w == "running" && o.status.terminal(),
                };
                if better {
                    ends[*i] = Ended {
                        word: Some(o.status.as_str().to_string()),
                        latched_at: Some(o.latched_at),
                        node: Some(o.node_id),
                        objects: o.objects,
                        error: o.error.clone(),
                    };
                }
            }
        }
    }
    Ok(ends)
}

/// Whether the row `r` of a join of a request and its latch row (`select {leader columns}, {outcome columns "o_"}`) is a request the token server signed
/// whose end a token master signed too: what the trial's item 5 counts.
pub(crate) fn latched_end_verifies(held: &[MasterKey], r: &azlin_proto::hrana::Row<'_>) -> bool {
    let Some(request) = azlin_proto::restore_status::Request::of_row(r) else {
        return false;
    };
    let Some(o) = rl::Outcome::of_row(r, "o_") else {
        return false;
    };
    o.request_id == request.id
        && rowsig::restore_signed(held, r)
        && rowsig::signed_by_any(
            held,
            &rl::outcome_msg(&o, &rl::request_digest(&request)),
            o.sig.as_deref(),
        )
}

/// A `done` latch row for `request`, signed by `master` as the token server's tick signs it: a test's way of finishing a restore (ARCH29 9.11).
#[cfg(test)]
pub(crate) async fn insert_done_latch(
    ctl: &Ctl,
    master: &MasterKey,
    request: &azlin_proto::restore_status::Request,
    node: i64,
    objects: i64,
    latched_at: i64,
) {
    let mut o = rl::Outcome {
        request_id: request.id.clone(),
        status: rl::ReportStatus::Done,
        done_at: Some(UnixSecs::new(latched_at)),
        objects: Some(objects),
        error: None,
        node_id: node,
        report_sig: "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN),
        latched_at: UnixSecs::new(latched_at),
        sig: None,
    };
    o.sig = Some(master.sign_row(&rl::outcome_msg(&o, &rl::request_digest(request))));
    ctl.client
        .execute(
            rl::OUTCOME_INSERT_SQL,
            args![
                o.request_id.clone(),
                "done",
                o.done_at.map(UnixSecs::get),
                o.objects,
                None::<String>,
                o.node_id,
                o.report_sig.clone(),
                o.latched_at.get(),
                o.sig.clone()
            ],
        )
        .await
        .unwrap();
}

/// What an operator is shown of one request: its standing and its latch decide, the word of the row never does.
struct Shown {
    status: String,
    done_at: Option<UnixSecs<WorkerClock>>,
    objects: Option<i64>,
    error: Option<String>,
    node: Option<i64>,
    /// What the row itself says when that differs: a node's word, told and never believed.
    row_says: Option<String>,
}

fn shown(r: &azlin_proto::hrana::Row<'_>, standing: &Standing, ended: &Ended) -> Shown {
    let stored = azlin_proto::restore_status::status_of(r);
    let none = |status: &str, error: Option<String>, row_says: Option<String>| Shown {
        status: status.to_string(),
        done_at: None,
        objects: None,
        error,
        node: None,
        row_says,
    };
    match standing {
        Standing::Altered => none("altered", standing.error(), None),
        Standing::Unchecked(_) => none("unchecked", standing.error(), Some(stored)),
        Standing::Signed => match &ended.word {
            Some(word) => Shown {
                status: word.clone(),
                done_at: ended.latched_at.filter(|_| word != "running"),
                objects: ended.objects,
                error: ended.error.clone(),
                node: ended.node,
                row_says: (stored != *word).then_some(stored),
            },
            None => {
                let old = now().saturating_sub(r.i64("requested_at")) > rl::RESTORE_REACH.to_i64();
                let status = if old { "unreported" } else { "queued" };
                let error = old.then(|| "no verified report of a leader and no latch for it: no leader began it, or the token server's tick has not latched it yet".to_string());
                none(status, error, (stored != status).then_some(stored))
            }
        },
    }
}

/// The restore requests `sql` reads (`azlin_proto::restore_status::report_columns_sql` over `restore_requests`: every column typed and
/// bounded in SQL, never `select *`), with the standing of each by
/// the token-master generations `azctl` holds. A table the database lacks has no request: the token server
/// makes it with the first restore. Any other failure is an error, never an empty list (a failed read
/// printed "restores (0)", X-DELTA-OFFSITE4-6).
pub(crate) async fn restores_read(
    ctl: &Ctl,
    sql: &str,
    args: Vec<azlin_proto::hrana::Value>,
) -> anyhow::Result<(azlin_proto::hrana::Rows, Vec<Standing>)> {
    let rows = match ctl.client.query(sql, args).await {
        Ok(rows) => rows,
        Err(e) if e.is_schema_gap() => {
            return Ok((azlin_proto::hrana::Rows::default(), Vec::new()))
        }
        Err(e) => return Err(anyhow::anyhow!("the restore requests do not read: {e}")),
    };
    let masters = ctl.token_masters().map_err(|e| format!("{e:#}"));
    let standing = rows.iter().map(|r| Standing::of(&masters, &r)).collect();
    Ok((rows, standing))
}

fn restore_row(r: &azlin_proto::hrana::Row<'_>, standing: &Standing, ended: &Ended) -> RestoreRow {
    let s = shown(r, standing, ended);
    RestoreRow {
        id: r.i64("id"),
        // the text columns are the hex of their bytes (`report_columns_sql`): shown lossily, never acted on
        prefix: azlin_proto::restore_status::lossy_of(r, "prefix").unwrap_or_default(),
        as_of: r.opt_i64("as_of"),
        requested_at: r.i64("requested_at"),
        status: s.status,
        done_at: s.done_at.map(UnixSecs::get),
        objects: s.objects,
        error: s.error,
        node: s.node,
        row_says: s.row_says,
    }
}

pub async fn drive_doc(ctl: &Ctl, id: &str) -> anyhow::Result<DriveDoc> {
    let d = ctl
        .rows("select * from drives where id = ?", args![id])
        .await?;
    let Some(d) = d.first() else {
        return Err(out::err(out::NOT_FOUND, format!("no drive {id}")));
    };
    let bucket = col(d, "bucket");
    let drive = DriveRow {
        id: id.to_string(),
        bucket: bucket.clone(),
        block_id: int(d, "block_id"),
        tier: col(d, "tier"),
        status: col(d, "status"),
        created_at: int(d, "created_at"),
        lockdown_at: opt_int(d, "lockdown_at"),
        lockdown_by: opt_str(d, "lockdown_by"),
        lockdown_pending_until: opt_int(d, "lockdown_pending_until"),
        ban_reason: opt_str(d, "ban_reason"),
        ban_until: opt_int(d, "ban_until"),
    };
    let log = ctl
        .rows(
            "select at, action, authorized_by, detail from lockdown_log where drive = ? order by at desc limit 50",
            args![id],
        )
        .await?;
    let members = ctl
        .rows(
            "select member, role, added_at, removed_at from drive_members where drive = ? order by added_at",
            args![id],
        )
        .await?;
    let revs = ctl
        .rows(
            "select member, not_before, created_at from revocations where drive = ? order by created_at desc limit 20",
            args![id],
        )
        .await?;
    let reuse = ctl
        .rows(
            "select family, member, revoked_at, revoked_reason from drive_tokens where drive = ? and revoked_at is not null order by revoked_at desc limit 20",
            args![id],
        )
        .await?;
    // the columns bounded and typed in SQL (X-DELTA-OFFSITE5-2): a row a node token filled with a megabyte or a BLOB
    // reads as NULL and is shown as `altered`, never an error of the command
    let (restores, restore_standing) = restores_read(
        ctl,
        &format!(
            "select {} from restore_requests r where r.bucket = ? order by r.requested_at desc limit 20",
            azlin_proto::restore_status::report_columns_sql("r")
        ),
        args![bucket.clone()],
    )
    .await?;
    let restore_ends = ends_read(ctl, &restores, &restore_standing).await?;
    // an older database without these tables shows none of them
    let announcements = ctl
        .client
        .query(azlin_proto::announce::SELECT_SQL, args![bucket.clone()])
        .await
        .unwrap_or_default();
    let masters = ctl.token_masters().unwrap_or_default();
    let shares = ctl
        .client
        .query(
            "select * from share_grants where owner_drive = ? or grantee_drive = ? order by created_at desc limit 64",
            args![id, id],
        )
        .await
        .unwrap_or_default();
    let claims = ctl
        .client
        .query(
            "select claims, until from drive_claims where drive = ?",
            args![id],
        )
        .await
        .unwrap_or_default();
    let recovery = ctl
        .client
        .query(
            "select count(*) as n, max(created_at) as newest from recovery_keys where drive = ?",
            args![id],
        )
        .await
        .unwrap_or_default();
    let legacy = opt_str(d, "recovery_pubkey").is_some_and(|k| !k.is_empty());
    let like = format!("%{bucket}%");
    let events = ctl
        .rows(
            "select node_id, at, level, kind, message, count from node_events where message like ? order by at desc limit 50",
            args![like],
        )
        .await?;
    Ok(DriveDoc {
        drive,
        claims: claims_of(&claims),
        recovery_keys: recovery_of(&recovery, legacy),
        lockdown_log: log
            .iter()
            .map(|r| LockdownRow {
                at: int(r, "at"),
                action: col(r, "action"),
                authorized_by: col(r, "authorized_by"),
                detail: col(r, "detail"),
            })
            .collect(),
        members: members
            .iter()
            .map(|r| MemberRow {
                member: col(r, "member"),
                role: col(r, "role"),
                added_at: int(r, "added_at"),
                removed_at: opt_int(r, "removed_at"),
            })
            .collect(),
        revocations: revs
            .iter()
            .map(|r| RevocationRow {
                member: opt_str(r, "member"),
                not_before: int(r, "not_before"),
                created_at: int(r, "created_at"),
            })
            .collect(),
        revoked_token_families: reuse
            .iter()
            .map(|r| TokenFamilyRow {
                family: col(r, "family"),
                member: col(r, "member"),
                revoked_at: int(r, "revoked_at"),
                reason: col(r, "revoked_reason"),
            })
            .collect(),
        restores: restores
            .iter()
            .zip(&restore_standing)
            .zip(&restore_ends)
            .map(|((r, s), e)| restore_row(&r, s, e))
            .collect(),
        restore_announcements: announcement_rows(&announcements, &masters),
        shares: share_rows(&shares, &masters),
        events: events
            .iter()
            .map(|r| EventRow {
                node_id: int(r, "node_id"),
                at: int(r, "at"),
                level: col(r, "level"),
                kind: col(r, "kind"),
                message: col(r, "message"),
                count: opt_int(r, "count").unwrap_or(1),
            })
            .collect(),
    })
}

pub fn drive_text(doc: &DriveDoc) -> String {
    let d = &doc.drive;
    let mut out = format!(
        "drive {}: bucket {}, block {}, tier {}, status {}, created {}\n",
        d.id,
        d.bucket,
        d.block_id,
        d.tier,
        d.status,
        rfc3339(d.created_at)
    );
    if let Some(t) = d.lockdown_at {
        out.push_str(&format!(
            "  LOCKDOWN since {} by {}{}\n",
            rfc3339(t),
            d.lockdown_by.clone().unwrap_or_default(),
            d.lockdown_pending_until
                .map(|p| format!(", pending until {}", rfc3339(p)))
                .unwrap_or_default()
        ));
    }
    out.push_str(&format!("\nlockdown log ({}):\n", doc.lockdown_log.len()));
    for r in &doc.lockdown_log {
        out.push_str(&format!(
            "  {}  {:<20} by {:<10} {}\n",
            rfc3339(r.at),
            r.action,
            r.authorized_by,
            r.detail
        ));
    }
    out.push_str(&format!("\nmembers ({}):\n", doc.members.len()));
    for r in &doc.members {
        out.push_str(&format!(
            "  {:<16} {:<8} added {}{}\n",
            r.member,
            r.role,
            rfc3339(r.added_at),
            r.removed_at
                .map(|t| format!(", removed {}", rfc3339(t)))
                .unwrap_or_default()
        ));
    }
    out.push_str(&format!("\nrevocations ({}):\n", doc.revocations.len()));
    for r in &doc.revocations {
        out.push_str(&format!(
            "  {}  {}\n",
            rfc3339(r.created_at),
            r.member
                .as_ref()
                .map(|m| format!("member {m}"))
                .unwrap_or_else(|| "whole drive".into())
        ));
    }
    if !doc.revoked_token_families.is_empty() {
        out.push_str(&format!(
            "\nrevoked token families ({}):\n",
            doc.revoked_token_families.len()
        ));
        for r in &doc.revoked_token_families {
            out.push_str(&format!(
                "  {}  {:<16} {} ({})\n",
                rfc3339(r.revoked_at),
                r.member,
                r.reason,
                r.family
            ));
        }
    }
    out.push_str(&format!("\nrestore requests ({}):\n", doc.restores.len()));
    for r in &doc.restores {
        out.push_str(&format!(
            "  {}  as of {}  prefix '{}'  {}{}{}\n",
            rfc3339(r.requested_at),
            time_text(r.as_of),
            r.prefix,
            r.status,
            r.objects
                .map(|n| format!(" ({n} objects)"))
                .unwrap_or_default(),
            r.error
                .as_ref()
                .map(|e| format!(" error: {e}"))
                .unwrap_or_default()
        ));
        // the word of the row is a node's: shown beside what the latch says, never as it
        if let Some(says) = &r.row_says {
            out.push_str(&format!(
                "      the row itself says '{says}' (a node's word: no signed report of it is latched)\n"
            ));
        }
    }
    out.push_str(&format!(
        "\nrestore announcements ({}):\n",
        doc.restore_announcements.len()
    ));
    for a in &doc.restore_announcements {
        out.push_str(&format!(
            "  {}  epoch {}  {}  as of {}  prefix '{}'  by {}{}\n",
            rfc3339(a.announced_at),
            a.epoch,
            a.kind,
            time_text(a.as_of),
            a.prefix,
            a.announced_by,
            if a.verified {
                ""
            } else {
                "  NOT SIGNED (the devices ignore it)"
            }
        ));
    }
    out.push_str(&format!("\nshares ({}):\n", doc.shares.len()));
    for x in &doc.shares {
        let state = match (x.accepted_at, x.revoked_at) {
            (_, Some(t)) => format!("ended {}", rfc3339(t)),
            (Some(t), None) => format!("taken {}", rfc3339(t)),
            (None, None) => "not taken yet".to_string(),
        };
        out.push_str(&format!(
            "  {}  {} -> {}  '{}' {}  cap {} bytes  {}{}\n",
            x.id,
            x.owner,
            x.grantee,
            x.prefix,
            x.perms,
            x.cap.get(),
            state,
            if x.verified {
                ""
            } else {
                "  NOT SIGNED (the nodes ignore it)"
            }
        ));
    }
    out.push_str(&format!(
        "\nnode events naming the bucket, last 3 days ({}):\n",
        doc.events.len()
    ));
    for r in &doc.events {
        out.push_str(&format!(
            "  {}  n{:<4} {:<5} {:<24} {}{}\n",
            rfc3339(r.at),
            r.node_id,
            r.level,
            r.kind,
            r.message,
            if r.count == 1 {
                String::new()
            } else {
                format!(" (x{})", r.count)
            }
        ));
    }
    out
}

// ---- incident list ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ListDoc {
    pub days: azlin_proto::units::Days,
    pub lockdowns: Vec<DriveLockdownRow>,
    pub revocations: Vec<DriveRevocationRow>,
    pub restores: Vec<BucketRestoreRow>,
    pub token_reuse: Vec<TokenReuseRow>,
    pub client_errors: Vec<ClientErrorRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveLockdownRow {
    pub drive: String,
    pub at: i64,
    pub action: String,
    pub authorized_by: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveRevocationRow {
    pub drive: String,
    pub member: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BucketRestoreRow {
    pub id: i64,
    pub bucket: String,
    /// What the token server's latch says, else `queued` or `unreported`; `altered` for a row that is no request the token server signed.
    pub status: String,
    pub requested_at: i64,
    /// When the token server latched the end (its clock), never a node's.
    pub done_at: Option<i64>,
    pub error: Option<String>,
    /// What the row itself says when that differs from `status`: a node's word, shown and never believed.
    pub row_says: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenReuseRow {
    pub drive: String,
    pub member: String,
    pub revoked_at: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientErrorRow {
    pub day: String,
    pub code: String,
    pub app_version: String,
    pub os: String,
    pub block: String,
    pub count: i64,
}

/// `incident list [--days 7]`: what happened to customers lately, newest first.
pub async fn list_doc(ctl: &Ctl, days: azlin_proto::units::Days) -> anyhow::Result<ListDoc> {
    let since = now().saturating_sub(days.max(azlin_proto::units::Days::new(1)).secs().to_i64());
    let lockdowns = ctl
        .rows(
            "select drive, at, action, authorized_by, detail from lockdown_log where at >= ? order by at desc limit 200",
            args![since],
        )
        .await?;
    let revocations = ctl
        .rows(
            "select drive, member, created_at from revocations where created_at >= ? order by created_at desc limit 200",
            args![since],
        )
        .await?;
    let (restores, restore_standing) = restores_read(
        ctl,
        &format!(
            "select {} from restore_requests r where {} and r.requested_at >= ? order by r.requested_at desc limit 200",
            azlin_proto::restore_status::report_columns_sql("r"),
            azlin_proto::restore_status::int_shape_sql("r.requested_at")
        ),
        args![since],
    )
    .await?;
    let restore_ends = ends_read(ctl, &restores, &restore_standing).await?;
    let reuse = ctl
        .rows(
            "select drive, member, revoked_at, revoked_reason from drive_tokens where revoked_at >= ? order by revoked_at desc limit 200",
            args![since],
        )
        .await?;
    let errors = ctl
        .rows(
            "select day, code, app_version, os, block, count from client_error_rollups where day >= ? order by day desc, count desc limit 200",
            args![azlin_proto::time::ymd(since)],
        )
        .await
        .unwrap_or_default();
    Ok(ListDoc {
        days,
        lockdowns: lockdowns
            .iter()
            .map(|r| DriveLockdownRow {
                drive: col(r, "drive"),
                at: int(r, "at"),
                action: col(r, "action"),
                authorized_by: col(r, "authorized_by"),
                detail: col(r, "detail"),
            })
            .collect(),
        revocations: revocations
            .iter()
            .map(|r| DriveRevocationRow {
                drive: col(r, "drive"),
                member: opt_str(r, "member"),
                created_at: int(r, "created_at"),
            })
            .collect(),
        restores: restores
            .iter()
            .zip(&restore_standing)
            .zip(&restore_ends)
            .map(|((r, s), e)| {
                let shown = shown(&r, s, e);
                BucketRestoreRow {
                    id: r.i64("id"),
                    bucket: azlin_proto::restore_status::lossy_of(&r, "bucket").unwrap_or_default(),
                    status: shown.status,
                    requested_at: r.i64("requested_at"),
                    done_at: shown.done_at.map(UnixSecs::get),
                    error: shown.error,
                    row_says: shown.row_says,
                }
            })
            .collect(),
        token_reuse: reuse
            .iter()
            .map(|r| TokenReuseRow {
                drive: col(r, "drive"),
                member: col(r, "member"),
                revoked_at: int(r, "revoked_at"),
                reason: col(r, "revoked_reason"),
            })
            .collect(),
        client_errors: errors
            .iter()
            .map(|r| ClientErrorRow {
                day: col(r, "day"),
                code: col(r, "code"),
                app_version: col(r, "app_version"),
                os: col(r, "os"),
                block: col(r, "block"),
                count: int(r, "count"),
            })
            .collect(),
    })
}

pub fn list_text(doc: &ListDoc) -> String {
    let mut out = format!("the last {} day(s)\n", doc.days.get());
    out.push_str(&format!("\nlockdowns ({}):\n", doc.lockdowns.len()));
    for r in &doc.lockdowns {
        out.push_str(&format!(
            "  {}  {:<16} {:<20} by {:<10} {}\n",
            rfc3339(r.at),
            r.drive,
            r.action,
            r.authorized_by,
            r.detail
        ));
    }
    out.push_str(&format!("\nrevocations ({}):\n", doc.revocations.len()));
    for r in &doc.revocations {
        out.push_str(&format!(
            "  {}  {:<16} {}\n",
            rfc3339(r.created_at),
            r.drive,
            r.member
                .as_ref()
                .map(|m| format!("member {m}"))
                .unwrap_or_else(|| "whole drive".into())
        ));
    }
    out.push_str(&format!("\nrestores ({}):\n", doc.restores.len()));
    for r in &doc.restores {
        out.push_str(&format!(
            "  {}  {:<20} {}{}\n",
            rfc3339(r.requested_at),
            r.bucket,
            r.status,
            r.error
                .as_ref()
                .map(|e| format!(" error: {e}"))
                .unwrap_or_default()
        ));
        if let Some(says) = &r.row_says {
            out.push_str(&format!(
                "      the row itself says '{says}' (a node's word)\n"
            ));
        }
    }
    out.push_str(&format!(
        "\nrefresh-token reuse ({}):\n",
        doc.token_reuse.len()
    ));
    for r in &doc.token_reuse {
        out.push_str(&format!(
            "  {}  {:<16} {:<16} {}\n",
            rfc3339(r.revoked_at),
            r.drive,
            r.member,
            r.reason
        ));
    }
    out.push_str(&format!(
        "\nclient errors, opt-in diagnostics ({}):\n",
        doc.client_errors.len()
    ));
    for r in &doc.client_errors {
        out.push_str(&format!(
            "  {}  {:<20} {:<10} {:<8} {:<6} {}\n",
            r.day, r.code, r.app_version, r.os, r.block, r.count
        ));
    }
    out
}

// ---- revocations ------------------------------------------------------------------------------------------

/// The refusal of the cut's transaction when a long-lived key of the bucket was made after the
/// read that listed the keys: it would outlive the revocation, so the cut is planned again.
const KEYS_CHANGED: &str = "a long-lived key of the drive's bucket was made meanwhile";

/// What cutting a drive (or one member) off writes: the transaction and what it counts, and a note
/// when this computer's clock is not the database's.
struct Cut {
    tx: Tx,
    keys: usize,
    shares: usize,
    note: Option<String>,
}

/// What a cut that went in did.
struct Done {
    keys: usize,
    shares: usize,
    note: Option<String>,
}

/// The cut of `drive` (one `member` of it, or the whole drive with its bucket's long-lived keys
/// and the share credentials it holds for other drives' folders). It is dated by the control
/// database's clock, read in this call (EDGE2-1): the credentials it must cut carry the Workers'
/// second, and `operator` - this computer's reading, a VM resumed from a snapshot, a laptop before
/// its first sync - is only compared with it, for the note. A row stamped with a clock more than the
/// lead behind the Workers' left a credential a Worker minted in those seconds uncut (the E12
/// interleave with the lead gone); one ahead would have cut the drive's own new credentials for as
/// long.
async fn plan_cut(
    ctl: &Ctl,
    master: &MasterKey,
    drive: &str,
    member: Option<&str>,
    bucket: Option<&str>,
    operator: UnixSecs<OperatorClock>,
) -> anyhow::Result<Cut> {
    let on_db = ctl.db_now().await?;
    let note = super::control::clock_note(on_db, operator);
    let mut tx = Tx::new();
    // the revocation the nodes poll, signed; its `not_before` leads the cut by the lead a refresh
    // that began meanwhile and rotated first needs (X-DELTA-EDGE-1)
    tx.push(rowsig::revocation_insert(
        master,
        &azlin_proto::creds::revocation_at(drive, member, on_db),
    ));
    let at = on_db.get();
    // the whole drive: its bucket's long-lived keys too, as a lockdown revokes them (n24), and
    // the check that none is left unrevoked when the transaction commits
    let keys = match bucket {
        Some(b) => {
            rowsig::revoke_keys_in(
                &ctl.client,
                master,
                "bucket = ?",
                args![b],
                at,
                &mut tx,
                KEYS_CHANGED,
            )
            .await?
        }
        None => 0,
    };
    // the whole drive: the shares it received end with it (TESTREVIEW27 shares.rs:409)
    let mut shares = 0;
    if member.is_none() {
        let cut =
            azlin_token::shares::received_share_revocations(&ctl.client, master, drive, on_db)
                .await?;
        shares = cut.len();
        tx.extend(cut);
    }
    Ok(Cut {
        tx,
        keys,
        shares,
        note,
    })
}

/// The revocation of `drive` (X-AR1-11): the signed revocation row, the bucket's long-lived keys
/// and the received shares' revocations are ONE transaction. They were three steps in a row, so a
/// failure after the first - the revocation stood, the thief's long-lived keys did not end - left
/// a drive that said revoked while its keys still opened the bucket. A key made between the read
/// and the commit is refused by the transaction's own check and the cut is planned again; a
/// failure whose answer was lost may have written, and is said so (a second revocation harms
/// nothing). How many keys and shares it cut, and the note of a computer whose clock is not the
/// database's.
async fn cut_off(
    ctl: &Ctl,
    drive: &str,
    member: Option<&str>,
    bucket: Option<&str>,
) -> anyhow::Result<Done> {
    let master = ctl.token_master()?;
    for _ in 0..rowsig::CAS_TRIES {
        let planned = plan_cut(ctl, &master, drive, member, bucket, UnixSecs::new(now())).await?;
        match ctl.client.commit(&planned.tx).await {
            Ok(_) => {
                return Ok(Done {
                    keys: planned.keys,
                    shares: planned.shares,
                    note: planned.note,
                })
            }
            Err(TxError::Refused(why)) if why == KEYS_CHANGED => continue,
            Err(e) => {
                let then = if e.may_have_applied() {
                    "it may have been written: run it again, a second revocation harms nothing"
                } else {
                    "nothing was written: run it again"
                };
                return Err(out::err(
                    out::FAILED,
                    format!("revoke {drive}: {e}; {then}"),
                ));
            }
        }
    }
    Err(rowsig::conflict(&format!("the revocation of drive {drive}")).into())
}

/// `revoke <drive> [--member m]`: the plan (`dry_run`), or the revocation the nodes poll.
pub async fn revoke(
    ctl: &Ctl,
    drive: &str,
    member: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let d = ctl
        .rows(
            "select bucket, tier, status from drives where id = ?",
            args![drive],
        )
        .await?;
    let members: Vec<String> = ctl
        .rows(
            "select member from drive_members where drive = ? and removed_at is null order by added_at",
            args![drive],
        )
        .await?
        .iter()
        .map(|r| col(r, "member"))
        .collect();
    // what the confirm shows: the member, or the whole drive (read from this environment's
    // drives when the registry has it)
    let revoked = Target::new(
        TargetKind::Drive,
        match member {
            Some(m) => format!("member {m} of drive {drive}: its credentials stop working"),
            None => format!("drive {drive}: every device of it loses access"),
        },
    );
    let mut a = Action::destructive(
        "revoke",
        dry_run,
        match member {
            Some(m) => format!("Revoke member {m} of drive {drive}"),
            None => format!("Revoke drive {drive}: every device of it loses access"),
        },
        Targets::one(if d.is_empty() {
            revoked
        } else {
            revoked.claimed(Claim::Own)
        }),
    );
    a.steps.push(format!(
        "insert a revocation of {}{}; every node refuses its credentials on its next poll",
        drive,
        member.map(|m| format!(" member {m}")).unwrap_or_default()
    ));
    // the whole drive: its bucket's long-lived keys too, as a lockdown revokes them (n24)
    let bucket = d
        .first()
        .map(|r| col(r, "bucket"))
        .filter(|b| member.is_none() && !b.is_empty());
    if let Some(b) = &bucket {
        a.steps.push(format!(
            "revoke its bucket {b}'s long-lived keys; the nodes refuse them on their next poll"
        ));
    }
    if d.is_empty() {
        a.warnings.push(format!(
            "no drive {drive} in Turso (a typo, or a drive the token server never minted)"
        ));
    }
    if let Some(m) = member {
        if !members.iter().any(|x| x == m) {
            a.warnings
                .push(format!("{m} is not a current member of {drive}"));
        }
    }
    a.details = json!({
        "drive": drive,
        "member": member,
        "bucket": d.first().map(|r| col(r, "bucket")),
        "tier": d.first().map(|r| col(r, "tier")),
        "status": d.first().map(|r| col(r, "status")),
        "members": members,
    });
    if member.is_none() {
        a.steps.push(
            "revoke the share credentials it holds for other drives' folders (minted under their owners' drives)".into(),
        );
    }
    if dry_run {
        // what the run would say of this computer's clock: it is dated by the database's (EDGE2-1)
        let note = super::control::clock_note(ctl.db_now().await?, UnixSecs::new(now()));
        a.warnings.extend(note);
    } else {
        let Done { keys, shares, note } = cut_off(ctl, drive, member, bucket.as_deref()).await?;
        a.warnings.extend(note);
        ctl.log_done(
            "ctl",
            "revoke",
            Some(&format!(
                "{drive}{}",
                member.map(|m| format!(" member {m}")).unwrap_or_default()
            )),
        )
        .await;
        a.finish(json!({ "revoked": true, "keys_revoked": keys, "shares_revoked": shares }));
    }
    Ok(a)
}

// ---- link blocks -------------------------------------------------------------------------------------------

/// `link block <link-id>`: the plan (`dry_run`), or the link (and the object it maps to) blocked for
/// every node of the fleet.
pub async fn link_block(
    ctl: &Ctl,
    link_id: &str,
    reason: &str,
    report: Option<i64>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let link = ctl
        .rows(
            "select bucket, object_key from public_links where id = ?",
            args![link_id],
        )
        .await?;
    let Some(l) = link.first() else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no public link {link_id}"),
        ));
    };
    let mut a = Action::destructive(
        "link block",
        dry_run,
        format!("Block public link {link_id} for every node"),
        Targets::one(Target::own(
            TargetKind::Link,
            format!(
                "public link {link_id} (bucket {}, object {})",
                col(l, "bucket"),
                col(l, "object_key")
            ),
        )),
    );
    a.steps.push(format!(
        "insert a link block (bucket {}, object {}): {reason}",
        col(l, "bucket"),
        col(l, "object_key")
    ));
    a.steps
        .push("every node refuses the link on its next poll".into());
    a.details = json!({
        "link_id": link_id, "bucket": col(l, "bucket"), "object_key": col(l, "object_key"),
        "reason": reason, "report": report,
    });
    if dry_run {
        return Ok(a);
    }
    let key = l.get("object_key").cloned();
    ctl.link_block_add(&col(l, "bucket"), Some(link_id), key, reason, report)
        .await?;
    ctl.log_done("ctl", "link-block", Some(&format!("{link_id}: {reason}")))
        .await;
    a.finish(json!({ "blocked": true }));
    Ok(a)
}

/// `link unblock <link-id>`: the plan (`dry_run`), or every active block on the link lifted.
pub async fn link_unblock(ctl: &Ctl, link_id: &str, dry_run: bool) -> anyhow::Result<Action> {
    let n = ctl
        .rows(
            "select count(*) as n from link_blocks where link_id = ? and lifted_at is null",
            args![link_id],
        )
        .await?
        .first()
        .map(|r| int(r, "n"))
        .unwrap_or(0);
    let mut a = Action::new(
        "link unblock",
        dry_run,
        format!("Lift the {n} active block(s) on link {link_id}"),
    );
    a.steps.push(
        "set lifted_at on the link's active blocks; the nodes serve it again on their next poll"
            .into(),
    );
    if n == 0 {
        a.warnings
            .push(format!("link {link_id} has no active block"));
    }
    a.details = json!({ "link_id": link_id, "active_blocks": n });
    if dry_run {
        return Ok(a);
    }
    ctl.link_blocks_lift(link_id).await?;
    ctl.log_done("ctl", "link-unblock", Some(link_id)).await;
    a.finish(json!({ "lifted": n }));
    Ok(a)
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkBlocksDoc {
    pub blocks: Vec<LinkBlockRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkBlockRow {
    pub id: i64,
    pub bucket: String,
    pub link_id: Option<String>,
    pub object_key: Option<String>,
    pub reason: String,
    pub report_id: Option<i64>,
    pub created_at: i64,
    pub lifted_at: Option<i64>,
}

pub async fn link_blocks_doc(ctl: &Ctl) -> anyhow::Result<LinkBlocksDoc> {
    let rows = ctl
        .rows(
            "select id, bucket, link_id, object_key, reason, report_id, created_at, lifted_at from link_blocks order by created_at desc limit 100",
            vec![],
        )
        .await?;
    Ok(LinkBlocksDoc {
        blocks: rows
            .iter()
            .map(|r| LinkBlockRow {
                id: int(r, "id"),
                bucket: col(r, "bucket"),
                link_id: opt_str(r, "link_id"),
                object_key: opt_str(r, "object_key"),
                reason: col(r, "reason"),
                report_id: opt_int(r, "report_id"),
                created_at: int(r, "created_at"),
                lifted_at: opt_int(r, "lifted_at"),
            })
            .collect(),
    })
}

pub fn link_blocks_text(doc: &LinkBlocksDoc) -> String {
    let mut out = format!("link blocks ({}):\n", doc.blocks.len());
    for r in &doc.blocks {
        out.push_str(&format!(
            "  #{:<4} {}  {:<24} {:<12} {}{}{}\n",
            r.id,
            rfc3339(r.created_at),
            r.link_id.clone().unwrap_or_default(),
            r.bucket,
            r.reason,
            r.report_id
                .map(|id| format!(" (report #{id})"))
                .unwrap_or_default(),
            r.lifted_at
                .map(|t| format!("  lifted {}", rfc3339(t)))
                .unwrap_or_default()
        ));
    }
    out
}

#[cfg(test)]
mod announcement_tests {
    use super::*;
    use azlin_proto::announce::{Announcement, KIND_OFFSITE};
    use azlin_proto::hrana::{Rows, Value};
    use azlin_proto::master::MasterKey;

    /// `incident drive` lists every announcement of the bucket and says which ones a generation
    /// signed: a planted row shows, marked, since the devices ignore it.
    #[test]
    fn the_drive_s_announcements_are_listed_and_a_planted_one_is_marked() {
        let m = MasterKey::new(0, [7; 32]);
        let a = Announcement {
            bucket: "d-x".into(),
            epoch: 2,
            kind: KIND_OFFSITE.into(),
            as_of: Some(1_000),
            prefix: String::new(),
            announced_at: 2_000,
            announced_by: "ctl".into(),
        };
        let row = |epoch: i64, sig: String| {
            vec![
                Value::Text("d-x".into()),
                Value::Integer(epoch),
                Value::Text(KIND_OFFSITE.into()),
                Value::Integer(1_000),
                Value::Text(String::new()),
                Value::Integer(2_000),
                Value::Text("ctl".into()),
                Value::Text(sig),
            ]
        };
        let rows = Rows {
            cols: [
                "bucket",
                "epoch",
                "kind",
                "as_of",
                "prefix",
                "announced_at",
                "announced_by",
                "sig",
            ]
            .iter()
            .map(|c| c.to_string())
            .collect(),
            rows: vec![row(3, "AAAA".into()), row(2, m.sign_row(&a.msg()))],
            ..Rows::default()
        };
        let listed = announcement_rows(&rows, std::slice::from_ref(&m));
        assert_eq!(listed.len(), 2);
        assert_eq!((listed[0].epoch, listed[0].verified), (3, false));
        assert_eq!((listed[1].epoch, listed[1].verified), (2, true));
    }
}

#[cfg(test)]
mod revoke_tests {
    use super::*;
    use azlin_proto::control::Revocation;
    use azlin_proto::master::MasterKey;

    fn master() -> MasterKey {
        MasterKey::new(0, [3; 32])
    }

    /// `f` with a stand-in database and a trial environment's keychain holding [`master`].
    fn with_db<F, Fut>(f: F)
    where
        F: FnOnce(Ctl) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let dir = tempfile::tempdir().unwrap();
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
        super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, f);
    }

    /// Drive `d_x` (bucket `d-x` on block `b1`) with its owner and a laptop, and two long-lived
    /// keys of its bucket.
    async fn seed(ctl: &Ctl) {
        ctl.apply_schema().await.unwrap();
        let (block, _) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        ctl.bucket_create(
            "d-x",
            &block,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let block_id: i64 = ctl
            .client
            .query("select block_id from buckets where name = 'd-x'", vec![])
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("block_id"))
            .unwrap();
        let rows = [
            format!("insert into drives(id, bucket, block_id, tier, quota_bytes, status, created_at) values('d_x', 'd-x', {block_id}, '1TB', 1, 'active', 0)"),
            "insert into drive_members(drive, member, role, added_at) values('d_x', 'owner', 'owner', 0), ('d_x', 'laptop', 'member', 1)".into(),
            "insert into access_keys(id, bucket, secret_sealed, created_at, expires_at) values('AKONE', 'd-x', 'x', 0, 4102444800), ('AKTWO', 'd-x', 'x', 0, 4102444800)".into(),
        ];
        for sql in rows {
            ctl.client.execute(&sql, vec![]).await.unwrap();
        }
    }

    async fn count(ctl: &Ctl, from_where: &str) -> i64 {
        let sql = format!("select count(*) as n {from_where}");
        let rows = ctl.client.query(&sql, vec![]).await.unwrap();
        rows.first().map(|r| r.i64("n")).unwrap()
    }

    const LIVE_KEYS: &str = "from access_keys where bucket = 'd-x' and revoked_at is null";

    /// Three restore requests of `d-x`: one the token server signed and the leader finished (7 objects), one
    /// a node token wrote itself (`done`, 99 objects, no signature), and one the token server signed whose
    /// prefix a node token then edited together with the word `done`.
    async fn three_requests(ctl: &Ctl) {
        let at = now() - 600;
        let signed = |id: &str, prefix: &str, as_of: i64, requested: i64| {
            rowsig::restore_insert(&master(), id, "d-x", prefix, as_of, requested)
        };
        for ins in [
            signed("r_ok", "docs/", at - 30, at),
            signed("r_edited", "docs/", at - 30, at - 5),
        ] {
            ctl.client.execute(&ins.sql, ins.args).await.unwrap();
        }
        // finished by the leader and latched by the token server: the end the views show is the latch's
        insert_done_latch(
            ctl,
            &master(),
            &azlin_proto::restore_status::Request {
                id: "r_ok".into(),
                bucket: "d-x".into(),
                prefix: "docs/".into(),
                as_of: at - 30,
                requested_at: UnixSecs::new(at),
            },
            4,
            7,
            at + 5,
        )
        .await;
        for sql in [
            format!("update restore_requests set status = 'done', done_at = {}, objects = 7 where id = 'r_ok'", at + 5),
            format!("insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects) values('r_forged', 'd-x', 'docs/', 1, {}, 'done', {}, 99)", at + 1, at + 6),
            "update restore_requests set prefix = 'other/', status = 'done', objects = 50 where id = 'r_edited'".to_string(),
        ] {
            ctl.client.execute(&sql, vec![]).await.unwrap();
        }
    }

    /// X-DELTA-OFFSITE4-6: `incident drive` and `incident list` showed the stored word of every row, so a
    /// request a node token made up (or edited) read `done` with a count of objects of its own, while the
    /// customer's poll answered `refused`. Now only a request the token server signed keeps what its row
    /// says; the others say `altered` and show no report. On the old code the forged row reads `done`
    /// (first failing assertion: the count of `altered` rows, 0 of 2).
    #[test]
    fn x_delta_offsite4_6_incident_says_altered_for_a_request_the_token_server_did_not_sign() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            three_requests(&ctl).await;
            let drive = drive_doc(&ctl, "d_x").await.unwrap();
            let altered: Vec<_> = drive
                .restores
                .iter()
                .filter(|r| r.status == "altered")
                .collect();
            assert_eq!(altered.len(), 2, "{:?}", drive.restores);
            assert!(
                altered
                    .iter()
                    .all(|r| r.objects.is_none() && r.done_at.is_none()),
                "a node's count and time are not shown: {altered:?}"
            );
            assert!(
                altered.iter().all(|r| r
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("does not verify"))),
                "{altered:?}"
            );
            let done: Vec<_> = drive
                .restores
                .iter()
                .filter(|r| r.status == "done")
                .collect();
            assert_eq!(done.len(), 1, "{:?}", drive.restores);
            assert_eq!(done[0].objects, Some(7), "{:?}", done[0]);
            let text = drive_text(&drive);
            assert!(
                text.contains("altered")
                    && !text.contains("(99 objects)")
                    && text.contains("(7 objects)"),
                "{text}"
            );
            // the list across drives says the same
            let list = list_doc(&ctl, azlin_proto::units::Days::new(7))
                .await
                .unwrap();
            let words: Vec<&str> = list.restores.iter().map(|r| r.status.as_str()).collect();
            assert_eq!(
                words.iter().filter(|w| **w == "altered").count(),
                2,
                "{words:?}"
            );
            assert_eq!(
                words.iter().filter(|w| **w == "done").count(),
                1,
                "{words:?}"
            );
        });
    }

    /// X-DELTA-OFFSITE6-1 (ARCH29 9.11, P-C): the last reader of the word. A signed request whose row says `done` with objects of its own and no latch row
    /// behind it is shown as `queued` (`unreported` once it is older than the reach) with the row's word beside it, never as done and never with the node's
    /// numbers; a request whose end the token server latched is shown as the latch says it, with the latch's time, its objects and the node that signed the
    /// report; a latch row a node token forged (a signature no master made) is none. On the old code the word of the row is shown as it is (first failing
    /// assertion: `queued` expected, `done` shown).
    #[test]
    fn x_delta_offsite6_1_incident_shows_the_latch_and_never_the_word_of_a_signed_request() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            let at = now() - 600;
            let request = |id: &str, requested: i64| azlin_proto::restore_status::Request {
                id: id.into(),
                bucket: "d-x".into(),
                prefix: "docs/".into(),
                as_of: requested - 30,
                requested_at: UnixSecs::new(requested),
            };
            let stamps = [
                ("r_latched", at),
                ("r_word", at - 5),
                ("r_old", at - 4 * 3_600),
                ("r_forged_latch", at - 10),
            ];
            for (id, requested) in stamps {
                let ins = rowsig::restore_insert(
                    &master(),
                    id,
                    "d-x",
                    "docs/",
                    requested - 30,
                    requested,
                );
                ctl.client.execute(&ins.sql, ins.args).await.unwrap();
            }
            // every row says done with objects of its own: a node token's word
            ctl.client
                .execute(
                    "update restore_requests set status = 'done', done_at = 5, objects = 99",
                    vec![],
                )
                .await
                .unwrap();
            insert_done_latch(&ctl, &master(), &request("r_latched", at), 4, 7, at + 5).await;
            // a latch row a node token wrote: no master signed it
            ctl.client
                .execute(
                    "insert into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values('r_forged_latch', 'done', 5, 99, null, 4, 'x', 5, 'forged')",
                    vec![],
                )
                .await
                .unwrap();
            let drive = drive_doc(&ctl, "d_x").await.unwrap();
            let by = |requested: i64| {
                drive
                    .restores
                    .iter()
                    .find(|r| r.requested_at == requested)
                    .unwrap_or_else(|| panic!("no row made at {requested}: {:?}", drive.restores))
            };
            let latched = by(at);
            assert_eq!(
                (
                    latched.status.as_str(),
                    latched.objects,
                    latched.done_at,
                    latched.node,
                    latched.row_says.as_deref()
                ),
                ("done", Some(7), Some(at + 5), Some(4), None),
                "{latched:?}"
            );
            for (requested, status) in [
                (at - 5, "queued"),
                (at - 10, "queued"),
                (at - 4 * 3_600, "unreported"),
            ] {
                let r = by(requested);
                assert_eq!(r.status, status, "{r:?}");
                assert!(
                    r.objects.is_none() && r.done_at.is_none() && r.node.is_none(),
                    "a node's numbers are not shown: {r:?}"
                );
                assert_eq!(r.row_says.as_deref(), Some("done"), "{r:?}");
            }
            assert!(
                by(at - 4 * 3_600)
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("no verified report")),
                "{:?}",
                by(at - 4 * 3_600)
            );
            let text = drive_text(&drive);
            assert!(
                text.contains("the row itself says 'done'") && !text.contains("(99 objects)"),
                "{text}"
            );
            // the list across drives says the same
            let list = list_doc(&ctl, azlin_proto::units::Days::new(7))
                .await
                .unwrap();
            let words: Vec<&str> = list.restores.iter().map(|r| r.status.as_str()).collect();
            for (word, n) in [("done", 1), ("queued", 2), ("unreported", 1)] {
                assert_eq!(
                    words.iter().filter(|w| **w == word).count(),
                    n,
                    "{word}: {words:?}"
                );
            }
        });
    }

    /// A read of the restore requests that fails is an error the operator sees, not "restores (0)": the
    /// old `unwrap_or_default()` listed nothing for a database that did not answer.
    #[test]
    fn x_delta_offsite4_6_a_restore_read_that_fails_is_an_error_and_no_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
        let on = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fail = super::super::faulty_db_tests::fail_from("from restore_requests", 0);
        super::super::faulty_db_tests::with_faulty_db(
            dir.path(),
            "trial",
            &vars,
            super::super::faulty_db_tests::armed(&on, fail),
            |ctl| async move {
                seed(&ctl).await;
                on.store(true, std::sync::atomic::Ordering::SeqCst);
                let e = drive_doc(&ctl, "d_x")
                    .await
                    .expect_err("the restore requests did not read");
                assert!(
                    format!("{e:#}").contains("restore requests do not read"),
                    "{e:#}"
                );
                let e = list_doc(&ctl, azlin_proto::units::Days::new(7))
                    .await
                    .expect_err("the restore requests did not read");
                assert!(
                    format!("{e:#}").contains("restore requests do not read"),
                    "{e:#}"
                );
            },
        );
    }

    /// X-DELTA-OFFSITE5-2: `azctl incident drive` and `incident list` died on the rows they exist to show. They read
    /// `select *` of the table, so one row a node token filled with a megabyte, ten of them above the control database's
    /// answer limit, or a value the client refuses made the command an error. For a junk row of every shape the stand-in
    /// database takes (the ones that need a REAL infinity cannot cross the Hrana wire and are left to the loop's and the token
    /// server's tests): the drive's view and the list answer, show the signed request the leader finished as it is and every
    /// junk row as `altered`, with none of its report.
    #[test]
    fn x_delta_offsite5_2_incident_reads_through_junk_of_every_shape() {
        use azlin_proto::restore_matrix as matrix;
        for (tag, shape) in matrix::shapes().iter().enumerate() {
            if shape.refused || shape.name.contains("9e999") {
                continue;
            }
            let shape = *shape;
            with_db(|ctl| async move {
                seed(&ctl).await;
                three_requests(&ctl).await;
                let w = matrix::World {
                    bucket: "d-x".into(),
                    now: azlin_proto::units::UnixSecs::new(now()),
                    request_at: azlin_proto::units::UnixSecs::new(now() - 7_200),
                };
                // few enough (with the three requests) that the newest twenty of a drive's view hold them all, whatever stamp a junk row has
                for i in 0..shape.count(10, 3) {
                    let mut v = shape.row(tag, matrix::Role::Sweep, i, &w).to_vec();
                    // what a node token writes to be shown: the word `done`, a count of objects of its own
                    if shape.column != "status" {
                        if let Some(word) = v.get_mut(5) {
                            *word = azlin_proto::hrana::Value::Text("done".into());
                        }
                    }
                    ctl.client
                        .execute(&shape.insert_sql(), v)
                        .await
                        .unwrap_or_else(|e| {
                            panic!("{}: the stand-in refused a row: {e}", shape.name)
                        });
                }
                let drive = drive_doc(&ctl, "d_x")
                    .await
                    .unwrap_or_else(|e| panic!("{}: the drive's view died: {e:#}", shape.name));
                let ok: Vec<_> = drive
                    .restores
                    .iter()
                    .filter(|r| r.status == "done")
                    .collect();
                assert_eq!(ok.len(), 1, "{}: {:?}", shape.name, drive.restores);
                assert_eq!(ok[0].objects, Some(7), "{}", shape.name);
                assert!(
                    drive
                        .restores
                        .iter()
                        .all(|r| r.status == "done" || r.status == "altered"),
                    "{}: a junk row is shown as altered: {:?}",
                    shape.name,
                    drive.restores
                );
                let list = list_doc(&ctl, azlin_proto::units::Days::new(7))
                    .await
                    .unwrap_or_else(|e| panic!("{}: the list died: {e:#}", shape.name));
                assert!(
                    list.restores.iter().any(|r| r.status == "done"),
                    "{}: {:?}",
                    shape.name,
                    list.restores
                );
            });
        }
    }

    /// X-DELTA-OFFSITE5-2, the value the client refuses: a REAL infinity in an integer column (`9e999`, which only SQL text can
    /// store through this stand-in: JSON has no infinity, the control database writes it as `null`). `select *` of the table
    /// made ONE such row an error of `incident drive` and `incident list` ("a value that does not read"): they died on the rows they
    /// exist to show. The report columns are bounded in SQL (a REAL is no integer: it reads as NULL) and a stamp that is no
    /// integer is not listed. On the old code the first assertion fails with the client's error.
    #[test]
    fn x_delta_offsite5_2_a_value_the_client_refuses_does_not_kill_the_incident_views() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            three_requests(&ctl).await;
            let at = now();
            for sql in [
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects) values('r_inf1', 'd-x', 'docs/', 1, 9e999, 'done', 1, 1)".to_string(),
                format!("insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects) values('r_inf2', 'd-x', 'docs/', 1, {}, 'done', 9e999, 9e999)", at - 700),
            ] {
                ctl.client.execute(&sql, vec![]).await.unwrap();
            }
            let drive = drive_doc(&ctl, "d_x").await.unwrap_or_else(|e| {
                panic!("the drive's view died on a value the client refuses: {e:#}")
            });
            assert!(
                drive.restores.iter().any(|r| r.status == "done"),
                "{:?}",
                drive.restores
            );
            let list = list_doc(&ctl, azlin_proto::units::Days::new(7))
                .await
                .unwrap_or_else(|e| panic!("the list died on a value the client refuses: {e:#}"));
            assert!(
                list.restores.iter().any(|r| r.status == "done"),
                "{:?}",
                list.restores
            );
        });
    }

    /// TESTREVIEW27 (incident.rs:776): `revoke --member` cuts that member alone - one signed
    /// revocation naming it, the drive's long-lived keys untouched - and `--dry-run` writes
    /// nothing; revoking the whole drive cuts every member (no member named) and its bucket's keys.
    #[test]
    fn revoking_a_member_leaves_the_drives_keys_and_other_members() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            let plan = revoke(&ctl, "d_x", Some("laptop"), true).await.unwrap();
            assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
            assert_eq!(
                count(&ctl, "from revocations").await,
                0,
                "a dry run writes nothing"
            );
            assert_eq!(count(&ctl, LIVE_KEYS).await, 2);
            let before = ctl.db_now().await.unwrap().get();
            revoke(&ctl, "d_x", Some("laptop"), false).await.unwrap();
            led(
                &ctl,
                "a member's cut",
                before,
                ctl.db_now().await.unwrap().get(),
            )
            .await;
            let rows = ctl
                .client
                .query(
                    "select drive, member, not_before, created_at, sig from revocations",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "one revocation");
            let r = rows.first().unwrap();
            let (drive, member) = (r.str("drive"), r.opt_str("member"));
            assert_eq!((drive.as_str(), member.as_deref()), ("d_x", Some("laptop")));
            let signed = Revocation {
                drive,
                member,
                not_before: r.i64("not_before"),
                created_at: r.i64("created_at"),
            };
            let msg = rowsig::revocation_msg(&signed);
            let sig = r.opt_str("sig");
            assert!(
                rowsig::signed_by_any(&[master()], &msg, sig.as_deref()),
                "signed: {sig:?}"
            );
            // X-DELTA-EDGE-1: the operator's cut leads its request as the token server's rows do
            assert_eq!(
                signed.not_before - signed.created_at,
                azlin_proto::creds::REVOCATION_LEAD_SECS.to_i64(),
                "{signed:?}"
            );
            assert_eq!(count(&ctl, LIVE_KEYS).await, 2, "the drive's keys stay");
            // the whole drive, planned: nothing more written
            revoke(&ctl, "d_x", None, true).await.unwrap();
            assert_eq!(count(&ctl, "from revocations").await, 1);
            assert_eq!(count(&ctl, LIVE_KEYS).await, 2);
            // and done: every member, and the bucket's keys
            revoke(&ctl, "d_x", None, false).await.unwrap();
            let whole = "from revocations where drive = 'd_x' and member is null";
            assert_eq!(count(&ctl, whole).await, 1);
            assert_eq!(count(&ctl, LIVE_KEYS).await, 0, "its keys revoked");
            // every row now - the member's and the whole drive's - leads a second of the database's
            let after = ctl.db_now().await.unwrap().get();
            led(&ctl, "a member's cut and the whole drive's", before, after).await;
        });
    }

    /// TESTREVIEW27 (share_tests.rs:439, shares.rs:409): `azctl revoke <drive>` cuts the share
    /// credentials the drive holds for another drive's folder - minted under the owner's drive,
    /// so the drive's own revocation does not reach them - with a signed revocation of the
    /// share's member on the owner's drive, committed in Turso; only of the live share (not one
    /// never accepted or revoked), and the shares stay. `--member` cuts none of them.
    #[test]
    fn azctl_revoke_cuts_the_share_credentials_it_holds() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            for sql in [
                "insert into drives(id, bucket, block_id, tier, quota_bytes, status, created_at) values('d_y', 'd-y', 1, '1TB', 1, 'active', 0)",
                "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, created_at, accepted_at) values('s_1', 'd-y', 'shared/a/', 'd_y', 'd_x', 'rw', 1, 2)",
                "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, created_at) values('s_2', 'd-y', 'shared/b/', 'd_y', 'd_x', 'ro', 1)",
                "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, created_at, accepted_at, revoked_at) values('s_3', 'd-y', 'shared/c/', 'd_y', 'd_x', 'rw', 1, 2, 3)",
            ] {
                ctl.client.execute(sql, vec![]).await.unwrap();
            }
            let on_owner = "from revocations where drive = 'd_y'";
            let before = ctl.db_now().await.unwrap().get();
            revoke(&ctl, "d_x", Some("laptop"), false).await.unwrap();
            assert_eq!(
                count(&ctl, on_owner).await,
                0,
                "a member's revoke cuts no share"
            );
            let done = revoke(&ctl, "d_x", None, false).await.unwrap();
            assert_eq!(done.result["shares_revoked"], json!(1), "{}", done.result);
            // the member's row, the drive's own and the share credentials' row on the owner's drive
            let after = ctl.db_now().await.unwrap().get();
            led(&ctl, "a whole-drive cut and its share cut", before, after).await;
            let rows = ctl
                .client
                .query(
                    "select drive, member, not_before, created_at, sig from revocations where drive = 'd_y'",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "the live share alone");
            let r = rows.first().unwrap();
            assert_eq!(r.opt_str("member").as_deref(), Some("share:s_1"));
            let signed = Revocation {
                drive: r.str("drive"),
                member: r.opt_str("member"),
                not_before: r.i64("not_before"),
                created_at: r.i64("created_at"),
            };
            let sig = r.opt_str("sig");
            assert!(
                rowsig::signed_by_any(
                    &[master()],
                    &rowsig::revocation_msg(&signed),
                    sig.as_deref()
                ),
                "the nodes honour it signed: {sig:?}"
            );
            assert_eq!(
                count(&ctl, "from share_grants where revoked_at is null").await,
                2,
                "the shares themselves stay"
            );
        });
    }

    /// TESTREVIEW27 (share_tests.rs:439, shares.rs:409): `revoke <drive>` on azctl's real database
    /// cuts the share credentials the drive holds for other drives' folders - minted under the
    /// owners' drives, so one revocation of the share's member on each owner's drive - for every
    /// share it received and took, and only those: not one it was offered and never took, not one
    /// revoked already, not one it gave; the shares themselves stay. `revoke --member` cuts none.
    #[test]
    fn azctl_revoke_cuts_only_the_shares_it_took_on_every_owner_drive() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            let grants = "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, cap_bytes, created_at, accepted_at, revoked_at) values \
                ('s_1', 'd-y', 'team/', 'd_y', 'd_x', 'ro', 0, 1, 2, null), \
                ('s_2', 'd-y', 'later/', 'd_y', 'd_x', 'ro', 0, 1, null, null), \
                ('s_3', 'd-z', 'old/', 'd_z', 'd_x', 'ro', 0, 1, 2, 3), \
                ('s_4', 'd-x', 'mine/', 'd_x', 'd_w', 'ro', 0, 1, 2, null)";
            ctl.client.execute(grants, vec![]).await.unwrap();
            let shares_cut = "from revocations where member like 'share:%'";
            let before = ctl.db_now().await.unwrap().get();
            revoke(&ctl, "d_x", Some("laptop"), false).await.unwrap();
            assert_eq!(
                count(&ctl, shares_cut).await,
                0,
                "a member's revocation cuts no share"
            );
            let done = revoke(&ctl, "d_x", None, false).await.unwrap();
            let after = ctl.db_now().await.unwrap().get();
            led(&ctl, "a whole-drive cut and its share cuts", before, after).await;
            let cut = ctl
                .client
                .query(
                    "select drive, member, sig from revocations where member like 'share:%'",
                    vec![],
                )
                .await
                .unwrap();
            let named: Vec<(String, String)> = cut
                .iter()
                .map(|r| (r.str("drive"), r.str("member")))
                .collect();
            assert_eq!(
                named,
                vec![("d_y".to_string(), "share:s_1".to_string())],
                "the one share it took and holds"
            );
            assert!(
                cut.first().and_then(|r| r.opt_str("sig")).is_some(),
                "the revocation is signed"
            );
            assert_eq!(done.result["shares_revoked"], json!(1), "{}", done.result);
            assert_eq!(
                count(&ctl, "from share_grants where revoked_at is null").await,
                3,
                "the shares themselves stay"
            );
        });
    }

    /// Drive `d_y` and one share of its folder that `d_x` took, for the cuts that go to the owner.
    async fn seed_share(ctl: &Ctl) {
        for sql in [
            "insert into drives(id, bucket, block_id, tier, quota_bytes, status, created_at) values('d_y', 'd-y', 1, '1TB', 1, 'active', 0)",
            "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, created_at, accepted_at) values('s_1', 'd-y', 'shared/a/', 'd_y', 'd_x', 'rw', 1, 2)",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
    }

    /// X-AR1-11: the revocation row, the bucket's long-lived keys and the received shares' revocations
    /// are one transaction. A share revocation the database refuses leaves NO revocation of the
    /// drive and no revoked key (they were three steps: the revocation stood, the keys were cut, the
    /// shares were not, and the drive said revoked); the run again, the database willing, cuts it whole.
    #[test]
    fn x_ar1_11_a_share_cut_the_database_refuses_leaves_nothing_of_the_revocation() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            seed_share(&ctl).await;
            let planted = "create trigger refuse_share_cut before insert on revocations when new.member like 'share:%' begin select raise(abort, 'planted'); end";
            ctl.client.execute(planted, vec![]).await.unwrap();
            let err = revoke(&ctl, "d_x", None, false)
                .await
                .expect_err("the share cut is refused");
            assert!(format!("{err:#}").contains("revoke d_x"), "{err:#}");
            assert_eq!(
                count(&ctl, "from revocations").await,
                0,
                "no revocation of the drive stands"
            );
            assert_eq!(count(&ctl, LIVE_KEYS).await, 2, "no key was revoked");
            ctl.client
                .execute("drop trigger refuse_share_cut", vec![])
                .await
                .unwrap();
            let done = revoke(&ctl, "d_x", None, false).await.unwrap();
            assert_eq!(done.result["keys_revoked"], json!(2), "{}", done.result);
            assert_eq!(
                count(&ctl, "from revocations").await,
                2,
                "the drive's and the share's"
            );
            assert_eq!(count(&ctl, LIVE_KEYS).await, 0);
        });
    }

    /// X-AR1-11: a long-lived key the database will not revoke (the second of two) leaves the first
    /// unrevoked too and the revocation row unwritten - not a revocation with half the keys cut.
    #[test]
    fn x_ar1_11_a_key_the_database_will_not_revoke_leaves_the_revocation_unwritten() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            let planted = "create trigger refuse_key_cut before update of revoked_at on access_keys when new.id = 'AKTWO' begin select raise(abort, 'planted'); end";
            ctl.client.execute(planted, vec![]).await.unwrap();
            revoke(&ctl, "d_x", None, false)
                .await
                .expect_err("the key cut is refused");
            assert_eq!(count(&ctl, "from revocations").await, 0);
            assert_eq!(
                count(&ctl, LIVE_KEYS).await,
                2,
                "AKONE is not cut without AKTWO"
            );
            // a member's revocation touches no key: it goes in beside the refusing trigger
            revoke(&ctl, "d_x", Some("laptop"), false).await.unwrap();
            assert_eq!(count(&ctl, "from revocations").await, 1);
        });
    }

    /// X-AR1-11: a long-lived key made AFTER the read that listed the keys would outlive the
    /// revocation; the transaction's own check refuses the plan (nothing is written) and the cut,
    /// planned again from a new read, revokes all three.
    #[test]
    fn x_ar1_11_a_key_made_after_the_read_is_refused_and_the_cut_planned_again() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            let master = ctl.token_master().unwrap();
            let planned = plan_cut(
                &ctl,
                &master,
                "d_x",
                None,
                Some("d-x"),
                UnixSecs::new(now()),
            )
            .await
            .unwrap();
            assert_eq!(planned.keys, 2);
            let made = "insert into access_keys(id, bucket, secret_sealed, created_at, expires_at) values('AKTHREE', 'd-x', 'x', 0, 4102444800)";
            ctl.client.execute(made, vec![]).await.unwrap();
            match ctl.client.commit(&planned.tx).await {
                Err(TxError::Refused(why)) => assert_eq!(why, KEYS_CHANGED),
                other => panic!("the plan of two keys must be refused: {other:?}"),
            }
            assert_eq!(
                count(&ctl, "from revocations").await,
                0,
                "nothing of the refused plan was written"
            );
            assert_eq!(count(&ctl, LIVE_KEYS).await, 3);
            let done = cut_off(&ctl, "d_x", None, Some("d-x")).await.unwrap();
            assert_eq!((done.keys, done.shares), (3, 0));
            assert_eq!(count(&ctl, LIVE_KEYS).await, 0);
        });
    }

    /// X-DELTA-INTEGRITY3-8, the azctl twin of the token server's `every writer of a revocation leads
    /// its request`: EVERY row of `revocations` - the drive's own, a member's, and the share
    /// credentials' rows on the owners' drives - was written at a second of the control database's
    /// (read before and after the run: `before..=after`) and leads that second by the lead. The checks
    /// here before looked at one member row of one writer.
    async fn led(ctl: &Ctl, what: &str, before: i64, after: i64) {
        let lead = azlin_proto::creds::REVOCATION_LEAD_SECS.to_i64();
        let rows = ctl
            .client
            .query(
                "select drive, member, not_before, created_at from revocations",
                vec![],
            )
            .await
            .unwrap();
        assert!(!rows.is_empty(), "{what}: no revocation row written");
        for r in rows.iter() {
            let (drive, member) = (r.str("drive"), r.opt_str("member"));
            assert!(
                (before..=after).contains(&r.i64("created_at")),
                "{what}: {drive} {member:?} stamped {}, the database's second is {before}..{after}",
                r.i64("created_at")
            );
            assert_eq!(
                r.i64("not_before") - r.i64("created_at"),
                lead,
                "{what}: {drive} {member:?} does not lead its stamp by the lead"
            );
        }
    }

    /// EDGE2-1 (the old code: the cut's `not_before` was this computer's second plus the lead, and the
    /// credentials it must cut were minted with the Workers' clock): a computer 60 s behind the control
    /// database - a VM resumed from a snapshot, a laptop before its first sync after wake - wrote a
    /// row that leads ITS clock, so a credential a Worker minted in the last `skew - lead` seconds
    /// (the refresh that rotated first, the E12 interleave with the lead gone) was not cut. The cut is
    /// dated by the database's clock, read in the call: the row, the keys' `revoked_at` and the share
    /// credentials' rows carry its second and lead it, whatever this computer says, and the run says
    /// that this computer's clock is not the database's.
    #[test]
    fn x_delta_edge2_1_a_cut_is_dated_by_the_database_when_this_computer_runs_behind() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            seed_share(&ctl).await;
            let master = ctl.token_master().unwrap();
            let before = ctl.db_now().await.unwrap().get();
            // this computer's clock runs a minute behind the database's
            let behind = UnixSecs::<OperatorClock>::new(before - 60);
            let planned = plan_cut(&ctl, &master, "d_x", None, Some("d-x"), behind)
                .await
                .unwrap();
            let after = ctl.db_now().await.unwrap().get();
            ctl.client.commit(&planned.tx).await.unwrap();
            // the drive's own row and the share credentials' rows of the owner's drive
            led(
                &ctl,
                "a cut planned by a computer 60 s behind",
                before,
                after,
            )
            .await;
            assert_eq!(
                count(&ctl, "from revocations").await,
                2,
                "the drive's and its share's"
            );
            let keys = ctl
                .client
                .query(
                    "select revoked_at from access_keys where revoked_at is not null",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(keys.len(), 2, "its keys are cut");
            assert!(
                keys.iter().all(|k| k.i64("revoked_at") >= before),
                "a key was revoked at this computer's second"
            );
            let note = planned.note.expect("the computer's clock is named");
            assert!(note.contains("60 s behind"), "{note}");
            // a computer within the lead says nothing
            let near = UnixSecs::<OperatorClock>::new(ctl.db_now().await.unwrap().get() - 3);
            let again = plan_cut(&ctl, &master, "d_x", None, Some("d-x"), near)
                .await
                .unwrap();
            assert_eq!(again.note, None);
        });
    }

    /// EDGE2-1: `Ctl::revoke` - what `dev drive delete`, the chaos and isolation suites write the
    /// row with - is dated by the control database's clock too, and leads it.
    #[test]
    fn x_delta_edge2_1_ctl_revoke_is_dated_by_the_database() {
        with_db(|ctl| async move {
            seed(&ctl).await;
            let before = ctl.db_now().await.unwrap().get();
            ctl.revoke("d_x", Some("laptop")).await.unwrap();
            let after = ctl.db_now().await.unwrap().get();
            led(&ctl, "Ctl::revoke", before, after).await;
            assert_eq!(count(&ctl, "from revocations").await, 1);
        });
    }

    // ---- the revocation through every cut (X-AR1-11; RF16, AR1-8) ----------------------------------

    use super::super::testing::cuts::{every_cut, in_world, Rig};

    /// The cut matrix's world: [`seed`]'s drive with its two keys and the share it took, behind
    /// the cut plan, and the token master in the run's keychain.
    async fn cut_world(rig: &Rig) -> Ctl {
        let name = super::super::config::secret_name("trial", "token-master");
        super::super::keychain::set(&name, &master().entry()).unwrap();
        let ctl = Ctl::with_token(&rig.url, None, "trial");
        seed(&ctl).await;
        seed_share(&ctl).await;
        ctl
    }

    async fn revoke_the_drive(_: &Rig, ctl: &Ctl) -> Result<(), String> {
        revoke(ctl, "d_x", None, false)
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
    }

    async fn scalar(ctl: &Ctl, sql: &str) -> Result<i64, String> {
        let rows = ctl
            .client
            .query(sql, vec![])
            .await
            .map_err(|e| e.to_string())?;
        let row = rows.first().ok_or("the count answered no row")?;
        row.int("n").map_err(|e| e.to_string())
    }

    /// Whether the drive's own revocation stands, how many of its bucket's keys are live, and
    /// whether the revocation of the share it took stands.
    async fn cut_state(ctl: &Ctl) -> Result<(bool, i64, bool), String> {
        let drive = "select count(*) as n from revocations where drive = 'd_x' and member is null";
        let keys =
            "select count(*) as n from access_keys where bucket = 'd-x' and revoked_at is null";
        let share =
            "select count(*) as n from revocations where drive = 'd_y' and member = 'share:s_1'";
        Ok((
            scalar(ctl, drive).await? > 0,
            scalar(ctl, keys).await?,
            scalar(ctl, share).await? > 0,
        ))
    }

    /// The three halves of the cut stand together or none does: never the revocation with the
    /// thief's keys still live, never the keys cut with no revocation.
    async fn the_cut_is_whole_or_absent(_: &Rig, ctl: &Ctl) -> Result<(), String> {
        match cut_state(ctl).await? {
            (false, 2, false) | (true, 0, true) => Ok(()),
            (drive, keys, share) => Err(format!(
                "the drive's revocation {drive}, live keys {keys} of 2, the share's revocation {share}"
            )),
        }
    }

    async fn cut_summary(_: &Rig, ctl: &Ctl) -> String {
        cut_state(ctl)
            .await
            .map_or_else(|e| format!("unread: {e}"), |s| format!("{s:?}"))
    }

    /// X-AR1-11 through every request: the revocation row, the bucket's keys and the received
    /// shares' revocations are written together or not at all, whichever request is failed, lost
    /// or never sent, and a run again ends with all three (the old three steps were caught half
    /// way by the matrix: the revocation stood, the keys did not end).
    #[test]
    fn x_ar1_11_a_revocation_is_whole_after_every_cut() {
        in_world(|| async {
            let ran = every_cut(
                "incident_revoke",
                cut_world,
                revoke_the_drive,
                revoke_the_drive,
                the_cut_is_whole_or_absent,
                cut_summary,
            )
            .await;
            assert!(ran.runs >= 6, "{ran:?}");
        });
    }

    /// X-AR1-11: a commit whose answer was lost may have been written; the error says so and the
    /// run again finishes (a second revocation row of the same drive harms nothing).
    #[test]
    fn x_ar1_11_a_cut_whose_answer_was_lost_says_it_may_have_been_written_and_runs_again() {
        let dir = tempfile::tempdir().unwrap();
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
        super::super::faulty_db_tests::with_db_faults(
            dir.path(),
            "trial",
            &vars,
            std::sync::Arc::new(|_: &str| false),
            super::super::faulty_db_tests::lose_once("insert into revocations"),
            None,
            |ctl| async move {
                seed(&ctl).await;
                let err = revoke(&ctl, "d_x", None, false)
                    .await
                    .expect_err("the answer was lost");
                let text = format!("{err:#}");
                assert!(text.contains("may have been written"), "{text}");
                assert_eq!(
                    count(&ctl, LIVE_KEYS).await,
                    0,
                    "the stand-in did apply it, as the text says it may"
                );
                let done = revoke(&ctl, "d_x", None, false).await.unwrap();
                assert_eq!(done.result["revoked"], json!(true));
                assert_eq!(
                    count(
                        &ctl,
                        "from revocations where drive = 'd_x' and member is null"
                    )
                    .await,
                    2,
                    "a second revocation row harms nothing"
                );
            },
        );
    }

    /// X-DELTA-OPS-CMD-32: the plans of `revoke` and `link block` name what they cut off: the drive
    /// (read from the registry when it is there, named by the arguments when it is not), the
    /// member, the link (the old code set `destructive` by hand and listed no target).
    #[test]
    fn x_delta_ops_cmd_32_the_plans_of_a_revoke_and_a_link_block_name_their_target() {
        use super::super::target::{Claim, TargetKind};
        with_db(|ctl| async move {
            seed(&ctl).await;
            let whole = revoke(&ctl, "d_x", None, true).await.unwrap();
            let member = revoke(&ctl, "d_x", Some("laptop"), true).await.unwrap();
            let unknown = revoke(&ctl, "d_nobody", None, true).await.unwrap();
            for (what, plan, claim) in [
                ("the drive", &whole, Claim::Own),
                ("the member", &member, Claim::Own),
                ("a drive the registry lacks", &unknown, Claim::Unknown),
            ] {
                assert!(plan.is_destructive() && plan.dry_run, "{what}: {plan:?}");
                assert_eq!(plan.targets().len(), 1, "{what}: {:?}", plan.targets());
                assert_eq!(plan.targets()[0].kind, TargetKind::Drive, "{what}");
                assert_eq!(plan.targets()[0].claim, claim, "{what}");
            }
            assert!(
                member.targets()[0].words.contains("laptop"),
                "{:?}",
                member.targets()
            );
            let link = "insert into public_links(id, bucket, object_key, created_at) values('l1', 'd-x', 'k', 1)";
            ctl.client.execute(link, vec![]).await.unwrap();
            let block = link_block(&ctl, "l1", "abuse", None, true).await.unwrap();
            assert!(block.is_destructive() && block.dry_run, "{block:?}");
            assert_eq!(block.targets().len(), 1, "{:?}", block.targets());
            assert_eq!(block.targets()[0].kind, TargetKind::Link);
            assert!(
                block.targets()[0].words.contains("l1"),
                "{:?}",
                block.targets()
            );
        });
    }
}

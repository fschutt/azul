//! `azctl drives` (CONTRACT ban v1): ban a drive with a grace period - its share links and
//! presigned links stop at once, it reads (and never writes) until the grace ends, then it locks
//! and the cancelled drives' rule deletes it -, lift a ban, and delete the objects behind a
//! reported share link (an encrypted drive's operator never sees names: the link's share key
//! opens its manifest, which names the objects by id). Every call goes to the drive's log
//! (`lockdown_log`, what `incident drive` shows) with the operator, and to `rollout_log`.

use std::time::Duration;

use azlin_proto::args;
use azlin_proto::control::Block;
use azlin_proto::creds::Perms;
use azlin_proto::hrana::Row;
use azlin_proto::s3req::{parse_list_v2, xml_all, S3Client};
use azlin_proto::share::{self, ShareLink};
use azlin_proto::units::{DbClock, UnixSecs};
use azlin_token::ban as tban;
use serde::Serialize;
use serde_json::json;

use super::config;
use super::control::Ctl;
use super::out::{self, Action};
use super::signed::Signed;
use super::target::{Target, TargetKind, Targets};
use super::testing;
use azinit::util::now;

/// The longest list of keys one `delete-objects` takes.
pub const MAX_KEYS: usize = 1000;

/// What a link block of `delete-objects` gives as its reason (an unban lifts none of them).
pub const REMOVED_PREFIX: &str = "removed: ";

/// The most share manifests one ban reads from a drive's shares folder. A customer writes manifests
/// with the drive's own credentials and the token server's cap of 64 shares does not apply to them,
/// so a listing without a bound could read a drive's folder for hours (REVIEW28 C6-10).
pub const MANIFESTS_MAX: usize = 20_000;

/// The most link blocks that go into the ban's own transaction; the others follow in batches of
/// this size once the ban stands. One Hrana request with a statement per manifest could be refused
/// for its size, and the drive that most needs the ban would be the one that cannot get it
/// (REVIEW28 C6-10).
pub const BAN_TX_BLOCKS: usize = 200;

/// A grace in hours: 0 (it locks at once) to `azlin_token::tban::MAX_GRACE_HOURS`.
pub fn grace_ok(hours: i64) -> Result<i64, String> {
    if (0..=tban::MAX_GRACE_HOURS).contains(&hours) {
        Ok(hours)
    } else {
        Err(format!(
            "a grace of 0 to {} hours, not {hours}",
            tban::MAX_GRACE_HOURS
        ))
    }
}

/// The share manifests among a bucket's `keys` (`.azlin/shares/<id>.azs`).
pub fn manifests_in(keys: &[String]) -> Vec<String> {
    keys.iter()
        .filter(|k| {
            k.strip_prefix(share::SHARES_PREFIX)
                .is_some_and(|rest| rest.ends_with(".azs") && !rest.contains('/'))
        })
        .cloned()
        .collect()
}

/// The share a reported `link` names, when it is one of `bucket`'s.
pub fn share_target(link: &str, bucket: &str) -> Result<ShareLink, String> {
    let l = share::parse_link(link).map_err(|e| e.to_string())?;
    if let Some(b) = &l.manifest_bucket {
        if b != bucket {
            return Err(format!(
                "the link is another drive's (bucket {b}, not {bucket})"
            ));
        }
    }
    Ok(l)
}

/// `--key` values: trimmed, each once, 1 to [`MAX_KEYS`].
pub fn keys_ok(keys: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let k = k.trim();
        if !k.is_empty() && !out.iter().any(|o| o == k) {
            out.push(k.to_string());
        }
    }
    if out.is_empty() {
        return Err("no object key given".into());
    }
    if out.len() > MAX_KEYS {
        return Err(format!(
            "at most {MAX_KEYS} keys at a time, not {}",
            out.len()
        ));
    }
    Ok(out)
}

/// Who runs this, as the drive's log names them: `ctl:<login>`.
/// Every banned drive (CONTRACT ban v1), the soonest grace end first.
pub const BANS_SQL: &str = "select d.id, d.bucket, d.ban_reason, d.ban_until, b.ban_until as bucket_ban_until from drives d left join buckets b on b.name = d.bucket where d.ban_until is not null order by d.ban_until";

/// `drives bans`: every banned drive, why, and when its grace ends (or that it is locked).
#[derive(Debug, Clone, Serialize)]
pub struct BansDoc {
    pub bans: Vec<BanRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BanRow {
    pub drive: String,
    pub bucket: String,
    pub reason: Option<String>,
    /// The grace's end: writes and links stop at once, everything else at this time.
    pub ban_until: i64,
    /// The grace is over: nothing is served any more.
    pub locked: bool,
    /// Hours of grace left, rounded up; none once locked.
    pub hours_left: Option<i64>,
    /// The bucket's own ban as the nodes read it (null: not mirrored yet).
    pub bucket_ban_until: Option<i64>,
}

/// The document of [`BANS_SQL`]'s rows at `now`.
pub fn bans_doc(rows: &azlin_proto::hrana::Rows, now: i64) -> BansDoc {
    BansDoc {
        bans: rows
            .iter()
            .map(|r| {
                let ban_until = r.i64("ban_until");
                let locked = now >= ban_until;
                BanRow {
                    drive: r.str("id"),
                    bucket: r.str("bucket"),
                    reason: r.opt_str("ban_reason"),
                    ban_until,
                    locked,
                    hours_left: (!locked)
                        .then(|| ban_until.saturating_sub(now).saturating_add(3_599) / 3_600),
                    bucket_ban_until: r.opt_i64("bucket_ban_until"),
                }
            })
            .collect(),
    }
}

/// `azctl drives bans`.
pub async fn bans(ctl: &Ctl) -> anyhow::Result<BansDoc> {
    let rows = ctl.client.query(BANS_SQL, vec![]).await?;
    Ok(bans_doc(&rows, now()))
}

pub fn bans_text(d: &BansDoc) -> String {
    let mut out = format!("{} banned drive(s)\n", d.bans.len());
    for b in &d.bans {
        let when = if b.locked {
            "locked".to_string()
        } else {
            format!("{} h of grace left", b.hours_left.unwrap_or(0))
        };
        out.push_str(&format!(
            "  {} ({}): {} until {} - {when}\n",
            b.drive,
            b.bucket,
            b.reason.as_deref().unwrap_or("-"),
            azlin_proto::time::rfc3339(b.ban_until)
        ));
    }
    out
}

pub fn operator() -> String {
    let login = crate::ctx::var("USER")
        .or_else(|_| crate::ctx::var("LOGNAME"))
        .unwrap_or_default();
    let clean: String = login
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(32)
        .collect();
    let who = if clean.is_empty() { "operator" } else { &clean };
    format!("ctl:{who}")
}

/// A drive as the commands need it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DriveFacts {
    pub id: String,
    pub bucket: String,
    pub block_id: i64,
    /// The block's S3 endpoint.
    pub endpoint: String,
    pub status: String,
    pub ban_reason: Option<String>,
    pub ban_until: Option<i64>,
    pub bucket_deleted_at: Option<i64>,
}

const FACTS_SQL: &str = "select d.*, b.block_id as bucket_block, b.deleted_at as bucket_deleted_at from drives d left join buckets b on b.name = d.bucket where d.id = ? and d.deleted_at is null";

/// The block that holds the drive: its bucket's, else the one its record names.
fn block_of(r: Row<'_>) -> i64 {
    r.opt_i64("bucket_block")
        .unwrap_or_else(|| r.i64("block_id"))
}

fn facts_of(r: Row<'_>, block: &Signed<Block>) -> DriveFacts {
    DriveFacts {
        id: r.str("id"),
        bucket: r.str("bucket"),
        block_id: block.id,
        endpoint: block.endpoint.clone(),
        status: r.str("status"),
        ban_reason: r.opt_str("ban_reason"),
        ban_until: r.opt_i64("ban_until"),
        bucket_deleted_at: r.opt_i64("bucket_deleted_at"),
    }
}

async fn facts(ctl: &Ctl, drive: &str) -> anyhow::Result<DriveFacts> {
    let rows = ctl.client.query(FACTS_SQL, args![drive]).await?;
    let r = rows
        .first()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no drive {drive}")))?;
    // the requests that carry our signature go to the endpoint of a block of ours
    let block = ctl.block_by_id(block_of(r)).await?;
    Ok(facts_of(r, &block))
}

/// An S3 client of the drive's bucket with an operator's credential (`perms`), issued now.
fn s3(ctl: &Ctl, f: &DriveFacts, perms: Perms) -> anyhow::Result<S3Client> {
    let master = ctl.token_master()?;
    let block = u32::try_from(f.block_id).unwrap_or(0);
    let c = ctl.issue_creds(&master, block, &f.bucket, &f.id, perms, Some(operator()));
    Ok(S3Client::new(&f.endpoint, &f.bucket, &c))
}

/// What [`take_page`] did with a page of a listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// All of it fit and the cap is not reached: the next page may be read.
    Room,
    /// All of it fit and the cap is reached exactly.
    Full,
    /// Keys of the page were left out: the cap is passed.
    Cut,
}

/// Adds the keys of one `page` to `keys`, up to `max` in all (REVIEW28 C6-10).
pub fn take_page(keys: &mut Vec<String>, page: Vec<String>, max: usize) -> Taken {
    let room = max.saturating_sub(keys.len());
    let cut = page.len() > room;
    keys.extend(page.into_iter().take(room));
    if cut {
        Taken::Cut
    } else if keys.len() >= max {
        Taken::Full
    } else {
        Taken::Room
    }
}

/// The keys under `prefix` in the client's bucket, at most `max`, and whether that is all of
/// them (`false`: the listing stopped at the cap, more keys are there).
async fn list_prefix(
    http: &reqwest::Client,
    client: &S3Client,
    prefix: &str,
    max: usize,
) -> anyhow::Result<(Vec<String>, bool)> {
    let mut keys = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let r = client.list_v2(now(), prefix, None, 1000, token.as_deref(), None);
        let (status, _, body) = testing::send(http, r).await?;
        anyhow::ensure!(status == 200, "listing {prefix}: HTTP {status}");
        let l = parse_list_v2(&String::from_utf8_lossy(&body));
        token = l.next_token.filter(|_| l.is_truncated);
        let taken = take_page(
            &mut keys,
            l.contents.into_iter().map(|o| o.key).collect(),
            max,
        );
        match (&token, taken) {
            (None, taken) => return Ok((keys, taken != Taken::Cut)),
            (Some(_), Taken::Room) => {}
            (Some(_), _) => return Ok((keys, false)),
        }
    }
}

/// The share manifests whose links a ban blocks, from the listing of the drive's shares folder. A
/// listing that failed stops the ban unless `without` (`--without-share-blocks`) was asked for:
/// a ban that read "no manifests" from an error left every share the token server serves open for
/// the whole grace, and could not be repeated (REVIEW28 C6-9). The second value is false when the
/// listing stopped at [`MANIFESTS_MAX`].
pub fn share_blocks(
    drive: &str,
    listed: anyhow::Result<(Vec<String>, bool)>,
    without: bool,
) -> anyhow::Result<(Vec<String>, bool)> {
    match listed {
        _ if without => Ok((Vec::new(), true)),
        Ok((keys, complete)) => Ok((manifests_in(&keys), complete)),
        Err(e) => {
            let why = format!(
                "the share manifests of drive {drive} could not be listed ({e:#}): nothing was changed; run it again, or --without-share-blocks to ban without blocking them"
            );
            Err(out::err(out::FAILED, why))
        }
    }
}

/// The end of a grace of `hours` that the operator confirmed at `confirmed_at` (the control
/// database's clock, EDGE2-1: the nodes and the Workers judge the end by theirs, and a computer a day
/// behind ended the customer's hours a day early): the customer has the hours the app promised from
/// the moment the ban is written, not from when the plan was shown (REVIEW28 C6-9).
pub fn grace_end(confirmed_at: UnixSecs<DbClock>, hours: i64) -> i64 {
    confirmed_at
        .get()
        .saturating_add(hours.saturating_mul(3600))
}

/// `blocks` split in the part that goes into the ban's own transaction (at most `tx_max`) and
/// the batches of the same size that follow it.
pub fn block_batches<T: Clone>(blocks: &[T], tx_max: usize) -> (Vec<T>, Vec<Vec<T>>) {
    let tx_max = tx_max.max(1);
    let first = blocks.len().min(tx_max);
    let rest = blocks[first..].chunks(tx_max).map(<[T]>::to_vec).collect();
    (blocks[..first].to_vec(), rest)
}

async fn count(ctl: &Ctl, sql: &str, bucket: &str) -> anyhow::Result<i64> {
    let rows = ctl.client.query(sql, args![bucket]).await?;
    Ok(rows.first().map(|r| r.i64("n")).unwrap_or(0))
}

fn http() -> reqwest::Client {
    azinit::util::http::build_client(Duration::from_secs(60))
}

fn when(t: i64) -> String {
    azlin_proto::time::rfc3339(t)
}

/// What `ban` takes from outside the control database: the clock, and the drive's share manifests
/// where the caller has them (the listing at the drive's node is the network's). The tests give
/// their own, so that `ban`'s use of them - the grace counted from the confirmation, the batches
/// that follow the ban's own transaction - is run, not assumed from the helpers (REVIEW28-delta
/// MONEY-APPS-20).
pub(crate) struct Outside<'a> {
    /// The seconds now on the control database's clock, read once for the plan and once after the
    /// confirmation; none: `ban` asks the database (EDGE2-1: the ban's rows are dated by it, never by
    /// this computer's clock, which is only compared with it).
    pub now: Option<&'a (dyn Fn() -> i64 + Send + Sync)>,
    /// The keys listed under the shares folder and whether that is all of them; none: `ban`
    /// lists them at the node.
    pub listed: Option<anyhow::Result<(Vec<String>, bool)>>,
}

/// `drives ban <drive> --reason .. --grace <hours> [--without-share-blocks]`. The grace counts
/// from the confirmation. The drive's share manifests are listed first; a listing that fails stops
/// the ban unless `without_share_blocks` says to ban without blocking them (REVIEW28 C6-9). A ban
/// whose share manifests are not all blocked stands and the run is done in part
/// ([`Action::degraded`]: the document says so and the run exits 1, REVIEW28-delta MONEY-APPS-18).
pub async fn ban(
    ctl: &Ctl,
    drive: &str,
    reason: &str,
    grace_hours: i64,
    without_share_blocks: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let outside = Outside {
        now: None,
        listed: None,
    };
    ban_with(
        ctl,
        drive,
        reason,
        grace_hours,
        without_share_blocks,
        yes,
        dry_run,
        outside,
    )
    .await
}

/// [`ban`] with its clock and its listing given.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ban_with(
    ctl: &Ctl,
    drive: &str,
    reason: &str,
    grace_hours: i64,
    without_share_blocks: bool,
    yes: bool,
    dry_run: bool,
    outside: Outside<'_>,
) -> anyhow::Result<Action> {
    let Outside {
        now: clock,
        listed: given,
    } = outside;
    let reason = tban::reason_ok(reason).map_err(|e| out::err(out::USAGE, e))?;
    let hours = grace_ok(grace_hours).map_err(|e| out::err(out::USAGE, e))?;
    let f = facts(ctl, drive).await?;
    if let Some(until) = f.ban_until {
        let why = format!(
            "drive {drive} is banned already (until {}): `azctl drives unban {drive}` first",
            when(until)
        );
        return Err(out::err(out::REFUSED, why));
    }
    // the control database's second, for the plan and again after the confirmation (a test gives
    // its own): the ban is dated by it, and this computer's clock is only compared with it
    let seconds = || async {
        match clock {
            Some(f) => anyhow::Ok(UnixSecs::<DbClock>::new(f())),
            None => ctl.db_now().await,
        }
    };
    let planned_at = seconds().await?;
    let skew = match clock {
        Some(_) => None,
        None => super::control::clock_note(planned_at, UnixSecs::new(now())),
    };
    // the end the plan shows; the one written counts from the confirmation
    let until = grace_end(planned_at, hours);
    // the share manifests, listed before the ban cuts every credential (this one too)
    let listed = match given {
        Some(listed) => listed,
        None if without_share_blocks => Ok((Vec::new(), true)),
        None => match s3(ctl, &f, Perms::Ro) {
            Ok(client) => list_prefix(&http(), &client, share::SHARES_PREFIX, MANIFESTS_MAX).await,
            Err(e) => Err(e),
        },
    };
    let (manifests, complete) = share_blocks(drive, listed, without_share_blocks)?;
    let open_links =
        "select count(*) as n from public_links where bucket = ? and revoked_at is null";
    let links = count(ctl, open_links, &f.bucket).await?;
    let open_keys = "select count(*) as n from access_keys where bucket = ? and revoked_at is null";
    let keys = count(ctl, open_keys, &f.bucket).await?;
    let summary = format!(
        "Ban drive {drive}: it reads for {hours} h from the confirmation, until about {}, then locks",
        when(until)
    );
    let mut a = Action::destructive(
        "drives ban",
        dry_run,
        summary,
        Targets::one(Target::own(
            TargetKind::Drive,
            format!(
                "drive {drive}: banned - {links} public link(s) and {keys} long-lived key(s) revoked, reads for {hours} h, then locked"
            ),
        )),
    );
    a.steps.push(format!(
        "share links stop at once: {links} public link(s) revoked, {} share manifest(s) blocked for every node",
        manifests.len()
    ));
    a.steps.push(format!(
        "presigned links stop at once: every credential of the drive issued up to {} s past now (the database's clock) is cut off (a signed revocations row); {keys} long-lived key(s) revoked",
        azlin_proto::creds::REVOCATION_LEAD_SECS.to_i64()
    ));
    a.steps.push(format!(
        "writes are refused: the drive's credentials are read-only, an hour at most, until {}; new members, keys and restores answer 403 drive_banned",
        when(until)
    ));
    a.steps.push(format!(
        "the app shows: \"due to {reason}, your account has been banned, but you have {hours} hours to migrate your stuff\""
    ));
    a.steps.push(format!(
        "at {}: no credentials at all; the bucket is marked deleted and purged 30 days later (the cancelled drives' rule, D48); `drives unban` brings it back before then",
        when(until)
    ));
    if without_share_blocks {
        a.warnings.push(
            "--without-share-blocks: the share manifests are not blocked; presigned shares stop with the credentials anyway, a share served by the token server would stay".into(),
        );
    }
    if !complete {
        a.warnings.push(format!(
            "the listing stopped at {MANIFESTS_MAX} share manifests: the others are not blocked"
        ));
    }
    a.warnings.extend(skew);
    a.details = json!({
        "drive": drive,
        "bucket": f.bucket,
        "reason": reason,
        "grace_hours": hours,
        "ban_until": when(until),
        "public_links": links,
        "long_lived_keys": keys,
        "share_manifests": manifests.len(),
    });
    if dry_run {
        return Ok(a);
    }
    // the plan's warnings are not shown to a run without --dry-run: the question says them
    let caveat = if without_share_blocks {
        "; its share manifests are NOT blocked".to_string()
    } else if !complete {
        format!("; only the first {MANIFESTS_MAX} share manifests are blocked")
    } else {
        String::new()
    };
    let question = format!("ban drive {drive} ({hours} h to migrate{caveat})?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let master = ctl.token_master()?;
    let by = operator();
    let t = seconds().await?;
    let until = grace_end(t, hours);
    // the share manifests' link blocks go in the ban's own transaction (ARCH27 K3-2): no ban
    // without them, and none of them without the ban
    let blocked = format!("{}{reason}", tban::LINK_BLOCK_PREFIX);
    let blocks: Vec<azlin_proto::hrana::Stmt> = manifests
        .iter()
        .map(|m| {
            let l = azlin_proto::control::LinkBlock {
                id: 0,
                bucket: f.bucket.clone(),
                link_id: None,
                object_key: Some(m.clone()),
                reason: blocked.clone(),
                report_id: None,
                created_at: t.get(),
                lifted_at: None,
            };
            azlin_proto::rowsig::link_block_insert(&master, &l)
        })
        .collect();
    let (in_the_ban, later) = block_batches(&blocks, BAN_TX_BLOCKS);
    let keys = ctl.signer().await?;
    tban::ban_drive(
        &ctl.client,
        keys.signer(),
        drive,
        &f.bucket,
        &reason,
        until,
        &by,
        t,
        &in_the_ban,
    )
    .await?;
    ctl.log_done("ctl", "drives-ban", Some(drive)).await;
    // the blocks beyond the transaction's size, in batches: the ban stands whatever happens to them
    let mut pending = later.iter().map(Vec::len).sum::<usize>();
    for batch in &later {
        if let Err(e) = ctl.client.transaction(batch).await {
            a.warnings.push(format!(
                "the ban stands, but {pending} share manifest(s) are not blocked yet ({e}): `azctl drives delete-objects {drive} --share <link>` blocks a reported share's objects"
            ));
            break;
        }
        pending -= batch.len();
    }
    a.finish(json!({
        "ban_until": when(until),
        "share_manifests_blocked": manifests.len() - pending,
        "share_manifests_pending": pending,
    }));
    // the ban stands whole, its share blocks do not: done in part, so that `drives ban && ...`
    // stops and the document says it (MONEY-APPS-18)
    Ok(if pending > 0 { a.degraded() } else { a })
}

/// `drives unban <drive>`.
pub async fn unban(ctl: &Ctl, drive: &str, yes: bool, dry_run: bool) -> anyhow::Result<Action> {
    let f = facts(ctl, drive).await?;
    let Some(until) = f.ban_until else {
        return Err(out::err(
            out::REFUSED,
            format!("drive {drive} is not banned"),
        ));
    };
    let restored = f.bucket_deleted_at == Some(until);
    let mut a = Action::new(
        "drives unban",
        dry_run,
        format!("Lift the ban of drive {drive}"),
    );
    a.steps.push(
        "the ban is cleared: the drive's next refresh gives read-write credentials again".into(),
    );
    a.steps
        .push("the link blocks of its share manifests are lifted (signed)".into());
    if restored {
        a.steps.push(format!(
            "the bucket the end of the grace marked deleted comes back (before the leader purges it, 30 days after {})",
            when(until)
        ));
    }
    a.steps.push(
        "revoked public links and long-lived keys stay revoked: the customer makes new ones".into(),
    );
    if f.bucket_deleted_at.is_some() && !restored {
        a.warnings
            .push("the bucket was marked deleted for another reason: it stays so".into());
    }
    a.details = json!({
        "drive": drive,
        "bucket": f.bucket,
        "ban_reason": f.ban_reason,
        "ban_until": when(until),
        "locked": now() >= until,
        "bucket_restored": restored,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("lift the ban of drive {drive}?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let keys = ctl.signer().await?;
    let by = operator();
    tban::unban_drive(
        &ctl.client,
        keys.signer(),
        drive,
        &f.bucket,
        &by,
        now(),
    )
    .await?;
    ctl.log_done("ctl", "drives-unban", Some(drive)).await;
    a.finish(json!({"unbanned": true, "bucket_restored": restored}));
    Ok(a)
}

/// `drives delete-objects <drive> (--share <link> | --key <key> ...) --reason ..`.
#[allow(clippy::too_many_arguments)]
pub async fn delete_objects(
    ctl: &Ctl,
    drive: &str,
    share_link: Option<&str>,
    keys: &[String],
    reason: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let reason = tban::reason_ok(reason).map_err(|e| out::err(out::USAGE, e))?;
    let f = facts(ctl, drive).await?;
    let http = http();
    let (targets, source) = match (share_link, keys.is_empty()) {
        (Some(link), true) => {
            let l = share_target(link, &f.bucket).map_err(|e| out::err(out::USAGE, e))?;
            let client = s3(ctl, &f, Perms::Ro)?;
            let get = client.get_object(now(), &l.manifest_key, None, vec![]);
            let (status, _, body) = testing::send(&http, get).await?;
            if status == 404 {
                let why = format!(
                    "no manifest {} in the drive: the share was revoked, or the link is another drive's",
                    l.manifest_key
                );
                return Err(out::err(out::NOT_FOUND, why));
            }
            anyhow::ensure!(status == 200, "the share's manifest: HTTP {status}");
            let objects = share::open_manifest(l.key.expose(), &body)
                .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
            let mut found: Vec<String> = objects.into_iter().map(|o| o.key).collect();
            found.push(l.manifest_key.clone());
            let id = l
                .manifest_key
                .trim_start_matches(share::SHARES_PREFIX)
                .trim_end_matches(".azs")
                .to_string();
            (found, format!("share {id}"))
        }
        (None, false) => {
            let given = keys_ok(keys).map_err(|e| out::err(out::USAGE, e))?;
            (given, "the keys given".to_string())
        }
        (Some(_), false) => {
            return Err(out::err(out::USAGE, "--share or --key, not both"));
        }
        (None, true) => {
            let why = "--share <the reported link> or --key <object key> ...";
            return Err(out::err(out::USAGE, why));
        }
    };
    let n = targets.len();
    let summary = format!("Delete {n} object(s) of drive {drive} ({source})");
    let mut a = Action::destructive(
        "drives delete-objects",
        dry_run,
        summary,
        Targets::one(Target::own(
            TargetKind::Drive,
            format!("{n} object(s) of drive {drive} ({source}), hidden at once and purged after the retention"),
        )),
    );
    a.steps.push(
        "delete them with an operator's credential: hidden at once, purged after the bucket's retention (D48: no API purges early)".into(),
    );
    a.steps.push(
        "block each for every node (signed link blocks), so a restore cannot bring them back"
            .into(),
    );
    a.steps.push(format!(
        "the drive's log: {n} object(s), the reason, the operator {}",
        operator()
    ));
    let shown: Vec<&String> = targets.iter().take(50).collect();
    a.details = json!({
        "drive": drive,
        "bucket": f.bucket,
        "source": source,
        "count": n,
        "keys": shown,
        "reason": reason,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("delete {n} object(s) of drive {drive}?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let client = s3(ctl, &f, Perms::Rw)?;
    let mut failed = 0;
    for chunk in targets.chunks(MAX_KEYS) {
        let (status, _, body) = testing::send(&http, client.delete_objects(now(), chunk)).await?;
        anyhow::ensure!(status == 200, "deleting: HTTP {status}");
        failed += xml_all(&String::from_utf8_lossy(&body), "Error").len();
    }
    let blocked = format!("{REMOVED_PREFIX}{reason}");
    for k in &targets {
        ctl.link_block_add(&f.bucket, None, Some(k.clone()), &blocked, None)
            .await?;
    }
    let detail = format!("{n} object(s) ({source}): {reason}");
    let who = operator();
    let log = azlin_proto::private::stmts::lockdown_log(
        drive,
        now(),
        "objects_deleted",
        &who,
        Some(&detail),
    );
    ctl.client.execute_many(&[log]).await?;
    let line = format!("{drive} {n}");
    ctl.log_done("ctl", "drives-delete-objects", Some(&line))
        .await;
    if failed > 0 {
        a.warnings.push(format!(
            "{failed} key(s) the nodes did not delete: `azctl incident drive {drive}` and the node logs"
        ));
    }
    a.finish(json!({"deleted": n - failed, "failed": failed, "blocked": n}));
    Ok(a)
}

#[cfg(test)]
#[path = "drives_tests.rs"]
mod tests;

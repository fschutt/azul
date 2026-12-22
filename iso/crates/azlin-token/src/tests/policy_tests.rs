//! The account policy test (V7, srv-account-never-deleted): quota overage, an expired plan, a
//! failed payment, a smaller plan, inactivity and an abuse flag never delete an active drive's
//! data. Unpaid ends read-only with numbered notices and a log entry; the only paths to a deletion
//! are its owner's signed closing, an operator's ban and a pool drive nobody took, and a new one fails the last test here.

use azlin_proto::creds::{self, Perms};
use serde_json::{json, Value as J};

use crate::ban::Ban;
use crate::drives::pending_tests::{body_of, call, logged_actions, rows_of, writes, T};
use crate::policy::{self, GRACE_SECS};
use crate::tests::{ready, scripted_sent};

const DAY: i64 = 86_400;

fn kinds(n: &[policy::Notice]) -> Vec<(u32, &'static str)> {
    n.iter().map(|x| (x.n, x.kind)).collect()
}

/// An expired plan and a failed payment are the same path: the period is not extended. Its
/// steps come as numbered notices; read-only comes only after the grace, and nothing after it
/// but a payment.
#[test]
fn an_unpaid_drive_meets_numbered_notices_then_read_only_and_never_a_deletion() {
    let p = T;
    let at = |now: i64| kinds(&policy::notices("active", Some(p), None, now));
    assert!(at(p - 8 * DAY).is_empty(), "nothing to say yet");
    assert_eq!(at(p - 3 * DAY), vec![(1, "period_ends_soon")]);
    assert_eq!(
        at(p + DAY),
        vec![(1, "period_ends_soon"), (2, "period_ended")]
    );
    let ended = policy::notices("active", Some(p), None, p + DAY);
    assert_eq!(
        ended[1].next,
        Some(("read_only", p + GRACE_SECS.to_i64())),
        "it says when"
    );
    assert!(!policy::read_only_due(
        "active",
        Some(p),
        p + GRACE_SECS.to_i64()
    ));
    assert!(policy::read_only_due(
        "active",
        Some(p),
        p + GRACE_SECS.to_i64() + 1
    ));
    let late = policy::notices("read_only", Some(p), None, p + 400 * DAY);
    assert_eq!(
        kinds(&late),
        vec![
            (1, "period_ends_soon"),
            (2, "period_ended"),
            (3, "read_only")
        ]
    );
    assert_eq!(
        late[2].next,
        Some((
            "archived",
            p + GRACE_SECS.to_i64() + azlin_contract::READ_ONLY_SECS
        )),
        "read-only waits for a payment, then the drive is locked and moved, never deleted"
    );
    let locked = policy::locked_notices(p + GRACE_SECS.to_i64() + azlin_contract::READ_ONLY_SECS);
    assert_eq!(kinds(&locked), vec![(4, "archived")]);
    assert_eq!(
        locked[0].next, None,
        "nothing comes on its own: no deletion"
    );
    // a paid drive says nothing; a drive already read-only is not turned again
    assert!(at(p - 30 * DAY).is_empty());
    assert!(!policy::read_only_due("read_only", Some(p), p + 400 * DAY));
    assert!(!policy::read_only_due("pool", Some(p), p + 400 * DAY));
}

/// A ban is an operator's decision with a reason and a grace: read-only, then locked, and the
/// purge 30 days after that is the next step the notice names, so the customer sees it coming.
#[test]
fn a_ban_names_its_steps_and_the_purge_it_leads_to() {
    let ban = Ban {
        reason: "reported".into(),
        until: T + DAY,
    };
    let during = policy::notices("active", Some(T + 30 * DAY), Some(&ban), T);
    assert_eq!(kinds(&during), vec![(1, "banned")]);
    let after = policy::notices("active", Some(T + 30 * DAY), Some(&ban), T + 2 * DAY);
    assert_eq!(kinds(&after), vec![(1, "banned"), (2, "ban_locked")]);
    assert_eq!(
        after[1].next,
        Some(("purged", T + DAY + policy::BAN_PURGE_SECS.to_i64()))
    );
}

/// The drive of `rows_of` with its period ended `ago` seconds before [`T`].
fn unpaid(ago: i64) -> Vec<(&'static str, Vec<crate::tests::Row>)> {
    let mut a = rows_of("owner", false, "active");
    for (needle, found) in a.iter_mut() {
        if *needle == "from drives d" {
            for (col, v) in found[0].iter_mut() {
                if *col == "period_until" {
                    *v = json!(T - ago);
                }
            }
        }
    }
    a
}

fn perms_of(credentials: &J) -> Perms {
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let akid = credentials["access_key_id"].as_str().unwrap_or("");
    let token = credentials["session_token"].as_str().unwrap_or("");
    let (block, word, _) = creds::parse_access_key_id(akid).expect("an access key id");
    let secret = creds::derive_block_secret(master.key.expose(), block, word);
    creds::verify(&secret, akid, token, T)
        .expect("credentials a node takes")
        .perms
}

/// Past the grace a refresh turns the drive read-only: the bucket's row read-only (never marked
/// deleted), read-only credentials, the step in the drive's log, the notices numbered.
#[test]
fn a_refresh_past_the_grace_makes_the_drive_read_only_logs_it_and_deletes_nothing() {
    let (svc, _, sent) = scripted_sent(unpaid(GRACE_SECS.to_i64() + DAY));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["read_only"], true, "{body}");
    assert_eq!(perms_of(&body["credentials"]), Perms::Ro, "reads only");
    let n: Vec<(i64, String)> = body["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["n"].as_i64().unwrap(),
                x["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(n.last(), Some(&(3, "read_only".to_string())), "{body}");
    // the drive's row, MAC'd and written over the version the refresh read (WO-1)
    let marked = crate::drives::pending_tests::steps(&sent);
    assert_eq!(
        marked.iter().map(|m| m.status.as_str()).collect::<Vec<_>>(),
        vec!["read_only"],
        "{marked:?}"
    );
    assert!(
        logged_actions(&sent).iter().any(|a| a == "read_only"),
        "the drive's log"
    );
    let sent = sent.lock().unwrap().clone();
    let bucket = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("update buckets set"))
        })
        .expect("the bucket turns read-only");
    // update_bucket's arguments: block, quota, read_only, canary, retention, lockdown, deleted_at
    assert_eq!(bucket["args"][2]["value"], "1", "read-only: {bucket}");
    assert_eq!(
        bucket["args"][6]["type"], "null",
        "never marked deleted: {bucket}"
    );
    assert!(
        sent.iter().all(|s| {
            let q = s["sql"].as_str().unwrap_or("");
            !q.starts_with("delete from drives ") && !q.starts_with("delete from buckets ")
        }),
        "nothing deleted"
    );
}

/// Within the grace the drive stays writable: the notices say what comes and when.
#[test]
fn within_the_grace_the_drive_stays_writable_and_is_told_when_it_turns_read_only() {
    let (svc, seen, sent) = scripted_sent(unpaid(DAY));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(perms_of(&body["credentials"]), Perms::Rw);
    let ended = &body["notices"][1];
    assert_eq!(ended["kind"], "period_ended", "{body}");
    assert_eq!(
        ended["next"]["at"],
        azlin_proto::time::rfc3339(T - DAY + GRACE_SECS.to_i64()),
        "{body}"
    );
    // no step of the drive's row (it is MAC'd now, and its step carries the status as an argument:
    // the SQL no longer names `'read_only'`), and no write that names it
    assert!(crate::drives::pending_tests::steps(&sent).is_empty());
    assert!(writes(&seen).iter().all(|w| !w.contains("'read_only'")));
}

/// Inactivity forgets an idle device's token family, never the drive: the tick's retention
/// touches no drive, bucket or member row.
#[test]
fn inactivity_forgets_devices_never_drives() {
    let stmts = crate::retention(T);
    let idle = stmts
        .iter()
        .any(|s| s.sql.starts_with("delete from drive_tokens ") && s.sql.contains("last_used_at"));
    assert!(idle, "idle families are forgotten");
    // what the tick's retention may forget: each table on the list by name, so a statement on
    // another (`drive_archives`, the only record of which offline disk holds a locked drive's
    // files; `device_keys`, the owner's proof for a restore) fails here until it is shown to be
    // forgettable (TESTREVIEW27 policy_tests.rs:189)
    const FORGETTABLE: &[&str] = &[
        "revocations",
        "client_error_rollups",
        "pages",
        "drive_tokens",
        "access_keys",
        "restore_requests",
        // the latch of an ended restore, forgotten 30 days after it was written (ARCH31-4R, ARCH29 9.11.5)
        "restore_outcomes",
        "tax_evidence",
        "provider_objects",
        "payment_events",
        "checkouts",
        "refund_requests",
        "idempotent_answers",
        "quota_usage",
        "bucket_fill",
        "capacity_refusals",
    ];
    const NEVER: &[&str] = &[
        "drives",
        "buckets",
        "drive_members",
        "recovery_keys",
        "drive_archives",
        "device_keys",
    ];
    for s in &stmts {
        let q = s.sql.to_ascii_lowercase();
        let table = q
            .strip_prefix("delete from ")
            .or_else(|| q.strip_prefix("update "))
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_else(|| {
                panic!(
                    "a retention statement that neither deletes nor updates: {}",
                    s.sql
                )
            });
        assert!(
            !NEVER.contains(&table),
            "retention touches {table}: {}",
            s.sql
        );
        assert!(
            FORGETTABLE.contains(&table),
            "retention touches {table}, which is not on the list of what may be forgotten: {}",
            s.sql
        );
    }
}

/// Every place in the token server that can mark data deleted, lower a quota, turn a drive
/// read-only or lock it. Today: its owner's signed closing, an operator's ban at the end of its grace, a pool drive nobody
/// took, the unpaid refresh above, the lock of a drive unpaid past its read-only time (its files
/// moved to offline storage, never deleted), and a share's cap taken from the grantee's quota.
/// A new one fails here until it is shown to keep V7 and listed.
#[test]
fn no_policy_path_deletes_an_active_drive_s_data() {
    // every source file of the crate, listed as the test runs (a new module was missed by the
    // hand-kept list: idempotent.rs and limits.rs; TESTREVIEW27 policy_tests.rs:214), its test
    // items left out by the lexer
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if p.is_dir() {
                if rel != "tests" {
                    walk(&p, root, out);
                }
            } else if rel.ends_with(".rs") && !rel.ends_with("_tests.rs") {
                // the lexer blanks its comments and every `#[cfg(test)]` item wherever it stands
                // (TR27-R4: a cut at the first test module hid whatever the file said after it)
                let text = std::fs::read_to_string(&p).unwrap();
                out.push((rel, azlin_proto::pins::source::code(&text)));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    walk(&root, &root, &mut sources);
    for must in [
        "drives.rs",
        "ban.rs",
        "idempotent.rs",
        "limits.rs",
        "providers/routes.rs",
    ] {
        assert!(
            sources.iter().any(|(f, _)| f == must),
            "{must} was not scanned: {:?}",
            sources.iter().map(|(f, _)| f).collect::<Vec<_>>()
        );
    }
    // what marks data deleted, purges it, lowers a quota, takes writes away or locks a drive
    const SIGNS: &[&str] = &[
        // a deletion mark however it is set: a time, a parameter, a variable
        "deleted_at = ",
        "delete from drives ",
        "delete from buckets ",
        "status = 'deleted'",
        "status = 'retired'",
        "BucketPurge",
        "quota_bytes = ",
        "status = 'read_only'",
        "set status = 'archived'",
        // the same steps made on the drive's MAC'd row (WO-1: `DriveRow::step`)
        "status = \"read_only\"",
        "status = \"retired\"",
        "status = ARCHIVED",
        ".lock_archived()",
        // a read-only hold on the bucket row (K1-1: each writer its own reason)
        "holds.hold(",
        "holds.set(",
        // the bucket-row flips the nodes enforce: a read-only reason, a ban
        "set_read_only(Some(",
        "ban_until = Some(",
    ];
    // (file, what the line says): each one checked by a test of its own
    const KNOWN: &[(&str, &str)] = &[
        // an operator's ban, MAC'd by a token master, at the end of its grace (ban_tests)
        ("ban.rs", "b.deleted_at = Some(ban.until)"),
        // the ban itself on the bucket row: writes and links refused, reads through the grace
        // (ban_tests)
        ("ban.rs", "b.ban_until = Some(until)"),
        // the unban takes the deletion mark away again (ban_tests)
        ("ban.rs", "b.deleted_at = None"),
        // the owner's own word, signed with the drive's recovery key and 14 days old: the bucket held for it, then marked
        // deleted, then the drive's row retired (close_tests)
        ("close.rs", "holds.set(ReadOnlyWhy::Closing, on)"),
        ("close.rs", "b.deleted_at = Some(since)"),
        ("close.rs", "f.status = \"retired\".into()"),
        // a pool drive nobody took: it never held data (pool.rs's own tests); its row MAC'd as
        // retired (a compare-and-set on the version read), then marked deleted with it
        ("pool.rs", "status = \"retired\".into()"),
        ("pool.rs", "\"update drives set deleted_at = ? where id = ?\""),
        ("pool.rs", "b.deleted_at = Some(at)"),
        // unpaid past the grace: read-only, never deleted (the tests above); the drive's row MAC'd
        // as read-only, a compare-and-set on the version read (a refresh's, the tick's)
        ("drives.rs", "status = \"read_only\".into()"),
        // an order that the operator ended for its customer: a drive without paid time left, nothing deleted (ending_tests)
        ("ending.rs", "f.status = \"read_only\".into()"),
        // the tick that turns those drives read-only on the server, and their bucket with them,
        // whether or not a device refreshes; guarded by the period, nothing deleted (M22,
        // unpaid_tests)
        (
            "drives.rs",
            "(d.status = 'active' and d.period_until < ?) or (d.status = 'read_only' and b.read_only = 0)",
        ),
        // unpaid past the read-only time: locked, guarded by its period, its bucket locked for
        // everyone but the operator who moves its files to offline storage; nothing deleted, its
        // owner who proves it and pays gets it back (expiry_tests, archive_tests)
        ("archive.rs", "status = ARCHIVED.into()"),
        ("archive.rs", "holds.hold(azlin_proto::control::ReadOnlyWhy::Archived)"),
        // the unpaid period's own hold on the bucket, with the drive's step or while the drive is
        // still unpaid as the transaction finds it (unpaid_tests, policy_tests, pending_tests)
        ("drives.rs", "holds.hold(ReadOnlyWhy::Unpaid)"),
        // a drive whose record does not verify holds its bucket unpaid: nothing of the row is
        // believed, and the row itself is left as it is (WO-1, entitlement_tests)
        ("drives/entitlement.rs", "holds.hold(ReadOnlyWhy::Unpaid)"),
        // a pending recovery lockdown's freeze, lifted when it ends (pending_tests)
        ("drives.rs", "holds.hold(ReadOnlyWhy::LockdownPending)"),
        // the dev switch that simulates an unpaid period, on dev servers only
        ("drives.rs", "holds.set(ReadOnlyWhy::Unpaid, on)"),
        // the drive's own tier change on a redeem: a bigger tier at once, a smaller one only at
        // the period end and when the stored bytes fit, the bucket taking the tier's quota
        // (tier_change_tests)
        // (the drive's row MAC'd with the new tier and its quota, over the version read)
        ("blind.rs", "f.quota_bytes = drives::entitlement::quota(quota_new)"),
        ("blind.rs", "b.quota_bytes = azlin_proto::units::ByteSize::from_i64(q)"),
        // a share the grantee accepted takes its cap from the grantee's own quota, and gives it
        // back when it ends: the grantee's choice, never a deletion (share_tests)
        ("shares.rs", "b.quota_bytes = azlin_proto::units::ByteSize::from_i64(left)"),
    ];
    let mut found: Vec<(String, String)> = Vec::new();
    for (file, text) in &sources {
        for line in text.lines() {
            if SIGNS.iter().any(|s| line.contains(s)) {
                found.push((file.to_string(), line.trim().to_string()));
            }
        }
    }
    let unknown: Vec<&(String, String)> = found
        .iter()
        .filter(|(f, l)| !KNOWN.iter().any(|(kf, kl)| f == kf && l.contains(kl)))
        .collect();
    assert!(
        unknown.is_empty(),
        "a new path that can delete data or take writes away: {unknown:#?}"
    );
    for (kf, kl) in KNOWN {
        assert!(
            found.iter().any(|(f, l)| f == kf && l.contains(kl)),
            "{kf}: {kl} is gone; update this list"
        );
    }
}

/// Whitespace as one space: a document's hard-wrapped lines read as one text.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The owner's promise for an unpaid drive is worded from the contract's constants: 14 days of
/// grace, then 90 days read-only, locked on day 104 and its files moved to one offline copy;
/// paying restores them. Every document that states the promise carries these exact words, and
/// every hand-written timeline its numbers, so a changed constant fails here until the texts say
/// it too. None says the lock comes after "3 months".
#[test]
fn every_text_of_the_unpaid_timeline_says_the_contract_s_days() {
    let grace = azlin_contract::WRITABLE_GRACE_SECS / DAY;
    let read_only = azlin_contract::READ_ONLY_SECS / DAY;
    let lock = azlin_contract::LOCK_AFTER_SECS / DAY;
    assert_eq!(grace + read_only, lock);
    let days = azlin_contract::UNPAID_DAYS;
    assert_eq!(
        (days.grace, days.read_only, days.lock),
        (grace, read_only, lock)
    );
    // TESTREVIEW27 policy_tests.rs:362: the days are the owner's decision, pinned here (the
    // template of the contract's own words is the contract's, not restated)
    assert_eq!(
        (grace, read_only, lock),
        (14, 90, 104),
        "the owner's unpaid timeline"
    );
    let promise = policy::unpaid_promise();
    for part in ["14 days", "90", "day 104"] {
        assert!(promise.contains(part), "{part}: {promise}");
    }
    let integration = flat(include_str!("../../../../docs/AZDRIVE-INTEGRATION.md"));
    let runbooks = flat(include_str!("../../../../docs/RUNBOOKS.md"));
    let commands = flat(include_str!("../../../../docs/COMMANDS.md"));
    let json_doc = flat(include_str!("../../../../docs/AZCTL-JSON.md"));
    let status = flat(include_str!("../../../../STATUS.md"));
    // the promise, in its words
    for (name, text) in [
        ("AZDRIVE-INTEGRATION.md", &integration),
        ("RUNBOOKS.md", &runbooks),
    ] {
        assert!(text.contains(&promise), "{name} does not state: {promise}");
    }
    // the timeline written by hand: its numbers
    let by_hand = [
        (
            "AZDRIVE-INTEGRATION.md",
            &integration,
            format!(
                "keeps writing {grace} days after `period_until`, is read-only for {read_only} \
                 days after that (day {lock})"
            ),
        ),
        (
            "AZDRIVE-INTEGRATION.md",
            &integration,
            format!("within the {grace} days of read-only grace"),
        ),
        (
            "RUNBOOKS.md",
            &runbooks,
            format!(
                "{grace} days writable after its period, then {read_only} days read-only, locked \
                 on day {lock}"
            ),
        ),
        (
            "COMMANDS.md",
            &commands,
            format!(
                "writable {grace} days after its period, read-only for {read_only} days, locked \
                 on day {lock}"
            ),
        ),
        (
            "AZCTL-JSON.md",
            &json_doc,
            format!(
                "read-only {grace} days after `period_until`, locked {read_only} days after that \
                 (day {lock}"
            ),
        ),
        (
            "STATUS.md",
            &status,
            format!("writable {grace} days, read-only {read_only} days, then locked (day {lock})"),
        ),
    ];
    for (name, text, want) in by_hand {
        assert!(text.contains(&want), "{name} does not say: {want}");
    }
    for (name, text) in [
        ("AZDRIVE-INTEGRATION.md", &integration),
        ("RUNBOOKS.md", &runbooks),
        ("COMMANDS.md", &commands),
        ("AZCTL-JSON.md", &json_doc),
        ("STATUS.md", &status),
    ] {
        for wrong in ["Unpaid for 3 months", "unpaid for about three months"] {
            assert!(!text.contains(wrong), "{name} says {wrong:?}");
        }
    }
}

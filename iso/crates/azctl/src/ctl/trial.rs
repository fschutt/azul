//! `azctl trial report` (§7.13, D46): the exit checklist the trial must prove before going live, read
//! from what the fleet recorded (rollout_log, pages, events, lockdown_log, restore_requests).

use azlin_proto::args;
use azlin_proto::time::{rfc3339, ymd};
use serde::Serialize;

use super::control::Ctl;

/// The checklist: each item with its evidence, and whether every one holds.
#[derive(Debug, Clone, Serialize)]
pub struct TrialDoc {
    pub ready: bool,
    pub items: Vec<TrialItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrialItem {
    pub ok: bool,
    pub what: String,
    pub evidence: String,
}

pub fn report_text(d: &TrialDoc) -> String {
    let mut out = String::from("Trial exit checklist (§7.13)\n\n");
    for i in &d.items {
        out.push_str(&format!(
            "[{}] {}\n      {}\n",
            if i.ok { "x" } else { " " },
            i.what,
            i.evidence
        ));
    }
    out.push_str(&format!("\n{}\n", if d.ready { "READY: every item holds; create the 4+2 live blocks (ctl block order --layout 4+2) and move testers with bucket move" } else { "NOT READY: the unchecked items above are what the trial still has to show" }));
    out
}

const DAY: i64 = 86_400;

async fn count(ctl: &Ctl, sql: &str, a: Vec<azlin_proto::hrana::Value>) -> i64 {
    ctl.rows(sql, a)
        .await
        .ok()
        .and_then(|r| {
            r.first()
                .and_then(|x| x.get("n"))
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0)
}

pub async fn report(ctl: &Ctl) -> anyhow::Result<TrialDoc> {
    let t = azinit::util::now();
    let mut items: Vec<TrialItem> = Vec::new();
    let mut item = |ok: bool, what: &str, evidence: String| {
        items.push(TrialItem {
            ok,
            what: what.to_string(),
            evidence,
        });
    };

    // 1. 0 lost writes and 0 wrong bytes by the D49 checks (verify runs and chaos/differential results)
    let verifies = ctl
        .rows(
            "select detail from rollout_log where action = 'verify' order by at desc limit 50",
            vec![],
        )
        .await?;
    let bad_verify = verifies
        .iter()
        .filter(|r| {
            r.get("detail")
                .map(|d| !d.contains(" 0 wrong, 0 unreadable, 0 missing"))
                .unwrap_or(true)
        })
        .count();
    let suites = ctl.rows("select detail, at from rollout_log where action in ('test-chaos', 'test-differential', 'test-e2e') order by at desc limit 50", vec![]).await?;
    let failed_suites = suites
        .iter()
        .filter(|r| {
            r.get("detail")
                .map(|d| d.contains("FAILED"))
                .unwrap_or(false)
        })
        .count();
    item(
        !verifies.is_empty() && bad_verify == 0 && failed_suites == 0,
        "0 lost acknowledged writes and 0 wrong bytes (D49: verify, chaos, differential)",
        format!(
            "{} verify runs ({bad_verify} with findings), {} suite runs ({failed_suites} failed)",
            verifies.len(),
            suites.len()
        ),
    );

    // 2. repair after a real disk pull, time measured
    let repairs = ctl.rows("select e1.at as started, min(e2.at) as finished from node_events e1 join node_events e2 on e2.kind = 'repair_finished' and e2.node_id = e1.node_id and e2.at > e1.at where e1.kind = 'repair_started' group by e1.id order by e1.at desc limit 20", vec![]).await?;
    let disk_pulls = count(
        ctl,
        "select count(*) as n from node_events where kind = 'disk_failed'",
        vec![],
    )
    .await
        + count(
            ctl,
            "select coalesce(sum(count),0) as n from event_rollups where kind = 'disk_failed'",
            vec![],
        )
        .await;
    let durations: Vec<i64> = repairs
        .iter()
        .filter_map(|r| {
            Some(r.get("finished")?.parse::<i64>().ok()? - r.get("started")?.parse::<i64>().ok()?)
        })
        .collect();
    item(
        disk_pulls > 0 && !durations.is_empty(),
        "repair after a real disk pull, time measured and fed into the risk model",
        format!(
            "{disk_pulls} disk failures seen; {} repairs measured, longest {}",
            durations.len(),
            durations
                .iter()
                .max()
                .map(|d| azinit::util::human_secs(*d))
                .unwrap_or_else(|| "-".into())
        ),
    );

    // 3. a full overflow drill on the object-storage provider
    let drills = ctl.rows("select at, detail from rollout_log where action = 'overflow-drill' order by at desc limit 5", vec![]).await?;
    item(
        !drills.is_empty(),
        "a full overflow drill on the object storage (write, read, delete through the overflow block)",
        drills
            .first()
            .map(|d| {
                format!(
                    "last {}: {}",
                    rfc3339(d.get("at").and_then(|a| a.parse().ok()).unwrap_or(0)),
                    d.get("detail").cloned().unwrap_or_default()
                )
            })
            .unwrap_or_else(|| "none recorded (azctl test overflow)".into()),
    );

    // 4. a rolling upgrade
    let rollouts = count(
        ctl,
        "select count(*) as n from rollout_log where action = 'rollout'",
        vec![],
    )
    .await;
    item(
        rollouts > 0,
        "a rolling upgrade (ctl rollout, M7)",
        format!("{rollouts} rollout steps logged"),
    );

    // 5. the restore and lockdown flows
    let restores = count(
        ctl,
        "select count(*) as n from restore_requests where status = 'done'",
        vec![],
    )
    .await;
    let lockdowns = count(ctl, "select count(*) as n from lockdown_log", vec![]).await;
    item(
        restores > 0 && lockdowns > 0,
        "the restore and lockdown flows exercised",
        format!("{restores} restores done, {lockdowns} lockdown events"),
    );

    // 6. 30 days of daily reports without false pages
    let since = t - 30 * DAY;
    let pages = ctl.rows("select kind, message, sent_at, resolved_at from pages where sent_at > ? order by sent_at", args![since]).await?;
    let first_status = count(ctl, "select min(reported_at) as n from node_status", vec![]).await;
    let days = if first_status > 0 {
        (t - first_status) / DAY
    } else {
        0
    };
    item(
        days >= 30 && pages.is_empty(),
        "30 days of daily reports without a false page",
        format!(
            "{days} days of heartbeats; {} page(s) in the last 30 days{}",
            pages.len(),
            pages
                .first()
                .map(|p| format!(
                    " (first: {} at {})",
                    p.get("kind").cloned().unwrap_or_default(),
                    ymd(p.get("sent_at").and_then(|a| a.parse().ok()).unwrap_or(0))
                ))
                .unwrap_or_default()
        ),
    );

    Ok(TrialDoc {
        ready: items.iter().all(|i| i.ok),
        items,
    })
}

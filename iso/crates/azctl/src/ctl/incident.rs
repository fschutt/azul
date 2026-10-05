//! `azctl incident drive <id>` (§18.6, §18.7): what happened to one drive, from the records the fleet
//! keeps. Metadata only: lockdowns and restores, member changes, revocations, token reuse, and the node
//! events that name the drive's bucket. `azctl link block|unblock <link-id>` (§7.8, DSA): block one public
//! link directly, without a report.

use azlin_proto::args;
use azlin_proto::time::rfc3339;

use super::control::Ctl;
use crate::util::now;

fn at(r: &std::collections::BTreeMap<String, String>, col: &str) -> String {
    r.get(col)
        .and_then(|a| a.parse().ok())
        .map(rfc3339)
        .unwrap_or_else(|| "-".into())
}

fn col(r: &std::collections::BTreeMap<String, String>, c: &str) -> String {
    r.get(c).cloned().unwrap_or_default()
}

pub async fn drive_text(ctl: &Ctl, id: &str) -> anyhow::Result<String> {
    let d = ctl
        .rows("select * from drives where id = ?", args![id])
        .await?;
    let Some(d) = d.first() else {
        anyhow::bail!("no drive {id}");
    };
    let bucket = col(d, "bucket");
    let mut out = format!(
        "drive {id}: bucket {bucket}, block {}, tier {}, status {}, created {}\n",
        col(d, "block_id"),
        col(d, "tier"),
        col(d, "status"),
        at(d, "created_at")
    );
    if !col(d, "lockdown_at").is_empty() {
        out.push_str(&format!(
            "  LOCKDOWN since {} by {}{}\n",
            at(d, "lockdown_at"),
            col(d, "lockdown_by"),
            if col(d, "lockdown_pending_until").is_empty() {
                String::new()
            } else {
                format!(", pending until {}", at(d, "lockdown_pending_until"))
            }
        ));
    }

    let log = ctl
        .rows(
            "select at, action, authorized_by, detail from lockdown_log where drive = ? order by at desc limit 50",
            args![id],
        )
        .await?;
    out.push_str(&format!("\nlockdown log ({}):\n", log.len()));
    for r in &log {
        out.push_str(&format!(
            "  {}  {:<20} by {:<10} {}\n",
            at(r, "at"),
            col(r, "action"),
            col(r, "authorized_by"),
            col(r, "detail")
        ));
    }

    let members = ctl
        .rows(
            "select member, role, added_at, removed_at from drive_members where drive = ? order by added_at",
            args![id],
        )
        .await?;
    out.push_str(&format!("\nmembers ({}):\n", members.len()));
    for r in &members {
        let removed = col(r, "removed_at");
        out.push_str(&format!(
            "  {:<16} {:<8} added {}{}\n",
            col(r, "member"),
            col(r, "role"),
            at(r, "added_at"),
            if removed.is_empty() {
                String::new()
            } else {
                format!(", removed {}", at(r, "removed_at"))
            }
        ));
    }

    let revs = ctl
        .rows(
            "select member, not_before, created_at from revocations where drive = ? order by created_at desc limit 20",
            args![id],
        )
        .await?;
    out.push_str(&format!("\nrevocations ({}):\n", revs.len()));
    for r in &revs {
        out.push_str(&format!(
            "  {}  {}\n",
            at(r, "created_at"),
            if col(r, "member").is_empty() {
                "whole drive".to_string()
            } else {
                format!("member {}", col(r, "member"))
            }
        ));
    }

    let reuse = ctl
        .rows(
            "select family, member, revoked_at, revoked_reason from drive_tokens where drive = ? and revoked_at is not null order by revoked_at desc limit 20",
            args![id],
        )
        .await?;
    if !reuse.is_empty() {
        out.push_str(&format!("\nrevoked token families ({}):\n", reuse.len()));
        for r in &reuse {
            out.push_str(&format!(
                "  {}  {:<16} {} ({})\n",
                at(r, "revoked_at"),
                col(r, "member"),
                col(r, "revoked_reason"),
                col(r, "family")
            ));
        }
    }

    let restores = ctl
        .rows(
            "select id, prefix, as_of, requested_at, status, done_at, objects, error from restore_requests where bucket = ? order by requested_at desc limit 20",
            args![bucket.clone()],
        )
        .await
        .unwrap_or_default();
    out.push_str(&format!("\nrestore requests ({}):\n", restores.len()));
    for r in &restores {
        out.push_str(&format!(
            "  {}  as of {}  prefix '{}'  {}{}{}\n",
            at(r, "requested_at"),
            at(r, "as_of"),
            col(r, "prefix"),
            col(r, "status"),
            if col(r, "objects").is_empty() {
                String::new()
            } else {
                format!(" ({} objects)", col(r, "objects"))
            },
            if col(r, "error").is_empty() {
                String::new()
            } else {
                format!(" error: {}", col(r, "error"))
            }
        ));
    }

    let like = format!("%{bucket}%");
    let events = ctl
        .rows(
            "select node_id, at, level, kind, message, count from node_events where message like ? order by at desc limit 50",
            args![like],
        )
        .await?;
    out.push_str(&format!(
        "\nnode events naming the bucket, last 3 days ({}):\n",
        events.len()
    ));
    for r in &events {
        out.push_str(&format!(
            "  {}  n{:<4} {:<5} {:<24} {}{}\n",
            at(r, "at"),
            col(r, "node_id"),
            col(r, "level"),
            col(r, "kind"),
            col(r, "message"),
            if col(r, "count") == "1" {
                String::new()
            } else {
                format!(" (x{})", col(r, "count"))
            }
        ));
    }
    Ok(out)
}

/// Blocks a public link (and the object it maps to) for every node of the fleet.
pub async fn link_block(
    ctl: &Ctl,
    link_id: &str,
    reason: &str,
    report: Option<i64>,
) -> anyhow::Result<()> {
    let link = ctl
        .rows(
            "select bucket, object_key from public_links where id = ?",
            args![link_id],
        )
        .await?;
    let Some(l) = link.first() else {
        anyhow::bail!("no public link {link_id}");
    };
    ctl.client
        .execute(
            "insert into link_blocks(bucket, link_id, object_key, reason, report_id, created_at) values(?,?,?,?,?,?)",
            args![col(l, "bucket"), link_id, l.get("object_key").cloned(), reason, report, now()],
        )
        .await?;
    ctl.rollout_log(
        "ctl",
        "link-block",
        Some(&format!("{link_id}: {reason}")),
    )
    .await?;
    Ok(())
}

pub async fn link_unblock(ctl: &Ctl, link_id: &str) -> anyhow::Result<u64> {
    let n = ctl
        .rows(
            "select count(*) as n from link_blocks where link_id = ? and lifted_at is null",
            args![link_id],
        )
        .await?
        .first()
        .and_then(|r| r.get("n"))
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(0);
    ctl.client
        .execute(
            "update link_blocks set lifted_at = ? where link_id = ? and lifted_at is null",
            args![now(), link_id],
        )
        .await?;
    ctl.rollout_log("ctl", "link-unblock", Some(link_id))
        .await?;
    Ok(n)
}

pub async fn link_blocks_text(ctl: &Ctl) -> anyhow::Result<String> {
    let rows = ctl
        .rows(
            "select id, bucket, link_id, object_key, reason, report_id, created_at, lifted_at from link_blocks order by created_at desc limit 100",
            vec![],
        )
        .await?;
    let mut out = format!("link blocks ({}):\n", rows.len());
    for r in &rows {
        out.push_str(&format!(
            "  #{:<4} {}  {:<24} {:<12} {}{}{}\n",
            col(r, "id"),
            at(r, "created_at"),
            col(r, "link_id"),
            col(r, "bucket"),
            col(r, "reason"),
            if col(r, "report_id").is_empty() {
                String::new()
            } else {
                format!(" (report #{})", col(r, "report_id"))
            },
            if col(r, "lifted_at").is_empty() {
                String::new()
            } else {
                format!("  lifted {}", at(r, "lifted_at"))
            }
        ));
    }
    Ok(out)
}

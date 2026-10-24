//! `azctl node logs <node> [--boot] [--follow] [--since <secs>] [--level <l>] [--limit <n>]`
//! (iso/docs/REVIEW-INIT-2026-10.md I6): what a node's init and logship reported to Turso, with no
//! ssh: its boots (`node_boot`: phase, release, slot, upgrade, last error) and its log lines
//! (`node_logs`: the kernel's, init's, s3d's), the newest boot's by default.

use std::time::Duration;

use azinit::util::logrec::{Level, Record};
use azlin_proto::args;
use azlin_proto::control::Node;
use serde::Serialize;
use serde_json::json;

use super::control::Ctl;
use super::out;

/// One log line as `azctl node logs --json` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogLine {
    pub seq: u64,
    pub at_ms: i64,
    pub boot_us: u64,
    pub src: String,
    pub level: String,
    pub message: String,
}

impl LogLine {
    fn of(r: Record) -> LogLine {
        LogLine {
            seq: r.seq,
            at_ms: r.at_ms,
            boot_us: r.boot_us,
            src: r.source.as_str().to_string(),
            level: r.level.as_str().to_string(),
            message: r.message,
        }
    }
}

/// The lines of `chunks` (each the `lines` column of a `node_logs` row) after line `after`, at
/// `min` or worse, in order, the newest `limit` of them. A line that does not decode is skipped.
pub fn lines_of(chunks: &[String], after: u64, min: Option<Level>, limit: usize) -> Vec<LogLine> {
    let mut recs: Vec<Record> = chunks
        .iter()
        .flat_map(|c| c.lines().filter_map(Record::from_json))
        .filter(|r| r.seq > after && min.is_none_or(|m| r.level <= m))
        .collect();
    recs.sort_by_key(|r| r.seq);
    recs.dedup_by_key(|r| r.seq);
    let skip = recs.len().saturating_sub(limit);
    recs.into_iter().skip(skip).map(LogLine::of).collect()
}

/// `2026-10-10T12:00:00Z [    5.141] kernel  info  <message>`.
pub fn text_line(l: &LogLine) -> String {
    format!(
        "{} [{:>9.3}] {:<7} {:<5} {}",
        azlin_proto::time::rfc3339(l.at_ms.div_euclid(1000)),
        l.boot_us as f64 / 1e6,
        l.src,
        l.level,
        l.message
    )
}

/// The node named `who` (`n1`) or with id `who`.
pub fn resolve_node<'a>(nodes: &'a [Node], who: &str) -> Option<&'a Node> {
    nodes.iter().find(|n| n.name == who).or_else(|| {
        let id: i64 = who.parse().ok()?;
        nodes.iter().find(|n| n.id == id)
    })
}

fn int(row: &std::collections::BTreeMap<String, String>, col: &str) -> i64 {
    row.get(col).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn text(row: &std::collections::BTreeMap<String, String>, col: &str) -> Option<String> {
    row.get(col).filter(|v| !v.is_empty()).cloned()
}

/// The node's boots, newest first.
async fn boots(ctl: &Ctl, node_id: i64, limit: usize) -> anyhow::Result<Vec<serde_json::Value>> {
    let rows = ctl
        .rows(
            "select boot_id, started_at, updated_at, phase, release, slot, upgrade, last_error, clock_ok, lines, dropped \
             from node_boot where node_id = ? order by started_at desc, updated_at desc limit ?",
            args![node_id, limit as i64],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "boot_id": text(r, "boot_id"),
                "started_at": int(r, "started_at"),
                "updated_at": int(r, "updated_at"),
                "phase": text(r, "phase"),
                "release": text(r, "release"),
                "slot": text(r, "slot"),
                "upgrade": text(r, "upgrade"),
                "last_error": text(r, "last_error"),
                "clock_ok": int(r, "clock_ok") != 0,
                "lines": int(r, "lines"),
                "dropped": int(r, "dropped"),
            })
        })
        .collect())
}

/// The boot the node reported last (its `node_boot` row, else its newest chunk).
async fn newest_boot(ctl: &Ctl, node_id: i64) -> anyhow::Result<Option<String>> {
    let rows = ctl
        .rows(
            "select boot_id from node_boot where node_id = ? order by updated_at desc limit 1",
            args![node_id],
        )
        .await?;
    if let Some(b) = rows.first().and_then(|r| text(r, "boot_id")) {
        return Ok(Some(b));
    }
    let rows = ctl
        .rows(
            "select boot_id from node_logs where node_id = ? order by at desc limit 1",
            args![node_id],
        )
        .await?;
    Ok(rows.first().and_then(|r| text(r, "boot_id")))
}

/// Chunks of `boot` whose last line is after `after` and whose last line is not older than
/// `since` (unix seconds), in order: (last line, NDJSON).
async fn chunks_after(
    ctl: &Ctl,
    node_id: i64,
    boot: &str,
    after: u64,
    since: i64,
) -> anyhow::Result<Vec<(u64, String)>> {
    let rows = ctl
        .rows(
            "select last_seq, lines from node_logs where node_id = ? and boot_id = ? and last_seq > ? and last_at >= ? \
             order by seq limit 400",
            args![node_id, boot, after as i64, since],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            (
                int(r, "last_seq").max(0) as u64,
                r.get("lines").cloned().unwrap_or_default(),
            )
        })
        .collect())
}

/// At most this many lines are read for one document.
const MAX_LINES: usize = 100_000;

/// `boot`'s lines after `after`, all pages: the last line read and the lines.
async fn read_lines(
    ctl: &Ctl,
    node_id: i64,
    boot: &str,
    mut after: u64,
    since: i64,
    min: Option<Level>,
) -> anyhow::Result<(u64, Vec<LogLine>)> {
    let mut lines = Vec::new();
    loop {
        let page = chunks_after(ctl, node_id, boot, after, since).await?;
        let Some(last) = page.last().map(|(s, _)| *s) else {
            break;
        };
        let texts: Vec<String> = page.into_iter().map(|(_, t)| t).collect();
        lines.extend(lines_of(&texts, after, min, usize::MAX));
        after = last;
        if lines.len() >= MAX_LINES {
            break;
        }
    }
    Ok((after, lines))
}

fn boots_text(name: &str, boots: &[serde_json::Value]) -> String {
    if boots.is_empty() {
        return format!("{name}: no boot reported to Turso yet\n");
    }
    let mut out = String::new();
    for b in boots {
        let s = |k: &str| b[k].as_str().unwrap_or("-").to_string();
        out.push_str(&format!(
            "{} {} {:<12} release {} slot {} upgrade {} lines {} dropped {}{}\n",
            s("boot_id"),
            azlin_proto::time::rfc3339(b["started_at"].as_i64().unwrap_or(0)),
            s("phase"),
            s("release"),
            s("slot"),
            s("upgrade"),
            b["lines"].as_i64().unwrap_or(0),
            b["dropped"].as_i64().unwrap_or(0),
            b["last_error"]
                .as_str()
                .map(|e| format!("\n    last error: {e}"))
                .unwrap_or_default()
        ));
    }
    out
}

fn show_line(name: &str, node_id: i64, boot: &str, l: &LogLine) -> anyhow::Result<()> {
    if out::json() {
        out::line(&json!({"node": name, "node_id": node_id, "boot_id": boot, "line": l}))
    } else {
        outln!("{}", text_line(l));
        Ok(())
    }
}

/// `azctl node logs`.
pub async fn run(
    ctl: &Ctl,
    who: &str,
    boot: bool,
    follow: bool,
    since: Option<i64>,
    level: Option<&str>,
    limit: usize,
) -> anyhow::Result<()> {
    let nodes = ctl.nodes(None).await?;
    let node = resolve_node(&nodes, who).ok_or_else(|| {
        out::err(
            out::NOT_FOUND,
            format!("no node {who} (a name such as n1, or an id)"),
        )
    })?;
    let min = match level {
        None => None,
        Some(l) => Some(
            Level::parse(l)
                .ok_or_else(|| out::err(out::USAGE, "--level: error, warn, info or debug"))?,
        ),
    };
    if boot {
        let boots = boots(ctl, node.id, limit.clamp(1, 1000)).await?;
        let doc = json!({"node": node.name, "node_id": node.id, "boots": boots});
        return out::emit(&doc, |_| boots_text(&node.name, &boots));
    }
    let since_at = since.map(|s| azinit::util::now() - s.max(0)).unwrap_or(0);
    let Some(mut boot_id) = newest_boot(ctl, node.id).await? else {
        let doc = json!({"node": node.name, "node_id": node.id, "boot_id": null, "lines": []});
        return out::emit(&doc, |_| {
            format!("{}: no log lines in Turso yet\n", node.name)
        });
    };
    let (mut after, lines) = read_lines(ctl, node.id, &boot_id, 0, since_at, min).await?;
    let skip = lines.len().saturating_sub(limit);
    let lines: Vec<LogLine> = lines.into_iter().skip(skip).collect();
    if !follow {
        let doc =
            json!({"node": node.name, "node_id": node.id, "boot_id": boot_id, "lines": lines});
        return out::emit(&doc, |_| {
            lines
                .iter()
                .map(|l| text_line(l) + "\n")
                .collect::<String>()
        });
    }
    for l in &lines {
        show_line(&node.name, node.id, &boot_id, l)?;
    }
    // new lines every 2 s; a newer boot (the node rebooted or kexec'd) every 10 s
    let mut round = 0u64;
    loop {
        // a cancelled follow ends between rounds, with the lines it showed
        if crate::ctx::sleep(Duration::from_secs(2)).await {
            return Ok(());
        }
        round += 1;
        if round.is_multiple_of(5) {
            if let Some(newer) = newest_boot(ctl, node.id).await?.filter(|b| *b != boot_id) {
                if !out::json() {
                    outln!("-- {} booted again: boot {newer} --", node.name);
                }
                boot_id = newer;
                after = 0;
            }
        }
        let (last, new) = read_lines(ctl, node.id, &boot_id, after, 0, min).await?;
        after = last;
        for l in &new {
            show_line(&node.name, node.id, &boot_id, l)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azinit::util::logrec::Source;

    #[test]
    fn node_logs_takes_its_since_as_a_duration_like_azctl_logs() {
        use clap::Parser;
        let since = |v: &str| {
            let argv = ["azctl", "node", "logs", "n1", "--since", v];
            match super::super::Cli::try_parse_from(argv).map(|c| c.cmd) {
                Ok(super::super::Cmd::Node {
                    cmd: super::super::NodeCmd::Logs { since, .. },
                }) => since,
                other => panic!("node logs: {:?}", other.err()),
            }
        };
        assert_eq!(since("30m"), Some(1800));
        assert_eq!(since("2h"), Some(7200));
        assert_eq!(since("90"), Some(90), "plain seconds as before");
        let bad = ["azctl", "node", "logs", "n1", "--since", "soon"];
        assert!(super::super::Cli::try_parse_from(bad).is_err());
    }

    fn rec(seq: u64, level: Level, msg: &str) -> String {
        Record {
            seq,
            at_ms: 1_790_000_000_000 + seq as i64,
            boot_us: 5_140_900 + seq,
            source: Source::Kernel,
            level,
            message: msg.to_string(),
        }
        .to_json()
    }

    #[test]
    fn chunks_decode_into_ordered_filtered_lines() {
        let chunks = vec![
            [
                rec(1, Level::Info, "Linux version"),
                rec(2, Level::Warn, "ACPI: missing"),
            ]
            .join("\n"),
            [
                rec(3, Level::Error, "ata1: failed"),
                "not json".to_string(),
                rec(4, Level::Debug, "x"),
            ]
            .join("\n")
                + "\n",
        ];
        let all = lines_of(&chunks, 0, None, 100);
        assert_eq!(
            all.iter().map(|l| l.seq).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        assert_eq!(all[2].level, "error");
        assert_eq!(all[2].src, "kernel");
        assert_eq!(all[0].message, "Linux version");
        let warn = lines_of(&chunks, 0, Some(Level::Warn), 100);
        assert_eq!(
            warn.iter().map(|l| l.seq).collect::<Vec<_>>(),
            vec![2, 3],
            "warn and worse"
        );
        assert_eq!(
            lines_of(&chunks, 2, None, 100)
                .iter()
                .map(|l| l.seq)
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
        assert_eq!(
            lines_of(&chunks, 0, None, 2)
                .iter()
                .map(|l| l.seq)
                .collect::<Vec<_>>(),
            vec![3, 4],
            "the newest"
        );
    }

    #[test]
    fn a_line_reads_with_its_time_boot_stamp_source_and_level() {
        let l = LogLine {
            seq: 9,
            at_ms: 1_790_000_000_123,
            boot_us: 5_140_900,
            src: "kernel".into(),
            level: "warn".into(),
            message: "ACPI: missing".into(),
        };
        let t = text_line(&l);
        assert!(t.starts_with("2026-09-21T"), "{t}");
        assert!(t.contains("[    5.141]"), "{t}");
        assert!(t.contains("kernel"), "{t}");
        assert!(t.contains("warn"), "{t}");
        assert!(t.ends_with("ACPI: missing"), "{t}");
    }

    #[test]
    fn a_node_is_found_by_name_or_id() {
        let node = |id: i64, name: &str| Node {
            id,
            block_id: 1,
            slot: 0,
            name: name.into(),
            sign_pubkey: String::new(),
            box_pubkey: String::new(),
            cluster_addr: String::new(),
            public_url: String::new(),
            desired_release: None,
            created_at: 0,
            ipv4: None,
            ipv6: None,
            site: None,
            datacenter: None,
            profile: None,
        };
        let nodes = vec![node(1, "n1"), node(12, "n12")];
        assert_eq!(resolve_node(&nodes, "n12").map(|n| n.id), Some(12));
        assert_eq!(resolve_node(&nodes, "1").map(|n| n.id), Some(1));
        assert_eq!(resolve_node(&nodes, "n3").map(|n| n.id), None);
    }
}

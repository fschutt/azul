//! `azctl node logs <node> [--boot] [--follow] [--since <secs>] [--level <l>] [--limit <n>]`
//! (iso/docs/REVIEW-INIT-2026-10.md I6): what a node's init and logship reported to Turso, with no
//! ssh: its boots (`node_boot`: phase, release, slot, upgrade, last error) and its log lines
//! (`node_logs`: the kernel's, init's, s3d's), the newest boot's by default.

use std::time::Duration;

use azinit::util::logrec::{Level, Record};
use azlin_proto::args;
use azlin_proto::control::Node;
use azlin_proto::hrana::{Client, HttpPost, Value};
use serde::Serialize;
use serde_json::json;

use super::control::Ctl;
use super::out;
use super::signed::Signed;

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
pub fn resolve_node<'a>(nodes: &'a [Signed<Node>], who: &str) -> Option<&'a Signed<Node>> {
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

/// The boot the node reported last (its `node_boot` row, else its newest chunk): the one the
/// control database received last ([`azlin_proto::watcher::SEEN_UPDATED`], as the watcher's
/// newest boot is), the one that started last when two share their receipt. Not the one the node
/// stamped latest: a node whose clock is off showed its previous boot (X-DELTA-SCHEMA-MONEY2-22).
async fn newest_boot(ctl: &Ctl, node_id: i64) -> anyhow::Result<Option<String>> {
    let rows = ctl
        .rows(
            &format!(
                "select boot_id from node_boot where node_id = ? order by {} desc, started_at desc limit 1",
                azlin_proto::watcher::SEEN_UPDATED
            ),
            args![node_id],
        )
        .await?;
    if let Some(b) = rows.first().and_then(|r| text(r, "boot_id")) {
        return Ok(Some(b));
    }
    let rows = ctl
        .rows(
            &format!(
                "select boot_id from node_logs where node_id = ? order by {} desc limit 1",
                azlin_proto::watcher::SEEN_LAST
            ),
            args![node_id],
        )
        .await?;
    Ok(rows.first().and_then(|r| text(r, "boot_id")))
}

/// Chunks listed per page at most; [`chunks_after`] reads as many of them as fit
/// [`azlin_proto::backup::PAGE_BYTES`].
const PAGE_CHUNKS: usize = 400;

/// Chunks of `boot` whose last line is after `after` and, with `since`, not older than `since`
/// seconds by the control database's clock (the chunk's receipt, `received_at`; a chunk from before
/// the column by the node's `last_at`; this computer's clock is not read), in order: (last line,
/// NDJSON). A page is cut by bytes (ARCH27 K8-14): a chunk holds
/// up to 48 KiB of NDJSON, and a page of 400 was about 20 MB of JSON, over sqld's 10 MB answer,
/// so `node logs` failed for every busy node. The chunks' sizes are listed first, then as many
/// of them are read as fit the page.
async fn chunks_after<H: HttpPost>(
    db: &Client<H>,
    node_id: i64,
    boot: &str,
    after: u64,
    since: Option<i64>,
) -> anyhow::Result<Vec<(u64, String)>> {
    let window = match since {
        Some(_) => format!(
            " and {} >= {} - ?",
            azlin_proto::watcher::SEEN_LAST,
            azlin_proto::control::DB_NOW_SQL
        ),
        None => String::new(),
    };
    let after = i64::try_from(after).unwrap_or(i64::MAX);
    let with_window = |mut a: Vec<Value>| {
        if let Some(s) = since {
            a.push(Value::Integer(s.max(0)));
        }
        a
    };
    let listed = db
        .query(
            &format!(
                "select last_seq, length(cast(lines as blob)) as n from node_logs \
                 where node_id = ? and boot_id = ? and last_seq > ?{window} order by seq limit {PAGE_CHUNKS}"
            ),
            with_window(args![node_id, boot, after]),
        )
        .await?;
    let sizes: Vec<(i64, u64)> = listed
        .iter()
        .map(|r| (r.i64("last_seq"), u64::try_from(r.i64("n")).unwrap_or(0)))
        .collect();
    let bytes: Vec<u64> = sizes.iter().map(|(_, n)| *n).collect();
    let take = azlin_proto::backup::rows_in_page(&bytes, 2);
    let Some(upto) = take
        .checked_sub(1)
        .and_then(|i| sizes.get(i))
        .map(|(s, _)| *s)
    else {
        return Ok(Vec::new());
    };
    let rows = db
        .query(
            &format!(
                "select last_seq, lines from node_logs \
                 where node_id = ? and boot_id = ? and last_seq > ? and last_seq <= ?{window} order by seq"
            ),
            with_window(args![node_id, boot, after, upto]),
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            (
                u64::try_from(r.i64("last_seq")).unwrap_or(0),
                r.str("lines"),
            )
        })
        .collect())
}

/// At most this many lines are read for one document.
const MAX_LINES: usize = 100_000;

/// `boot`'s lines after `after` (and within the last `since` seconds, by the control database's
/// clock), all pages: the last line read and the lines.
async fn read_lines<H: HttpPost>(
    db: &Client<H>,
    node_id: i64,
    boot: &str,
    mut after: u64,
    since: Option<i64>,
    min: Option<Level>,
) -> anyhow::Result<(u64, Vec<LogLine>)> {
    let mut lines = Vec::new();
    loop {
        let page = chunks_after(db, node_id, boot, after, since).await?;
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
    let Some(mut boot_id) = newest_boot(ctl, node.id).await? else {
        let doc = json!({"node": node.name, "node_id": node.id, "boot_id": null, "lines": []});
        return out::emit(&doc, |_| {
            format!("{}: no log lines in Turso yet\n", node.name)
        });
    };
    let (mut after, lines) = read_lines(&ctl.client, node.id, &boot_id, 0, since, min).await?;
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
        let (last, new) = read_lines(&ctl.client, node.id, &boot_id, after, None, min).await?;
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
            mesh_id: String::new(),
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
        let nodes = vec![
            Signed::for_test(node(1, "n1")),
            Signed::for_test(node(12, "n12")),
        ];
        assert_eq!(resolve_node(&nodes, "n12").map(|n| n.id), Some(12));
        assert_eq!(resolve_node(&nodes, "1").map(|n| n.id), Some(1));
        assert_eq!(resolve_node(&nodes, "n3").map(|n| n.id), None);
    }

    /// The Turso stand-in, answering as sqld does: an answer over its 10 MB limit is refused
    /// (`--max-response-size`, [`azlin_proto::release::SQLD_MAX_RESPONSE_BYTES`]). Its clock
    /// ([`azlin_proto::control::DB_NOW_SQL`]) runs [`SKEW`] seconds ahead of this computer's.
    #[derive(Clone)]
    struct Capped(std::sync::Arc<crate::localdb::Standin>);

    /// How far the stand-in's clock runs ahead of this computer's: two hours.
    const SKEW: i64 = 7_200;

    impl HttpPost for Capped {
        fn post_json<'a>(
            &'a self,
            url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
        > {
            Box::pin(async move {
                let path = url.trim_start_matches("http://local.test");
                let now = azlin_proto::control::DB_NOW_SQL;
                let body = String::from_utf8(body)
                    .map_err(|e| e.to_string())?
                    .replace(now, &format!("({now} + {SKEW})"));
                let r = self.0.handle("POST", path, None, body.as_bytes());
                if r.body.len() > azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.to_usize() {
                    return Ok((500, br#"{"message":"Response is too large"}"#.to_vec()));
                }
                Ok((r.status, r.body))
            })
        }
    }

    /// ARCH27 K8-14: `node logs` read 400 chunks a page, and a chunk holds up to 48 KiB: a busy
    /// node's page was about 20 MB of JSON, which sqld refuses (10 MB), so its logs could not be
    /// read at all. Pages are cut by bytes now; every line comes back. `--since` is counted on
    /// the control database's clock, not this computer's (K8 PATTERN, node_logs.rs:251).
    #[tokio::test]
    async fn k8_14_a_busy_node_s_logs_read_in_pages_under_sqld_s_answer_limit() {
        let db = crate::localdb::Standin::open(None, None).unwrap();
        let c = Client::new(Capped(std::sync::Arc::new(db)), "http://local.test", None);
        c.apply_schema(super::super::control::SCHEMA_SQL)
            .await
            .unwrap();
        // 300 chunks of about 48 KiB; the newer half's last line is now by the database's clock,
        // the older half's an hour before it: past this computer's now - 60 s, as the database
        // runs two hours ahead
        let (mut seq, mut total, mut newer) = (0u64, 0usize, 0usize);
        for chunk in 0..300i64 {
            let first = seq + 1;
            let mut text = String::new();
            while text.len() < 48 * 1024 - 400 {
                seq += 1;
                text.push_str(&rec(seq, Level::Info, &"\"quoted\" ".repeat(20)));
                text.push('\n');
                total += 1;
                newer += usize::from(chunk >= 150);
            }
            let last_at = if chunk < 150 {
                format!("{} - 3600", azlin_proto::control::DB_NOW_SQL)
            } else {
                azlin_proto::control::DB_NOW_SQL.to_string()
            };
            c.execute(
                &format!(
                    "insert into node_logs(node_id, boot_id, seq, last_seq, at, last_at, level, lines) \
                     values(1, 'b1', ?, ?, 0, {last_at}, 'info', ?)"
                ),
                args![first as i64, seq as i64, text],
            )
            .await
            .unwrap();
        }
        // the old page: refused by the answer limit
        assert!(
            c.query(
                "select last_seq, lines from node_logs where node_id = 1 order by seq limit 400",
                vec![]
            )
            .await
            .is_err(),
            "300 chunks of 48 KiB passed the 10 MB answer limit"
        );
        let (last, lines) = read_lines(&c, 1, "b1", 0, None, None).await.unwrap();
        assert_eq!(lines.len(), total, "every line, in pages");
        assert_eq!(last, seq);
        assert!(lines.windows(2).all(|w| w[0].seq < w[1].seq));
        // the last minute by the database's clock: the newer half alone, every line of chunks
        // 150-299 (this computer's now - 60 s would take the older half too: TESTREVIEW27)
        let (_, recent) = read_lines(&c, 1, "b1", 0, Some(60), None).await.unwrap();
        assert_eq!(recent.len(), newer, "of {total}");
        assert!(newer > 0 && newer < total);
        let (_, after) = read_lines(&c, 1, "b1", seq, None, None).await.unwrap();
        assert!(after.is_empty(), "nothing after the last line");
    }

    /// REVIEW28 B2-7: `node logs --since` counts from the control database's receipt of a chunk. A
    /// node whose clock runs a day behind stamps its newest chunk's last line a day ago; the database
    /// took the chunk now, and "the last minute" is that chunk. The chunk of a node whose clock is
    /// right but that shipped it a day ago is out.
    #[tokio::test]
    async fn b2_7_since_counts_from_the_receipt_not_from_the_nodes_clock() {
        let db = crate::localdb::Standin::open(None, None).unwrap();
        let c = Client::new(Capped(std::sync::Arc::new(db)), "http://local.test", None);
        c.apply_schema(super::super::control::SCHEMA_SQL)
            .await
            .unwrap();
        let now = azlin_proto::control::DB_NOW_SQL;
        let chunk = |first: u64| {
            (first..first + 3)
                .map(|i| format!("{}\n", rec(i, Level::Info, "m")))
                .collect::<String>()
        };
        for (seq, last_at, received_at) in [
            (1i64, format!("{now} - 86400"), now.to_string()),
            (4, now.to_string(), format!("{now} - 86400")),
        ] {
            c.execute(
                &format!(
                    "insert into node_logs(node_id, boot_id, seq, last_seq, at, last_at, level, lines, received_at) \
                     values(1, 'b1', ?, ?, 0, {last_at}, 'info', ?, {received_at})"
                ),
                args![seq, seq + 2, chunk(seq as u64)],
            )
            .await
            .unwrap();
        }
        let (_, recent) = read_lines(&c, 1, "b1", 0, Some(60), None).await.unwrap();
        let seqs: Vec<u64> = recent.iter().map(|l| l.seq).collect();
        assert_eq!(
            seqs,
            [1, 2, 3],
            "the chunk the database took a minute ago, whatever its node's clock says"
        );
    }

    /// X-DELTA-SCHEMA-MONEY2-22: `node logs` named the boot with the latest `updated_at` - the
    /// node's own stamp - so a node whose clock runs ahead kept showing its previous boot, and
    /// the current one (which the node stamped earlier) was never the newest. The newest is the
    /// boot the control database received last, as the watcher's newest boot is; two received at
    /// the same moment: the one that started last.
    #[test]
    fn x_delta_schema_money2_22_the_newest_boot_is_the_one_received_last() {
        let dir = tempfile::tempdir().unwrap();
        crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let t = azinit::util::now();
            let row = "insert into node_boot(node_id, boot_id, started_at, updated_at, phase, release, received_at) values(1, ?, ?, ?, 'serving', 'v1', ?)";
            // the previous boot: its node's clock was a day ahead, it was stamped latest
            ctl.client
                .execute(row, args!["old", t + 86_300, t + 86_400, t - 7200])
                .await
                .unwrap();
            // the current boot: stamped a day earlier, received a minute ago (`clock_ok` false)
            ctl.client
                .execute(row, args!["current", t - 90_000, t - 86_400, t - 60])
                .await
                .unwrap();
            assert_eq!(
                newest_boot(&ctl, 1).await.unwrap().as_deref(),
                Some("current"),
                "the boot received last, not the one stamped latest"
            );
            // two received at the same moment: the one that started last
            ctl.client
                .execute(row, args!["later", t - 80_000, t - 60_000, t - 60])
                .await
                .unwrap();
            assert_eq!(
                newest_boot(&ctl, 1).await.unwrap().as_deref(),
                Some("later")
            );
        });
    }
}

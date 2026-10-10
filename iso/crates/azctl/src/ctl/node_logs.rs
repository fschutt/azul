//! `azctl node logs <node> [--boot] [--follow] [--since <secs>] [--level <l>] [--limit <n>]`
//! (iso/docs/REVIEW-INIT-2026-10.md I6): what a node's init and logship reported to Turso, with no
//! ssh: its boots (`node_boot`: phase, release, slot, upgrade, last error) and its log lines
//! (`node_logs`: the kernel's, init's, s3d's), the newest boot's by default.

use azinit::util::logrec::{Level, Record};
use azlin_proto::control::Node;
use serde::Serialize;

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

/// The lines of `chunks` (each the `lines` column of a `node_logs` row) after line `after`, at
/// `min` or worse, in order, the newest `limit` of them. A line that does not decode is skipped.
pub fn lines_of(chunks: &[String], after: u64, min: Option<Level>, limit: usize) -> Vec<LogLine> {
    let _ = (chunks, after, min, limit, Record::from_json("{}"));
    Vec::new()
}

/// `2026-10-10T12:00:00Z [    5.141] kernel  info  <message>`.
pub fn text_line(l: &LogLine) -> String {
    let _ = l;
    String::new()
}

/// The node named `who` (`n1`) or with id `who`.
pub fn resolve_node<'a>(nodes: &'a [Node], who: &str) -> Option<&'a Node> {
    let _ = (nodes, who);
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use azinit::util::logrec::Source;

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
            target: None,
        };
        let nodes = vec![node(1, "n1"), node(12, "n12")];
        assert_eq!(resolve_node(&nodes, "n12").map(|n| n.id), Some(12));
        assert_eq!(resolve_node(&nodes, "1").map(|n| n.id), Some(1));
        assert_eq!(resolve_node(&nodes, "n3").map(|n| n.id), None);
    }
}

//! The control database's schema (RCONTROL17 RC11): every query a node, the watcher or the token
//! server runs often finds an index (Turso bills the rows a query reads).

use crate::SCHEMA_SQL;

/// `(table, first column)` of every `create index` in `sql`.
fn indexes(sql: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for stmt in azlin_proto::hrana::split_sql(sql) {
        let lower = stmt.to_ascii_lowercase();
        if !(lower.starts_with("create index") || lower.starts_with("create unique index")) {
            continue;
        }
        let Some((_, on)) = lower.split_once(" on ") else {
            continue;
        };
        let Some((table, cols)) = on.split_once('(') else {
            continue;
        };
        let first = cols.split([',', ')']).next().unwrap_or("").trim();
        out.push((table.trim().to_string(), first.to_string()));
    }
    out
}

#[test]
fn every_hot_query_has_an_index() {
    let have = indexes(SCHEMA_SQL);
    let hot = [
        // every node, every poll (10-30 s)
        ("buckets", "block_id"),
        ("revocations", "created_at"),
        ("access_keys", "bucket"),
        ("link_blocks", "bucket"),
        // every leader, every 3 s
        ("restore_requests", "status"),
        // the watcher, every 5 minutes
        ("disk_health", "at"),
        // the token server's tick, every 5 minutes
        ("drives", "lockdown_pending_until"),
        ("drives", "ban_until"),
        // lockdowns, reuse, cancels, the families' MACs
        ("drive_tokens", "drive"),
        ("public_links", "bucket"),
        // webhook reversals
        ("payment_events", "checkout_id"),
        ("checkouts", "mandate_ref"),
    ];
    for (table, col) in hot {
        let found = have.iter().any(|(t, c)| t == table && c == col);
        assert!(found, "no index on {table}({col}): {have:?}");
    }
}

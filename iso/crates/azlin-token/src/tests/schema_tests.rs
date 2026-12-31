//! The control database's schema (RCONTROL17 RC11): every query a node, the watcher or the token
//! server runs often finds an index (Turso bills the rows a query reads).

use crate::{kept, retention, SCHEMA_SQL};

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
        // the watcher, every 5 minutes
        ("disk_health", "at"),
        ("node_events", "kind"),
        // webhook reversals
        ("payment_events", "checkout_id"),
        ("checkouts", "mandate_ref"),
        // the price view, every 10 minutes: the fill of the big tiers
        ("quota_usage", "at"),
    ];
    for (table, col) in hot {
        let found = have.iter().any(|(t, c)| t == table && c == col);
        assert!(found, "no index on {table}({col}): {have:?}");
    }
}

#[test]
fn the_tick_applies_every_retention_rule() {
    let now = 1_791_590_400;
    let stmts = retention(now);
    let find = |table: &str, cond: &str| {
        stmts
            .iter()
            .find(|s| s.sql.starts_with(&format!("delete from {table} ")) && s.sql.contains(cond))
            .unwrap_or_else(|| panic!("no retention for {table} ({cond})"))
    };
    let first = |s: &azlin_proto::hrana::Stmt| s.args[0].clone();
    use azlin_proto::hrana::Value;
    let at = |secs: i64| Value::Integer(now - secs);
    assert_eq!(
        first(find("pages", "resolved_at")),
        at(kept::PAGES_SECS.to_i64())
    );
    // what a repeated request gets is kept for thirty days
    assert_eq!(
        first(find("idempotent_answers", "day < ?")),
        Value::Integer(now.div_euclid(86_400) - 30)
    );
}

#[test]
fn the_tick_forgets_checkouts_never_paid_and_their_evidence_first() {
    let now = 1_791_590_400;
    let stmts = retention(now);
    let pos = |table: &str| {
        stmts
            .iter()
            .position(|s| s.sql.starts_with(&format!("delete from {table} ")))
            .unwrap_or_else(|| panic!("no retention for {table}"))
    };
    let (evidence, checkouts) = (pos("tax_evidence"), pos("checkouts"));
    assert!(
        evidence < checkouts,
        "the evidence goes while its checkout is still there"
    );
    let c = &stmts[checkouts];
    assert!(
        c.sql
            .contains("status in ('pending', 'expired', 'declined') and approved_at is null"),
        "no sale: {}",
        c.sql
    );
    assert!(
        c.sql.contains("payment_events"),
        "never one with a payment: {}",
        c.sql
    );
    use azlin_proto::hrana::Value;
    assert_eq!(
        c.args[0],
        Value::Integer(now - kept::UNPAID_CHECKOUTS_SECS.to_i64())
    );
}

#[test]
fn every_table_the_server_makes_on_the_fly_is_control_sqls_own() {
    for table in [
        "capacity_refusals",
        "capacity_status",
        "export_tokens",
        "payment_fx",
        "signup_handoff",
        "webhook_events",
        "provider_objects",
        "token_issues",
        "idempotent_answers",
        "service_status",
    ] {
        let sql = crate::schema_table(table);
        let named = azlin_proto::hrana::table_of(&sql);
        assert_eq!(named.as_deref(), Some(table), "{sql}");
        assert!(sql.starts_with("create table if not exists"), "{sql}");
    }
    assert_eq!(crate::schema_table("no_such_table"), "select 1");
}

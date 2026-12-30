//! Which clock stamps which column (RF17, class K21): the registry the control schema is diffed
//! against. A time stored in the control database was written by one clock (a node's, the
//! operator's computer, a Worker's, the database's own) and is judged by another, and nothing said
//! which: `block_stats.at` was a node's stamp read against the Worker's `now - window` (REVIEW28
//! P2-7), `node_events.at` was, and a node 70 minutes behind pages its firewall problem 70
//! minutes late (B2-7, X-C3): the report tables now carry `received_at`, the database's own stamp. The type machinery for this exists ([`crate::units::UnixSecs`] with
//! its clock tag, [`crate::control::Heard`], [`crate::control::DB_NOW_SQL`]); what was missing is
//! the statement, per column, of whose clock it is. [`STAMPS`] is that statement.
//!
//! One row per integer time column of the schema files (`iso/schema/`, [`crate::schema::all()`]; found by [`looks_like_time`]); the
//! tests keep the registry and the schema the same set, both ways, so a new time column cannot be
//! added without a row. A row says who stamps it ([`Stamper`]), which other clocks read it
//! ([`Stamp::judged_on`]: only where they do, to our knowledge), and, for a node's stamp, the
//! database-clock column of the same row a reader uses instead ([`Stamp::twin`]). A node's stamp
//! that is judged on another clock without a twin is a debt, listed in [`PAIR_ALLOWS`] with the
//! finding that ends it; that list only goes down (`clock_gate_tests`).

/// Whose clock wrote a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stamper {
    /// A storage node's wall clock (plus the chaos offset in a dev build): the least trusted.
    Node,
    /// The control database's own clock (`DB_NOW_SQL` in the statement): the one every writer and
    /// reader of a row shares.
    Db,
    /// The operator's computer (azctl, AzCtl).
    Operator,
    /// A Cloudflare Worker's clock: the token server, the watcher.
    Worker,
    /// Not a clock reading: a day start (D37 keeps the drive side to days), a certificate's
    /// not-before and not-after from the CA, an instant a customer asked for. Judged to the day,
    /// so a clock's skew does not matter.
    Calendar,
}

/// One time column and whose it is.
#[derive(Debug, Clone, Copy)]
pub struct Stamp {
    pub table: &'static str,
    pub column: &'static str,
    pub by: Stamper,
    /// The other clocks that compare this stamp with their own now. Empty: only its own clock does,
    /// or nothing reads it as a time.
    pub judged_on: &'static [Stamper],
    /// A node's stamp: the column of the same row that the database stamped when it took the row
    /// (`received_at`), which readers use instead.
    pub twin: Option<&'static str>,
}

const fn s(
    table: &'static str,
    column: &'static str,
    by: Stamper,
    judged_on: &'static [Stamper],
    twin: Option<&'static str>,
) -> Stamp {
    Stamp {
        table,
        column,
        by,
        judged_on,
        twin,
    }
}

/// A node's stamp that another clock judges and no receipt covers yet: `table.column`, and the
/// finding or refactor step that ends it. The set of such rows in [`STAMPS`] is exactly this list
/// (a debt is neither hidden nor kept after it is paid), and it only goes down.
pub const PAIR_ALLOWS: &[(&str, &str)] = &[
    ("node_status.started_at", "X-AR2-C3 (RF17 step 3: spans)"),
    ("node_status.last_scrub_at", "X-AR2-C3 (RF17 step 3: spans)"),
    ("node_status.token_until", "X-AR2-C3 (RF17 step 3: spans)"),
];

/// Every integer time column of the schema files (`iso/schema/`).
pub const STAMPS: &[Stamp] = &[
    s("blocks", "created_at", Stamper::Operator, &[], None),
    s(
        "nodes",
        "created_at",
        Stamper::Operator,
        &[Stamper::Worker],
        None,
    ),
    s("sites", "created_at", Stamper::Operator, &[], None),
    s(
        "buckets",
        "lockdown_until",
        Stamper::Worker,
        &[Stamper::Node],
        None,
    ),
    s(
        "buckets",
        "ban_until",
        Stamper::Worker,
        &[Stamper::Node],
        None,
    ),
    s("buckets", "created_at", Stamper::Operator, &[], None),
    s("buckets", "deleted_at", Stamper::Worker, &[], None),
    s(
        "block_secrets",
        "not_before",
        Stamper::Worker,
        &[Stamper::Node],
        None,
    ),
    s(
        "block_secrets",
        "not_after",
        Stamper::Worker,
        &[Stamper::Node, Stamper::Operator],
        None,
    ),
    s(
        "master_generations",
        "activated_at",
        Stamper::Operator,
        &[],
        None,
    ),
    s(
        "master_generations",
        "created_at",
        Stamper::Operator,
        &[],
        None,
    ),
    // A revocation's second is the Workers': the lead it carries (`creds::REVOCATION_LEAD_SECS`) is
    // measured against the credentials the Workers mint. The token server stamps it from its own
    // clock. The operator-side writers (azctl's `plan_cut` and `Ctl::revoke`, `drives ban` through
    // `ban_drive`) cannot know a Worker's clock; they take the control database's, read in their
    // call (`Ctl::db_now`), never this computer's, which is as far from the Workers' as the
    // computer is from the database (EDGE2-1). The revocation gate (`revocation_gate_tests`) names
    // every writer and flags an operator-clock one.
    s(
        "revocations",
        "not_before",
        Stamper::Worker,
        &[Stamper::Node],
        None,
    ),
    s("revocations", "created_at", Stamper::Worker, &[], None),
    s("access_keys", "created_at", Stamper::Operator, &[], None),
    s(
        "access_keys",
        "expires_at",
        Stamper::Operator,
        &[Stamper::Node, Stamper::Worker],
        None,
    ),
    s("access_keys", "revoked_at", Stamper::Operator, &[], None),
    s("tls_certs", "not_after", Stamper::Calendar, &[], None),
    s(
        "tls_domain_certs",
        "not_after",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("tls_requests", "created_at", Stamper::Node, &[], None),
    s("tls_node_certs", "not_before", Stamper::Calendar, &[], None),
    s("tls_node_certs", "not_after", Stamper::Calendar, &[], None),
    s("tls_node_certs", "updated_at", Stamper::Worker, &[], None),
    s("acme_orders", "next_at", Stamper::Worker, &[], None),
    s("acme_orders", "created_at", Stamper::Worker, &[], None),
    s("acme_orders", "updated_at", Stamper::Worker, &[], None),
    s(
        "node_tokens",
        "not_after",
        Stamper::Worker,
        &[Stamper::Node, Stamper::Operator],
        None,
    ),
    s("node_tokens", "created_at", Stamper::Worker, &[], None),
    s("export_tokens", "not_after", Stamper::Worker, &[], None),
    s("export_tokens", "created_at", Stamper::Worker, &[], None),
    s("releases", "created_at", Stamper::Operator, &[], None),
    s("ct_certs", "not_before", Stamper::Calendar, &[], None),
    s("ct_certs", "not_after", Stamper::Calendar, &[], None),
    s("ct_certs", "seen_at", Stamper::Worker, &[], None),
    s("ct_state", "last_run", Stamper::Worker, &[], None),
    s("hw_profiles", "created_at", Stamper::Operator, &[], None),
    s("hw_profiles", "confirmed_at", Stamper::Operator, &[], None),
    s("hw_profiles", "retired_at", Stamper::Operator, &[], None),
    s("images", "uploaded_at", Stamper::Operator, &[], None),
    s("images", "verified_at", Stamper::Operator, &[], None),
    s("images", "activated_at", Stamper::Operator, &[], None),
    s("images", "retired_at", Stamper::Operator, &[], None),
    s("image_sigs", "signed_at", Stamper::Operator, &[], None),
    s("public_links", "expires_at", Stamper::Worker, &[], None),
    s("public_links", "created_at", Stamper::Worker, &[], None),
    s("public_links", "revoked_at", Stamper::Worker, &[], None),
    s("link_blocks", "created_at", Stamper::Operator, &[], None),
    s("link_blocks", "lifted_at", Stamper::Operator, &[], None),
    s("reports", "received_at", Stamper::Operator, &[], None),
    s("reports", "decided_at", Stamper::Operator, &[], None),
    s("reports", "statement_sent_at", Stamper::Operator, &[], None),
    s("reports", "appeal_at", Stamper::Operator, &[], None),
    s(
        "node_events",
        "at",
        Stamper::Node,
        &[Stamper::Worker, Stamper::Operator],
        Some("received_at"),
    ),
    s("node_events", "received_at", Stamper::Db, &[], None),
    s(
        "disk_health",
        "at",
        Stamper::Node,
        &[Stamper::Worker, Stamper::Operator],
        Some("received_at"),
    ),
    s("disk_health", "received_at", Stamper::Db, &[], None),
    s("event_rollups", "first_at", Stamper::Node, &[], None),
    s("event_rollups", "last_at", Stamper::Node, &[], None),
    s("stats_rollups", "at", Stamper::Db, &[], None),
    s("block_stats", "at", Stamper::Db, &[], None),
    s("cold_bundles", "exported_until", Stamper::Node, &[], None),
    s("cold_bundles", "created_at", Stamper::Node, &[], None),
    s("cold_bundles", "uploaded_at", Stamper::Node, &[], None),
    s("pages", "sent_at", Stamper::Worker, &[], None),
    s("pages", "resolved_at", Stamper::Worker, &[], None),
    s("pages", "delivered_at", Stamper::Worker, &[], None),
    s("pages", "resolved_sent_at", Stamper::Worker, &[], None),
    s("pages", "clear_since", Stamper::Worker, &[], None),
    s(
        "alert_mutes",
        "until",
        Stamper::Operator,
        &[Stamper::Worker],
        None,
    ),
    s("alert_mutes", "created_at", Stamper::Operator, &[], None),
    s(
        "alert_silences",
        "starts_at",
        Stamper::Operator,
        &[Stamper::Worker],
        None,
    ),
    s(
        "alert_silences",
        "ends_at",
        Stamper::Operator,
        &[Stamper::Worker],
        None,
    ),
    s("alert_silences", "created_at", Stamper::Operator, &[], None),
    s("alert_marks", "at", Stamper::Worker, &[], None),
    s(
        "service_status",
        "reported_at",
        Stamper::Worker,
        &[Stamper::Operator],
        None,
    ),
    s("service_status", "token_until", Stamper::Worker, &[], None),
    s("canary_runs", "at", Stamper::Db, &[], None),
    s("canary_runs", "received_at", Stamper::Db, &[], None),
    s(
        "authority_requests",
        "received_at",
        Stamper::Operator,
        &[],
        None,
    ),
    s(
        "authority_requests",
        "deadline",
        Stamper::Operator,
        &[],
        None,
    ),
    s(
        "authority_requests",
        "responded_at",
        Stamper::Operator,
        &[],
        None,
    ),
    s("payment_events", "at", Stamper::Worker, &[], None),
    s("payment_fx", "settled_day", Stamper::Calendar, &[], None),
    s("schema_meta", "applied_at", Stamper::Operator, &[], None),
    s("rollout_log", "at", Stamper::Operator, &[], None),
    s("operator_keys", "added_at", Stamper::Operator, &[], None),
    s(
        "node_status",
        "last_scrub_at",
        Stamper::Node,
        &[Stamper::Worker, Stamper::Operator],
        None,
    ),
    s(
        "node_status",
        "started_at",
        Stamper::Node,
        &[Stamper::Worker, Stamper::Operator],
        None,
    ),
    s(
        "node_status",
        "reported_at",
        Stamper::Node,
        &[Stamper::Db],
        Some("received_at"),
    ),
    s(
        "node_status",
        "token_until",
        Stamper::Node,
        &[Stamper::Worker, Stamper::Operator],
        None,
    ),
    s("node_status", "received_at", Stamper::Db, &[], None),
    s("drives", "period_until", Stamper::Calendar, &[], None),
    s("drives", "lockdown_at", Stamper::Calendar, &[], None),
    s(
        "drives",
        "lockdown_pending_until",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("drives", "ban_until", Stamper::Calendar, &[], None),
    s("drives", "ban_locked_at", Stamper::Worker, &[], None),
    s("drives", "created_at", Stamper::Calendar, &[], None),
    s("drives", "deleted_at", Stamper::Calendar, &[], None),
    s("drive_tokens", "created_at", Stamper::Calendar, &[], None),
    s("drive_tokens", "last_used_at", Stamper::Calendar, &[], None),
    s("drive_tokens", "revoked_at", Stamper::Calendar, &[], None),
    s("recovery_keys", "created_at", Stamper::Calendar, &[], None),
    s("drive_claims", "until", Stamper::Calendar, &[], None),
    s("drive_members", "added_at", Stamper::Calendar, &[], None),
    s("drive_members", "removed_at", Stamper::Calendar, &[], None),
    s("checkouts", "created_at", Stamper::Worker, &[], None),
    s("checkouts", "approved_at", Stamper::Worker, &[], None),
    s("refund_requests", "day", Stamper::Calendar, &[], None),
    s("provider_objects", "day", Stamper::Calendar, &[], None),
    s("ended_orders", "day", Stamper::Calendar, &[], None),
    s("drive_time", "until", Stamper::Calendar, &[], None),
    s("drive_time", "free_until", Stamper::Calendar, &[], None),
    s("token_issues", "day", Stamper::Calendar, &[], None),
    s("idempotent_answers", "day", Stamper::Calendar, &[], None),
    s("drive_pool", "day", Stamper::Calendar, &[], None),
    s("signup_handoff", "day", Stamper::Calendar, &[], None),
    s("issuer_keys", "year", Stamper::Calendar, &[], None),
    s("price_ladders", "created_at", Stamper::Operator, &[], None),
    s("price_changes", "created_at", Stamper::Operator, &[], None),
    s(
        "competitor_tables",
        "created_at",
        Stamper::Operator,
        &[],
        None,
    ),
    s("price_drafts", "updated_at", Stamper::Operator, &[], None),
    s("price_rates", "updated_at", Stamper::Operator, &[], None),
    s(
        "quota_usage",
        "at",
        Stamper::Node,
        &[Stamper::Worker],
        Some("received_at"),
    ),
    s("quota_usage", "received_at", Stamper::Db, &[], None),
    s("bucket_fill", "at", Stamper::Node, &[], Some("received_at")),
    s("bucket_fill", "received_at", Stamper::Db, &[], None),
    s("bucket_frozen", "at", Stamper::Node, &[], None),
    s("capacity_refusals", "day", Stamper::Calendar, &[], None),
    s("capacity_status", "at", Stamper::Worker, &[], None),
    s("lockdown_log", "at", Stamper::Worker, &[], None),
    s("drive_archives", "locked_at", Stamper::Calendar, &[], None),
    s(
        "drive_archives",
        "period_until",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("drive_archives", "keep_until", Stamper::Calendar, &[], None),
    s(
        "drive_archives",
        "exported_at",
        Stamper::Calendar,
        &[],
        None,
    ),
    s(
        "drive_archives",
        "verified_at",
        Stamper::Calendar,
        &[],
        None,
    ),
    s(
        "drive_archives",
        "released_at",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("drive_archives", "proof_at", Stamper::Calendar, &[], None),
    s(
        "drive_archives",
        "restore_requested_at",
        Stamper::Calendar,
        &[],
        None,
    ),
    s(
        "drive_archives",
        "restored_at",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("device_keys", "created_at", Stamper::Calendar, &[], None),
    s("restore_requests", "as_of", Stamper::Calendar, &[], None),
    s(
        "restore_requests",
        "requested_at",
        Stamper::Worker,
        &[Stamper::Node],
        None,
    ),
    s("restore_requests", "done_at", Stamper::Node, &[], None),
    s("restore_outcomes", "done_at", Stamper::Node, &[], None),
    s("restore_outcomes", "latched_at", Stamper::Worker, &[], None),
    s("share_grants", "created_at", Stamper::Worker, &[], None),
    s("share_grants", "accepted_at", Stamper::Worker, &[], None),
    s("share_grants", "revoked_at", Stamper::Worker, &[], None),
    s(
        "restore_announcements",
        "as_of",
        Stamper::Calendar,
        &[],
        None,
    ),
    s(
        "restore_announcements",
        "announced_at",
        Stamper::Worker,
        &[],
        None,
    ),
    s("webhook_events", "day", Stamper::Calendar, &[], None),
    s(
        "leases",
        "until",
        Stamper::Operator,
        &[Stamper::Worker],
        None,
    ),
    s(
        "leases",
        "taken_at",
        Stamper::Operator,
        &[Stamper::Worker],
        None,
    ),
    s(
        "node_boot",
        "started_at",
        Stamper::Node,
        &[Stamper::Worker],
        Some("received_at"),
    ),
    s(
        "node_boot",
        "updated_at",
        Stamper::Node,
        &[Stamper::Worker],
        Some("received_at"),
    ),
    s("node_boot", "received_at", Stamper::Db, &[], None),
    s(
        "node_logs",
        "at",
        Stamper::Node,
        &[Stamper::Db],
        Some("received_at"),
    ),
    s(
        "node_logs",
        "last_at",
        Stamper::Node,
        &[Stamper::Db],
        Some("received_at"),
    ),
    s("node_logs", "received_at", Stamper::Db, &[], None),
    s("cluster_maps", "created_at", Stamper::Operator, &[], None),
    s("map_keys", "activated_at", Stamper::Operator, &[], None),
    s("map_keys", "created_at", Stamper::Operator, &[], None),
    s("database_lists", "made_at", Stamper::Operator, &[], None),
    s("key_ends", "made_at", Stamper::Operator, &[], None),
    s("account_orders", "made_at", Stamper::Operator, &[], None),
    s("moved_databases", "closed_at", Stamper::Operator, &[], None),
    s("moved_databases", "copied_at", Stamper::Operator, &[], None),
    s("node_inventory", "reported_at", Stamper::Node, &[], None),
    s("burnin_records", "started_at", Stamper::Node, &[], None),
    s("burnin_records", "finished_at", Stamper::Node, &[], None),
    s("disk_states", "updated_at", Stamper::Node, &[], None),
    s(
        "operator_inventory",
        "updated_at",
        Stamper::Operator,
        &[],
        None,
    ),
    s("assets", "updated_at", Stamper::Operator, &[], None),
    // version 5 (ARCH31-4P): the former tax.sql's tables (days of the books) and the five new tables of the private databases
    s("books_journal", "day", Stamper::Calendar, &[], None),
    s("tax_evidence", "day", Stamper::Calendar, &[], None),
    s("tax_filings", "filed_day", Stamper::Calendar, &[], None),
    s("tax_filings", "paid_day", Stamper::Calendar, &[], None),
    s("tax_journal", "booked_day", Stamper::Calendar, &[], None),
    s("tax_journal", "day", Stamper::Calendar, &[], None),
    s("tax_settings", "day", Stamper::Calendar, &[], None),
    s("claim_reservations", "day", Stamper::Calendar, &[], None),
    s("payer_answers", "day", Stamper::Calendar, &[], None),
    s("entitlement_marks", "at", Stamper::Db, &[], None),
    s("credit_spends", "at", Stamper::Db, &[], None),
    s("mirror_outbox", "since", Stamper::Db, &[], None),
    // version 7: the closings
    s("drive_closings", "asked_at", Stamper::Calendar, &[], None),
    s("drive_closings", "erase_at", Stamper::Calendar, &[], None),
    s("drive_closings", "erased_at", Stamper::Calendar, &[], None),
    s("drive_closings", "changed_at", Stamper::Calendar, &[], None),
    // version 6: credits
    s("credit_accounts", "auto_day", Stamper::Calendar, &[], None),
    s(
        "credit_accounts",
        "counted_day",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("credit_checks", "day", Stamper::Calendar, &[], None),
    s("credit_holds", "expires_at", Stamper::Worker, &[], None),
    s("credit_journal", "day", Stamper::Calendar, &[], None),
    s("credit_methods", "day", Stamper::Calendar, &[], None),
    s("credit_refunds", "asked_day", Stamper::Calendar, &[], None),
    s(
        "credit_refunds",
        "checked_day",
        Stamper::Calendar,
        &[],
        None,
    ),
    s("credit_refunds", "busy_until", Stamper::Worker, &[], None),
    s("credit_storage", "day", Stamper::Calendar, &[], None),
    s("credit_topups", "day", Stamper::Calendar, &[], None),
    // days since 1970, not seconds
    s(
        "paid_accounts",
        "period_until",
        Stamper::Calendar,
        &[],
        None,
    ),
];

/// Whether a column's name is that of a point in time (`at`, `created_at`, `until`,
/// `period_until`, `not_after`, `expires_at`, `day`, `settled_day`, `window_start`, `as_of`, ...).
/// The schema test holds a row of [`STAMPS`] for every integer column this finds, and nothing
/// else: a name it misses is a time column nobody classified.
#[must_use]
pub fn looks_like_time(column: &str) -> bool {
    matches!(
        column,
        "at" | "until"
            | "since"
            | "not_before"
            | "not_after"
            | "day"
            | "window_start"
            | "last_run"
            | "deadline"
            | "date"
            | "as_of"
            | "year"
    ) || ["_at", "_until", "_since", "_day"]
        .iter()
        .any(|suffix| column.ends_with(suffix))
        || column.starts_with("expires")
}

/// A table as `control.sql` declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaTable {
    pub name: String,
    pub columns: Vec<SchemaColumn>,
}

/// One column: its name and its declared type, lowercase (`integer`, `text`, `blob`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaColumn {
    pub name: String,
    pub ty: String,
}

/// `sql` without its `--` comments (a `--` inside a quoted string stays).
fn strip_comments(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    for line in sql.lines() {
        let mut quoted = false;
        let bytes = line.as_bytes();
        let mut cut = line.len();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\'' => quoted = !quoted,
                b'-' if !quoted && bytes.get(i + 1) == Some(&b'-') => {
                    cut = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(line.get(..cut).unwrap_or(line));
        out.push('\n');
    }
    out
}

/// The index of the first non-blank byte of `s` at or after `i`.
fn skip_blanks(s: &str, i: usize) -> usize {
    s.get(i..)
        .map_or(s.len(), |rest| i + (rest.len() - rest.trim_start().len()))
}

/// The tables of a schema file and their columns: each `create table [if not exists] name ( ... )`,
/// its parts cut at the commas outside parentheses and quotes, a part that starts with a constraint
/// word (`primary`, `unique`, `foreign`, `check`, `constraint`) left out. Reads the form
/// the schema files have (the tests pin 106 tables over them); it is not a SQL parser.
#[must_use]
pub fn schema_tables(sql: &str) -> Vec<SchemaTable> {
    let text = strip_comments(sql);
    // ASCII lowercase keeps every byte offset of `text`
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = lower.get(pos..).and_then(|rest| rest.find("create table")) {
        let mut i = skip_blanks(&lower, pos + rel + "create table".len());
        pos = i;
        if lower
            .get(i..)
            .is_some_and(|r| r.starts_with("if not exists"))
        {
            i = skip_blanks(&lower, i + "if not exists".len());
        }
        let name_len = lower
            .get(i..)
            .and_then(|r| r.find(|c: char| c.is_whitespace() || c == '('))
            .unwrap_or(0);
        let name = lower.get(i..i + name_len).unwrap_or_default().to_string();
        i = skip_blanks(&lower, i + name_len);
        if !lower.get(i..).is_some_and(|r| r.starts_with('(')) {
            continue;
        }
        let body_from = i + 1;
        // the matching close, outside quotes
        let (mut depth, mut quoted, mut end) = (1usize, false, body_from);
        for (k, c) in text.get(body_from..).unwrap_or_default().char_indices() {
            end = body_from + k;
            match c {
                '\'' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = text.get(body_from..end).unwrap_or_default();
        pos = end;
        // the parts, cut at the commas outside parentheses and quotes
        let (mut d, mut q, mut start) = (0usize, false, 0usize);
        let mut parts = Vec::new();
        for (k, c) in body.char_indices() {
            match c {
                '\'' => q = !q,
                '(' if !q => d += 1,
                ')' if !q => d = d.saturating_sub(1),
                ',' if !q && d == 0 => {
                    parts.push(body.get(start..k).unwrap_or_default());
                    start = k + 1;
                }
                _ => {}
            }
        }
        parts.push(body.get(start..).unwrap_or_default());
        let mut columns = Vec::new();
        for part in parts {
            let mut words = part.split_whitespace();
            let (Some(col), Some(ty)) = (words.next(), words.next()) else {
                continue;
            };
            let col = col.trim_matches('"').to_ascii_lowercase();
            // `unique(a, b)` and `primary key (a)` are constraints, not columns
            if !col.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                || matches!(
                    col.as_str(),
                    "primary" | "unique" | "foreign" | "check" | "constraint"
                )
            {
                continue;
            }
            let ty: String = ty
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .collect::<String>()
                .to_ascii_lowercase();
            columns.push(SchemaColumn { name: col, ty });
        }
        out.push(SchemaTable { name, columns });
    }
    out
}

#[cfg(test)]
#[path = "tests/clock_gate_tests.rs"]
mod tests;

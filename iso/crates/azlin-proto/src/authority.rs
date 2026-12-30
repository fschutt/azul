//! Who may write which table of the control database, how a reader knows a row is genuine, and
//! what it may decide with it (RF19, class K22). The control database is written by five parties
//! (the operator, the token server, the watcher, the nodes, the daily exporter) and the only
//! statement of who may write what was three hand-kept grant lists (`NODE_READS`/`NODE_WRITES` in
//! azlin-token's upkeep.rs, `WATCHER_READS`/`WATCHER_WRITES` in watcher.rs, the export token) plus a
//! pin that derives them from the node's SQL, so the code could only widen them. Every node token
//! may write all four verbs on 20 tables, and readers decided with unsigned node-writable rows:
//! `node_status` routes new drives, `node_boot` suppressed pages (until X-AR2-A2: a boot row now explains no
//! silence unless its node signed it), `restore_requests.status` triggers the leader, `bucket_frozen`
//! authorized.
//!
//! [`TABLES`] is the policy, one row per `create table` of the schema files (`iso/schema/`: one file for each of the eight
//! databases, and `common.sql`: [`Home`] says which): the verbs each role holds today, how a reader knows the row is
//! genuine ([`Auth`]), the columns a reader acts on that the signature does not cover ([`Table::mutable_unsigned`]: the
//! goal is none), and what readers decide with a row ([`Use`]). Turso enforces grants per table and per verb, never per row
//! or per column, so the matrix states the residual instead of hiding it: an [`Auth::Advisory`]
//! table (an unsigned table a node can write) may be read only to alert and to display, and
//! each exception is an allowance that names its open register row or the owner's decision
//! ([`ADVISORY_ALLOWS`], [`UNSIGNED_ACTED_ON`], [`Basis`]) and only goes down.
//!
//! Step 1 of RF19 wrote it down as today's reality; step 2 (B30-T-SCHEMA) makes it the source: the
//! tokens of the nodes and of the watcher are minted from it ([`node_permissions`],
//! [`watcher_permissions`]) and the hand lists they came from are gone, so a grant changes here and
//! nowhere else. What the node's code does is held to it by azlin-token's
//! `rf12_pin_node_token_tables`. The narrowing of `restore_requests` for nodes to read and update
//! waits for the experiment that shows Turso refuses the other verbs ([`C04_RUN`]).

use serde_json::{json, Value};

use crate::q::Db;

/// Who writes the control database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// azctl, with the operator's full database token.
    Operator,
    /// The token server (a Worker), with a full token of its own.
    TokenServer,
    /// The watcher (a Worker), with a token for its tables only.
    Watcher,
    /// A storage node, with the minted token that reaches the nodes' tables.
    Node,
    /// The node that exports the database every day, with a read-only token of all of it.
    Exporter,
}

/// Where a table lives in the database set (planning/architecture.md 4.1). Who writes a table decides it: what a server or the
/// watcher writes is in `fleet`, `tele` or `bulk`, what a server only reads is in `ctl` or `rel`, and what no server may see is in
/// `ops`, `accounts` or `biz`. `schema_meta` and `leases` are in every database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    One(Db),
    Every,
}

/// What a role's token may do on a whole database. The verbs of [`TABLES`] are the policy WITHIN a database
/// (Turso cannot enforce them: D-C04A); this is the boundary a provider enforces, one token per database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    None,
    Read,
    ReadWrite,
}

/// Every table that does not live in `ctl`, and where it lives. A table not listed lives in `ctl`.
pub const HOMES: &[(&str, Home)] = &[
    ("assets", Home::One(Db::Ops)),
    ("authority_requests", Home::One(Db::Ops)),
    ("operator_inventory", Home::One(Db::Ops)),
    ("operator_keys", Home::One(Db::Ops)),
    ("reports", Home::One(Db::Ops)),
    ("rollout_log", Home::One(Db::Ops)),
    ("sites", Home::One(Db::Ops)),
    ("price_drafts", Home::One(Db::Ops)),
    ("price_rates", Home::One(Db::Ops)),
    ("competitor_tables", Home::One(Db::Ops)),
    ("drives", Home::One(Db::Accounts)),
    ("drive_tokens", Home::One(Db::Accounts)),
    ("drive_claims", Home::One(Db::Accounts)),
    ("drive_members", Home::One(Db::Accounts)),
    ("drive_pool", Home::One(Db::Accounts)),
    ("drive_archives", Home::One(Db::Accounts)),
    ("device_keys", Home::One(Db::Accounts)),
    ("recovery_keys", Home::One(Db::Accounts)),
    ("recovery_nonces", Home::One(Db::Accounts)),
    ("period_tokens", Home::One(Db::Accounts)),
    ("issuer_keys", Home::One(Db::Accounts)),
    ("idempotent_answers", Home::One(Db::Accounts)),
    ("lockdown_log", Home::One(Db::Accounts)),
    ("public_links", Home::One(Db::Accounts)),
    ("claim_reservations", Home::One(Db::Accounts)),
    ("entitlement_marks", Home::One(Db::Accounts)),
    ("mirror_outbox", Home::One(Db::Accounts)),
    ("checkouts", Home::One(Db::Biz)),
    ("refund_requests", Home::One(Db::Biz)),
    ("provider_objects", Home::One(Db::Biz)),
    ("ended_orders", Home::One(Db::Biz)),
    ("drive_time", Home::One(Db::Accounts)),
    ("payment_events", Home::One(Db::Biz)),
    ("payment_fx", Home::One(Db::Biz)),
    ("vouchers", Home::One(Db::Biz)),
    ("webhook_events", Home::One(Db::Biz)),
    ("capacity_refusals", Home::One(Db::Biz)),
    ("signup_handoff", Home::One(Db::Biz)),
    ("token_issues", Home::One(Db::Biz)),
    ("tax_evidence", Home::One(Db::Biz)),
    ("tax_journal", Home::One(Db::Biz)),
    ("tax_filings", Home::One(Db::Biz)),
    ("tax_settings", Home::One(Db::Biz)),
    ("books_journal", Home::One(Db::Biz)),
    ("payer_answers", Home::One(Db::Biz)),
    ("credit_spends", Home::One(Db::Biz)),
    ("issued_months", Home::One(Db::Accounts)),
    ("paid_accounts", Home::One(Db::Accounts)),
    ("drive_closings", Home::One(Db::Accounts)),
    ("spent_tokens", Home::One(Db::Biz)),
    ("credit_accounts", Home::One(Db::Accounts)),
    ("credit_devices", Home::One(Db::Accounts)),
    ("credit_journal", Home::One(Db::Accounts)),
    ("credit_holds", Home::One(Db::Accounts)),
    ("credit_storage", Home::One(Db::Accounts)),
    ("credit_checks", Home::One(Db::Accounts)),
    ("credit_topups", Home::One(Db::Biz)),
    ("credit_refunds", Home::One(Db::Biz)),
    ("credit_methods", Home::One(Db::Biz)),
    ("credit_marks", Home::One(Db::Biz)),
    ("releases", Home::One(Db::Rel)),
    ("release_blobs", Home::One(Db::Rel)),
    ("hw_profiles", Home::One(Db::Rel)),
    ("images", Home::One(Db::Rel)),
    ("image_sigs", Home::One(Db::Rel)),
    ("image_profiles", Home::One(Db::Rel)),
    ("image_approvals", Home::One(Db::Rel)),
    ("approver_sets", Home::One(Db::Rel)),
    ("tls_requests", Home::One(Db::Fleet)),
    ("quota_usage", Home::One(Db::Fleet)),
    ("bucket_fill", Home::One(Db::Fleet)),
    ("bucket_frozen", Home::One(Db::Fleet)),
    ("node_inventory", Home::One(Db::Fleet)),
    ("burnin_records", Home::One(Db::Fleet)),
    ("disk_states", Home::One(Db::Fleet)),
    ("restore_requests", Home::One(Db::Fleet)),
    ("node_status", Home::One(Db::Tele)),
    ("node_events", Home::One(Db::Tele)),
    ("disk_health", Home::One(Db::Tele)),
    ("disk_health_daily", Home::One(Db::Tele)),
    ("event_rollups", Home::One(Db::Tele)),
    ("stats_rollups", Home::One(Db::Tele)),
    ("block_stats", Home::One(Db::Tele)),
    ("canary_runs", Home::One(Db::Tele)),
    ("service_status", Home::One(Db::Tele)),
    ("capacity_status", Home::One(Db::Tele)),
    ("client_error_rollups", Home::One(Db::Tele)),
    ("pages", Home::One(Db::Tele)),
    ("alert_mutes", Home::One(Db::Tele)),
    ("alert_silences", Home::One(Db::Tele)),
    ("alert_marks", Home::One(Db::Tele)),
    ("ct_certs", Home::One(Db::Tele)),
    ("ct_state", Home::One(Db::Tele)),
    ("node_boot", Home::One(Db::Bulk)),
    ("node_logs", Home::One(Db::Bulk)),
    ("event_archives", Home::One(Db::Bulk)),
    ("cold_bundles", Home::One(Db::Bulk)),
    ("cold_bundle_bodies", Home::One(Db::Bulk)),
    ("schema_meta", Home::Every),
    ("leases", Home::Every),
];

/// The home of `table`: [`HOMES`], else `ctl`.
#[must_use]
pub const fn home_of(table: &str) -> Home {
    let mut i = 0;
    while i < HOMES.len() {
        if crate::q::str_eq(HOMES[i].0, table) {
            return HOMES[i].1;
        }
        i += 1;
    }
    Home::One(Db::Ctl)
}

/// The databases whose tables `sql` names, each once, in order of appearance: `Every` tables (`schema_meta`, `leases`) and names the
/// matrix does not list (a node's own SQLite tables, a test's) count for none, so a statement over those alone names no database and
/// goes to any. The one answer to "which database does this statement go to" (ARCH29 9.12.3): the guard of a `Handle`, the registry
/// and the source gates ask it, and a statement that gives more than one is a cross-database statement.
#[must_use]
pub fn databases_of(sql: &str) -> Vec<Db> {
    let mut out = Vec::new();
    for name in crate::hrana::tables_of(sql) {
        if table(&name).is_none() {
            continue;
        }
        if let Home::One(db) = home_of(&name) {
            if !out.contains(&db) {
                out.push(db);
            }
        }
    }
    out
}

/// Who holds a token for which database and what it may do there (planning/architecture.md 4.1, the token table). A provider
/// gives a token for a whole database, so what a role may do with a table cannot be more than what its token may do with the
/// database (a test holds [`TABLES`] to this list).
///
/// A server and the export node hold none for `ops`, `accounts` and `biz`, and never will: that a server cannot open money,
/// drives, tax or keys is the absence of those rows. AzCtl holds read-write on every database until the operator commands about
/// money are requests to the payments service; the token server holds `accounts` and `biz` as the payments service.
pub const TOKENS: &[(Role, Db, Access)] = &[
    (Role::Node, Db::Ctl, Access::Read),
    (Role::Node, Db::Rel, Access::Read),
    (Role::Node, Db::Fleet, Access::ReadWrite),
    (Role::Node, Db::Tele, Access::ReadWrite),
    (Role::Node, Db::Bulk, Access::ReadWrite),
    (Role::Exporter, Db::Ctl, Access::Read),
    (Role::Watcher, Db::Ctl, Access::Read),
    (Role::Watcher, Db::Tele, Access::ReadWrite),
    (Role::Watcher, Db::Bulk, Access::Read),
    (Role::TokenServer, Db::Ctl, Access::ReadWrite),
    (Role::TokenServer, Db::Fleet, Access::ReadWrite),
    (Role::TokenServer, Db::Tele, Access::ReadWrite),
    (Role::TokenServer, Db::Bulk, Access::ReadWrite),
    (Role::TokenServer, Db::Accounts, Access::ReadWrite),
    (Role::TokenServer, Db::Biz, Access::ReadWrite),
    (Role::Operator, Db::Ctl, Access::ReadWrite),
    (Role::Operator, Db::Rel, Access::ReadWrite),
    (Role::Operator, Db::Ops, Access::ReadWrite),
    (Role::Operator, Db::Accounts, Access::ReadWrite),
    (Role::Operator, Db::Biz, Access::ReadWrite),
    (Role::Operator, Db::Fleet, Access::ReadWrite),
    (Role::Operator, Db::Tele, Access::ReadWrite),
    (Role::Operator, Db::Bulk, Access::ReadWrite),
];

/// What `role` may do on `db` ([`TOKENS`]); none for a pair that is not listed.
#[must_use]
pub fn access(role: Role, db: Db) -> Access {
    TOKENS
        .iter()
        .find(|(r, d, _)| *r == role && *d == db)
        .map_or(Access::None, |(_, _, a)| *a)
}

/// A set of verbs on a table: Turso's four, `data_read`, `data_add`, `data_update`, `data_delete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verb(u8);

impl Verb {
    pub const NONE: Verb = Verb(0);
    pub const READ: Verb = Verb(1);
    pub const ADD: Verb = Verb(2);
    pub const UPDATE: Verb = Verb(4);
    pub const DELETE: Verb = Verb(8);
    pub const ALL: Verb = Verb(15);

    /// Both sets together.
    #[must_use]
    pub const fn with(self, other: Verb) -> Verb {
        Verb(self.0 | other.0)
    }

    /// Whether every verb of `other` is in this set.
    #[must_use]
    pub const fn has(self, other: Verb) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether the set changes data (anything but a read).
    #[must_use]
    pub const fn writes(self) -> bool {
        self.0 & (Verb::ADD.0 | Verb::UPDATE.0 | Verb::DELETE.0) != 0
    }

    /// Turso's names of the verbs in the set, in the order of its permission bodies.
    #[must_use]
    pub fn actions(self) -> Vec<&'static str> {
        [
            (Verb::READ, "data_read"),
            (Verb::ADD, "data_add"),
            (Verb::UPDATE, "data_update"),
            (Verb::DELETE, "data_delete"),
        ]
        .into_iter()
        .filter(|(v, _)| self.has(*v))
        .map(|(_, name)| name)
        .collect()
    }
}

/// How a reader knows a row is genuine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Auth {
    /// A token-master generation signs the row ([`crate::rowsig`]), with a version inside the
    /// message when the row can be replayed.
    MasterSigned,
    /// A MAC of the token master (the drive side's rows).
    MasterMac,
    /// The node's own key signs the row (`NodeSigned<T>`; the four hand copies of that pattern are
    /// `node_inventory`, `burnin_records`, `disk_states`, `tls_requests`).
    NodeSigned,
    /// No signature of its own, but the content is checked against a signed row (`block_keys`: the
    /// unsealed key must match the signed `blocks.box_pubkey`; `release_blobs`: the chunk hashes
    /// are in the signed manifest; `images`: the release key's signatures and the phones'
    /// approvals).
    BoundBySigned,
    /// A trigger refuses update and delete (`rollout_log`, `master_generations`,
    /// `approver_sets`).
    AppendOnly,
    /// Only the operator-side roles write it: no node holds a verb that changes it.
    RoleOnly,
    /// A node can write any row of it and nothing vouches for the row: whoever may write the table
    /// may write any row of it.
    Advisory,
}

/// What a reader decides with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Use {
    /// Whether something is permitted: a write, a key, a restore, a bucket's quota.
    Authorize,
    /// Where something goes: which block gets a new drive, which nodes a client is told.
    Route,
    /// Whether a notice is not sent: a boot row that explains a silence.
    Suppress,
    /// What is charged, credited or sold.
    Money,
    /// Whether a page opens.
    Alert,
    /// What is shown to a person.
    Display,
}

/// One table of the control database.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    pub name: &'static str,
    /// The verbs each role holds on it today. A role not listed holds none.
    pub grants: &'static [(Role, Verb)],
    pub auth: Auth,
    /// The columns a reader acts on that the signature does not cover. The goal is none.
    pub mutable_unsigned: &'static [&'static str],
    pub uses: &'static [Use],
    /// Which database it lives in ([`HOMES`]).
    pub home: Home,
}

impl Table {
    /// The verbs `role` holds on the table.
    #[must_use]
    pub fn verbs(&self, role: Role) -> Verb {
        self.grants
            .iter()
            .find(|(r, _)| *r == role)
            .map_or(Verb::NONE, |(_, v)| *v)
    }
}

const fn row(
    name: &'static str,
    grants: &'static [(Role, Verb)],
    auth: Auth,
    mutable_unsigned: &'static [&'static str],
    uses: &'static [Use],
) -> Table {
    Table {
        name,
        grants,
        auth,
        mutable_unsigned,
        uses,
        home: home_of(name),
    }
}

// The operator and the token server hold every verb on every table, the exporter reads every table;
// what differs is the node's and the watcher's.
macro_rules! grants {
    ($node:expr, $watcher:expr) => {
        &[
            (Role::Operator, Verb::ALL),
            (Role::TokenServer, Verb::ALL),
            (Role::Exporter, Verb::READ),
            (Role::Node, $node),
            (Role::Watcher, $watcher),
        ]
    };
}

const GRANTS_NONE_NONE: &[(Role, Verb)] = grants!(Verb::NONE, Verb::NONE);
const GRANTS_NONE_READ: &[(Role, Verb)] = grants!(Verb::NONE, Verb::READ);
const GRANTS_NONE_ALL: &[(Role, Verb)] = grants!(Verb::NONE, Verb::ALL);
const GRANTS_READ_NONE: &[(Role, Verb)] = grants!(Verb::READ, Verb::NONE);
const GRANTS_READ_READ: &[(Role, Verb)] = grants!(Verb::READ, Verb::READ);
const GRANTS_ALL_NONE: &[(Role, Verb)] = grants!(Verb::ALL, Verb::NONE);
const GRANTS_ALL_READ: &[(Role, Verb)] = grants!(Verb::ALL, Verb::READ);
const GRANTS_UPDATE_NONE: &[(Role, Verb)] = grants!(Verb::READ.with(Verb::UPDATE), Verb::NONE);

/// Whether the experiment ARCH28 E1 (C04, decision Q38) has been run on a Turso database and showed
/// that a token that holds `data_read` and `data_update` on a table is refused an `insert`, a `delete`,
/// an `insert or replace` and an `on conflict do update`. The node's code needs `restore_requests`
/// only to read and to update (`azlin-token`'s `x_ar2_a3_the_node_never_adds_or_deletes_restore_requests`
/// holds it to that), so the grant could be narrowed - but a narrowing nobody has seen enforced is a
/// policy, not a protection, and the matrix is not to say more than Turso does. `false`: a node's token
/// keeps all four verbs on it (X-AR2-A3, status NEEDS-RUN: the owner's Turso account is the input).
/// Set it to `true` only with the run's evidence in the commit; the grant, the minted body and
/// the tests follow from this one constant. The run is written as an ignored test
/// (`azctl`'s `c04_turso_refuses_the_verbs_a_token_does_not_hold`).
pub const C04_RUN: bool = false;

/// What a node's token holds on `restore_requests`: read and update once [`C04_RUN`], else all four.
const GRANTS_RESTORE_REQUESTS: &[(Role, Verb)] = if C04_RUN {
    GRANTS_UPDATE_NONE
} else {
    GRANTS_ALL_NONE
};

/// Why the matrix allows what it states is not yet as strong as it should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// A register row that is still open (OPEN, PARTIAL, NEEDS-RUN, OWNER or PARKED): the allowance
    /// is a debt, and the commit that closes the row deletes it. `authority_gate_tests` reads
    /// `notes/audits/closeout-2026-11/ISSUES.tsv`: an id that is not there, or is FIXED or a
    /// duplicate, fails the gate (REVIEW28-delta X-DELTA-NODE-DATA-2: four allowances stayed listed
    /// beside rows the register called FIXED).
    Open(&'static str),
    /// An owner's decision (ARCH28 section 5, `Qn`) that the residual stays: policy, not a debt.
    Decided(&'static str),
}

/// One thing the matrix allows although it is not the goal: an unsigned table a node writes that is
/// read for more than alerting and display ([`ADVISORY_ALLOWS`]), or an unsigned column a reader
/// acts on ([`UNSIGNED_ACTED_ON`]).
#[derive(Debug, Clone, Copy)]
pub struct Allow {
    pub table: &'static str,
    /// The use of an Advisory table that is allowed; none for an unsigned column.
    pub used: Option<Use>,
    pub basis: Basis,
    /// What the reader does, in a sentence.
    pub why: &'static str,
}

/// The unsigned, node-writable tables that readers decide with beyond alerting and display, and
/// what ends each (RF19, RF18, RF21, RF35). The set of such rows in [`TABLES`] is exactly this
/// list, and it only goes down; a [`Basis::Open`] row leaves it with its finding.
pub const ADVISORY_ALLOWS: &[Allow] = &[
    Allow {
        table: "node_status",
        used: Some(Use::Route),
        basis: Basis::Decided("Q9"),
        why: "pick_block and node_list route on a node's report: it stays Advisory (no node signing now), and they read only a report younger than HEARTBEAT_DOWN and clamp disk_used to disk_total (X-AR2-A1, closed by B30-T-LIFE)",
    },
    // `node_boot` left this list with X-AR2-A2: an unsigned boot row explains no silence any more
    // (alerts::explains_silence takes a nodesig::VerifiedBoot); it opens pages (an alert), nothing more.
    // What it was in the list for under this table's name was never the boot rows' use: the Suppress use of
    // `node_events` is the newest `backup_export` info row of any node, which keeps `backup-stale` from
    // opening (watcher.rs `turso_export_at`), and a node token can insert one (X-DELTA-SCHEMA-MONEY2-27).
    Allow {
        table: "node_events",
        used: Some(Use::Suppress),
        basis: Basis::Open("X-DELTA-SCHEMA-MONEY2-27"),
        why: "the newest `backup_export` info row of any node keeps `backup-stale` (no off-site export of the control database for 26 hours) from opening, and a node token can insert one: the export node is to sign its success mark as a NodeSigned row the watcher verifies",
    },
];

/// The tables with a column a reader acts on that no signature covers. Exactly the tables of
/// [`TABLES`] whose `mutable_unsigned` is not empty; it only goes down.
pub const UNSIGNED_ACTED_ON: &[Allow] = &[
    // ARCH31-4R (ARCH29 9.11): the leader's report (status, done_at, objects, error) is signed by its node key (report_node,
    // report_sig) and the token server's tick latches the first verified terminal report into `restore_outcomes`, which a token
    // master signs: the poll, the cap and the leader read that latch and never the word (X-AR2-A4 for the word route,
    // X-DELTA-OFFSITE6-1). What is left is the table's writability.
    Allow {
        table: "restore_requests",
        used: None,
        basis: Basis::Open("X-AR2-A3"),
        why: "a node token holds all four verbs on this table (Turso grants per table and verb, never per column, and on Turso Cloud not even per table): \
it can delete or replace a restore row, add rows of any shape SQLite stores, and write the leader's report columns (status, done_at, objects, error, report_node, report_sig: `mutable_unsigned`) beside a signed request. \
After ARCH31-4R no reader ACTS on those columns unverified: the token server's poll answers the furthest report whose node signature verifies (the latch `restore_outcomes`, signed by a token master, written by the token server's tick; the poll writes nothing), its cap counts the requests no latched end covers, and the leader decides by its own replica and that latch (`restore_latch::decide`), reading the table through one page statement whose work does not grow with what the table holds and whose keys are the signed id and stamp. \
What stays until the split by writer and S43's signed restore record: a node token can delete a request before the leader's first read (it then never runs, the customer's poll says unknown and the operator is not told), delay a request's start by keeping rows in front of the leader's cursor (J well-formed rows newer than it delay it by ceil(J / 200) rounds of three seconds, so keeping it out of the hour of the leader's reach takes 240,000 rows written once; a stall that never ends needs one statement of 200 rows every round and a way to see where the cursor is; the leader tells at most twenty such rows by name a round and the token server's tick pages the request), shut one drive's cap for an hour with more than 100 junk rows naming its bucket, and delete a latch row (healed from the evidence while it stays); a node KEY, not a token, can latch a false `done`. X-DELTA-OFFSITE8B-4 stays PARTIAL for that reason.",
    },
    // Version 7: the seal of a checkout covers the order, then what it may take. Its status and its count of issued months change without
    // the seal: a status that says "paid" is worth nothing without the sale's seal, and the count and a payment that was taken back are
    // noted a second time in `accounts` (azlin_token::money_seal).
    Allow {
        table: "checkouts",
        used: None,
        basis: Basis::Open("X-DELTA-MONEY2-4"),
        why: "the token server gives months for the sale's seal only, and takes the larger of the two counts of issued months",
    },
    // Its seal covers the code and what it is worth. Whether it was spent is noted a second time in `accounts`.
    Allow {
        table: "vouchers",
        used: None,
        basis: Basis::Open("X-DELTA-MONEY2-4"),
        why: "the token server refuses a voucher whose second note says that it was spent, whatever `redeemed` says",
    },
];

/// Every table of the schema files, with what the roles hold on it today.
pub const TABLES: &[Table] = &[
    row(
        "blocks",
        GRANTS_READ_READ,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize, Use::Route],
    ),
    row(
        "nodes",
        GRANTS_READ_READ,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize, Use::Route],
    ),
    row(
        "sites",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Route, Use::Display],
    ),
    row(
        "block_keys",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "buckets",
        GRANTS_READ_READ,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize, Use::Route],
    ),
    row(
        "block_secrets",
        GRANTS_READ_READ,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "master_generations",
        GRANTS_READ_NONE,
        Auth::AppendOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "revocations",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "access_keys",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "tls_certs",
        GRANTS_READ_READ,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "tls_domain_certs",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "tls_requests",
        GRANTS_ALL_NONE,
        Auth::NodeSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "tls_node_certs",
        GRANTS_READ_READ,
        Auth::BoundBySigned,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "acme_orders",
        GRANTS_NONE_READ,
        Auth::RoleOnly,
        &[],
        &[Use::Alert],
    ),
    row(
        "node_tokens",
        GRANTS_READ_READ,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "export_tokens",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "releases",
        GRANTS_NONE_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "ct_certs",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "ct_state",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Alert],
    ),
    row(
        "release_blobs",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "hw_profiles",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Route, Use::Display],
    ),
    row(
        "images",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "image_sigs",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "image_profiles",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Route],
    ),
    row(
        "image_approvals",
        GRANTS_READ_NONE,
        Auth::BoundBySigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "approver_sets",
        GRANTS_READ_NONE,
        Auth::AppendOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "public_links",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize, Use::Display],
    ),
    row(
        "link_blocks",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "reports",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "node_events",
        GRANTS_ALL_READ,
        Auth::Advisory,
        &[],
        &[Use::Alert, Use::Suppress, Use::Display],
    ),
    row(
        "disk_health",
        GRANTS_ALL_READ,
        Auth::Advisory,
        &[],
        &[Use::Alert],
    ),
    row(
        "event_rollups",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "stats_rollups",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "block_stats",
        GRANTS_ALL_READ,
        Auth::Advisory,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "disk_health_daily",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "event_archives",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "cold_bundles",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "cold_bundle_bodies",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "pages",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "alert_mutes",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Suppress],
    ),
    row(
        "alert_silences",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Suppress],
    ),
    row(
        "alert_marks",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Alert],
    ),
    row(
        "service_status",
        GRANTS_NONE_ALL,
        Auth::RoleOnly,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "canary_runs",
        GRANTS_ALL_READ,
        Auth::Advisory,
        &[],
        &[Use::Alert],
    ),
    row(
        "authority_requests",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "payment_events",
        GRANTS_NONE_READ,
        Auth::RoleOnly,
        &[],
        &[Use::Money, Use::Alert],
    ),
    row(
        "payment_fx",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "vouchers",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &["channel", "redeemed", "voided"],
        &[Use::Money],
    ),
    row(
        "schema_meta",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "rollout_log",
        GRANTS_NONE_NONE,
        Auth::AppendOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "operator_keys",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "node_status",
        GRANTS_ALL_READ,
        Auth::Advisory,
        &[],
        &[Use::Route, Use::Alert, Use::Display],
    ),
    row(
        "node_config",
        GRANTS_READ_READ,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    // WO-1: the entitlement (tier, quota, status, period_until) carries a MAC with the row's
    // version (rowsig::drive_msg); the token server reads it only as that vouches for it and its
    // tick reads the whole table against it (token/drives/entitlement.rs)
    row(
        "drives",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize, Use::Money],
    ),
    row(
        "drive_tokens",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "recovery_nonces",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "recovery_keys",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "drive_claims",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "drive_members",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "checkouts",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[
            "vat_country",
            "vat_rate_permille",
            "status",
            "created_at",
            "tokens_issued",
            "provider_ref",
            "mandate_ref",
            "business_vat_id",
            "claim_key",
            "ladder_version",
            "renewed_by",
            "provider_method",
            "provider_session",
            "recurring_ended",
            "decline_reason",
            "decline_code",
            "decline_text",
        ],
        &[Use::Money],
    ),
    row(
        "refund_requests",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "drive_time",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "ended_orders",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "provider_objects",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "token_issues",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "idempotent_answers",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Money],
    ),
    row(
        "drive_pool",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "signup_handoff",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "period_tokens",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "issuer_keys",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Money],
    ),
    row(
        "price_ladders",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Money],
    ),
    row(
        "price_changes",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Money],
    ),
    row(
        "competitor_tables",
        GRANTS_NONE_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Money],
    ),
    row(
        "price_drafts",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "price_rates",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "quota_usage",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Alert],
    ),
    // the operator reads it for one drive before money goes back
    row(
        "bucket_fill",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    // The columns exist (node_id, sig), the type is nodesig::FrozenRecord, the leader signs what it
    // records and every poll is judged by nodesig::judge_frozen in Control::install (X-DELTA-SCHEMA-MONEY2-28): a node
    // counts a row only when a node of its cluster signed it, so no column a reader acts on is left
    // unsigned. What the signature does not bind is the freeze the record belongs to (the bucket's
    // row version): a genuine old row put back while the bucket is writable still verifies.
    row(
        "bucket_frozen",
        GRANTS_ALL_NONE,
        Auth::NodeSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "capacity_refusals",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "capacity_status",
        GRANTS_NONE_READ,
        Auth::RoleOnly,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "client_error_rollups",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "lockdown_log",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "drive_archives",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "device_keys",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    // the request (id, bucket, prefix, as_of, requested_at) is signed by a token master; status, done_at, objects and error are the
    // executor's report, now SIGNED by its node key (report_node, report_sig) and listed here because a node token can write them
    // (the matrix grants per table): the leader acts on none of them (restore_latch::decide reads its replica and the latch), the
    // token server's poll and cap read the latch, and azctl shows them as the node's word.
    row(
        "restore_requests",
        GRANTS_RESTORE_REQUESTS,
        Auth::MasterSigned,
        &[
            "status",
            "done_at",
            "objects",
            "error",
            "report_node",
            "report_sig",
        ],
        &[Use::Authorize],
    ),
    // ARCH31-4R: the token server's verified record of how a request ended; a token master signs every row, the leader reads it
    // (`Node: READ` is policy: a node token on Turso Cloud writes any table of ctl, the signature is what stops a forged latch).
    // The one table of ctl the token server writes until S43's signed restore record replaces it (ARCH29 9.11.7; test D5 allows it).
    row(
        "restore_outcomes",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "share_grants",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "restore_announcements",
        GRANTS_NONE_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Display],
    ),
    row(
        "webhook_events",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "leases",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize],
    ),
    row(
        "node_boot",
        GRANTS_ALL_READ,
        Auth::Advisory,
        &[],
        &[Use::Alert, Use::Display],
    ),
    row(
        "node_logs",
        GRANTS_ALL_NONE,
        Auth::Advisory,
        &[],
        &[Use::Display],
    ),
    row(
        "cluster_maps",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize, Use::Route],
    ),
    row(
        "map_keys",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    // a map key signs each, like the map
    row(
        "database_lists",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Route],
    ),
    // a map key that may sign orders signs the text
    row(
        "key_ends",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "account_orders",
        GRANTS_READ_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "moved_databases",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Route, Use::Display],
    ),
    row(
        "node_inventory",
        GRANTS_ALL_NONE,
        Auth::NodeSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "burnin_records",
        GRANTS_ALL_NONE,
        Auth::NodeSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "disk_states",
        GRANTS_ALL_NONE,
        Auth::NodeSigned,
        &[],
        &[Use::Authorize],
    ),
    row(
        "operator_inventory",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    row(
        "assets",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Display],
    ),
    // ---- version 5 (ARCH31-4P): the five tables of the former tax.sql and the five new tables of the private databases
    row(
        "tax_evidence",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "tax_journal",
        GRANTS_NONE_NONE,
        Auth::AppendOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "tax_filings",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "tax_settings",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "books_journal",
        GRANTS_NONE_NONE,
        Auth::AppendOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "claim_reservations",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "entitlement_marks",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "mirror_outbox",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "payer_answers",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_spends",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    // ---- version 7: the drives their owners close, and what was spent, noted in the other database
    row(
        "drive_closings",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "issued_months",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    // what an account of a storage has paid for: every column is under the MAC
    row(
        "paid_accounts",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Money],
    ),
    row(
        "spent_tokens",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    // ---- version 6: credits
    row(
        "credit_accounts",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_devices",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Authorize],
    ),
    row(
        "credit_journal",
        GRANTS_NONE_NONE,
        Auth::AppendOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_holds",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_storage",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_checks",
        GRANTS_NONE_NONE,
        Auth::MasterMac,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_topups",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_refunds",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_methods",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "credit_marks",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
];

/// The table called `name`.
#[must_use]
pub fn table(name: &str) -> Option<&'static Table> {
    TABLES.iter().find(|t| t.name == name)
}

/// The tables on which `role` holds exactly `verbs`, by name.
#[must_use]
pub fn tables_with(role: Role, verbs: Verb) -> Vec<&'static str> {
    TABLES
        .iter()
        .filter(|t| t.verbs(role) == verbs)
        .map(|t| t.name)
        .collect()
}

/// The body of the Turso Platform API call that mints `role`'s database token
/// (`fine_grained_permissions`: one rule per set of verbs, the tables sorted), generated from
/// [`TABLES`]; none for the roles whose token is not a restricted one (the operator and the token
/// server hold the database's full token, the exporter's is minted `read-only`).
#[must_use]
pub fn permissions(role: Role) -> Option<Value> {
    matches!(role, Role::Node | Role::Watcher).then(|| body(role))
}

/// A storage node's token: the tables of [`TABLES`] with a read, and the ones with all four verbs
/// (M10). Minted by azlin-token's `upkeep::mint`, and by azctl for a local environment's nodes.
#[must_use]
pub fn node_permissions() -> Value {
    body(Role::Node)
}

/// The watcher's token (ARCH27 C41): its tables only, never the drives' tokens, the payment side's
/// books or the schema. Minted at Setup's database step, and by azctl for a local environment.
#[must_use]
pub fn watcher_permissions() -> Value {
    body(Role::Watcher)
}

fn body(role: Role) -> Value {
    // one rule per set of verbs the role holds somewhere, the smaller set first: reads, then (once the
    // narrowing of `restore_requests` is allowed) read and update, then all four
    let mut sets: Vec<u8> = TABLES
        .iter()
        .map(|t| t.verbs(role).0)
        .filter(|v| *v != Verb::NONE.0)
        .collect();
    sets.sort_unstable();
    sets.dedup();
    let mut rules = Vec::new();
    for verbs in sets.into_iter().map(Verb) {
        let mut names = tables_with(role, verbs);
        names.sort_unstable();
        rules.push(json!({"t": names, "a": verbs.actions()}));
    }
    json!({ "fine_grained_permissions": rules })
}

#[cfg(test)]
#[path = "tests/authority_gate_tests.rs"]
mod tests;

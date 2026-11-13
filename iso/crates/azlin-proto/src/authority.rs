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
//! [`TABLES`] is the policy, one row per `create table` of `iso/schema/control.sql`: the verbs each
//! role holds today, how a reader knows the row is genuine ([`Auth`]), the columns a reader acts on
//! that the signature does not cover ([`Table::mutable_unsigned`]: the goal is none), and what
//! readers decide with a row ([`Use`]). Turso enforces grants per table and per verb, never per row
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
    Allow {
        table: "bucket_frozen",
        used: None,
        basis: Basis::Open("B2-6"),
        why: "the node unseals the bytes of a freeze and takes them as the cutoff of an owner's index commits, though nobody judges the row: the leader signs its rows (nodesig::frozen_insert) and the poll reads the signature, but the install is still to keep only nodesig::judge_frozen's verified rows - the signer's key comes from the cluster's signed nodes rows, which the snapshot holds for the node's own block only - and the leader is to delete and rewrite a refused row (X-AR2-A9; B30-N-NODE, B30-N-STATUS)",
    },
    // X-AR2-A4 is closed for the word while the leader reads the row, X-DELTA-NODE5-1 for an edit of a signed
    // column: the leader decides whether a signed restore request ran from its own replica
    // (restore_status::leader_next, repair.rs restore_rows), so a node's word in `status` cancels nothing it
    // reads. The sweep that reads the rows no longer saying `queued` is not blinded by junk rows (X-DELTA-OFFSITE4-1:
    // repair.rs swept_restores_stmt), by a busy leader (RestoreMemory::open_pass), by the SHAPE of a row (X-DELTA-OFFSITE5-1..-6:
    // every read of the table is typed and bounded in SQL and keeps out the rows whose signed columns are not of the shape the
    // token server writes; restore_status, tested over the matrix of every storage shape of every column, restore_matrix) or by a
    // NUMBER a node token writes (X-DELTA-OFFSITE7-1): no read pages, orders or names a row by its rowid, the one key of a row that
    // no signature covers and that a plain UPDATE changes - they stand on restore_status::key_sql, the hex of the signed id - and
    // a source gate reads the whole backend for a statement over the table that names one
    // (tests/restore_keys_gate_tests.rs). What it can be blinded by is ROWS between the pass and a request: 60,000 well-formed
    // ones written once, or 1,000 that a node token moves in front of the request again after each sweep (the price, below:
    // a key fixes the place of a signed row, not the number of rows before it; X-DELTA-OFFSITE8B-4, open). The token server's
    // poll re-verifies the row (rowsig::restore_signed) and answers `refused`,
    // never the stored word, for one whose signed columns or `sig` were edited, and the leader tells the operator once per
    // request. What is left is the word route beyond the sweep's reach, the junk the sweep's budget cannot outlast (written once,
    // or moved after each sweep) and the executor's unsigned report (below), and the cap of the token server (X-OFFSITE2-1: it
    // counts every row beyond the hundred it reads, and a finished request a node token put back to queued).
    Allow {
        table: "restore_requests",
        used: None,
        basis: Basis::Open("X-AR2-A3"),
        why: "a node token holds all four verbs on this table (Turso grants per table and verb, never per column, and narrowing to read and update would leave the update): \
it can delete or replace a restore row, add rows of its own of any shape SQLite stores (a BLOB or a NULL in `id`, which is no `not null`; a REAL or 9e999 in an integer column; a megabyte in a text one), \
put a finished one back to queued, renumber a row (the `rowid` is no column of the schema and no signature covers it) and edit a signed column or the sig together with a word. \
Every read of the table - the leader's queue and sweep, the token server's cap, poll and tick, the key rotation, azctl - selects only columns typed, bounded and lossless in SQL (a value out of shape reads as NULL, a text is the hex of its bytes so that a text that is no UTF-8, which SQL cannot tell from one that is, never reaches the control database's JSON, a status is whole or no word; the leader selects seven columns and never the report) \
and keeps out the rows whose five signed columns are not of the shape the token server writes (a text id of 1 to 64 bytes, a text bucket and prefix of at most 64 and 1,024 bytes, integer as_of and requested_at); \
the same shape is read in Rust strictly, so a BLOB prefix is never the signed empty prefix of a whole-drive request and a text that is no UTF-8 is no request. \
No read pages, orders or names a row by a number a node token can reassign (X-DELTA-OFFSITE7-1): the key of a row is the hex of its id (restore_status::key_sql), which the token server signs and which is unique, \
so the order (requested_at, key) is total and where a SIGNED row stands against the end of a page is fixed by its signed columns (the rows before it are the node token's own: see the price below). \
The sweep's cursor, the look at older requests, the key rotation's and the tick's pages, the tick's delete, the cap's guard and the leader's refusal of a row that does not read (by the bytes of its id, through the primary key) all stand on it; \
the one statement that names a rowid selects and deletes in the same statement. \
A source gate reads the whole backend for a statement over this table that names a rowid, and the tests run every reader over a table that a node token changes between two reads: every edit of every column of the matrix (the rowid and the signed columns included), a row replaced, rows inserted and deleted, a leader that takes over. \
A page of 200 rows is about 115 KB for requests of the usual size and at most about 0.53 MB whatever the table holds (every text as long as the shape lets it be: two characters a byte), against the 10,000,000 bytes the control database answers; \
and a test plants 250 junk rows of each of 74 shapes of the eleven columns (the ten of the table and its rowid; twelve rows of a megabyte each for a shape that is fat) beside a request a node put to done and one still queued: no read fails, none is larger than 400 KB, the sweep works the first and the queue the second. \
The leader runs only a row whose signature checks and decides what ran from its own replica, so a node's word cancels nothing as long as the leader reads the row: it reads the queue every three seconds and, every minute, the rows that no longer say queued - made within the last hour, and, for a leader that has led without a break since its last sweep (one large restore keeps the loop for hours), within the hour plus the time it did not sweep, never longer than the age after which a request is refused. \
The sweep reads that window a page of 200 rows at a time, five pages a sweep, a pass going on from sweep to sweep unless one round began more than a minute after the one before it (so a slow control database does not shorten it), and only rows with the whole shape (a signature's length of text and an integer stamp not past the database's clock by five minutes besides), so a junk row of any other shape costs the leader nothing and one of that shape costs one failed check of the thousand a sweep reads. \
The queue and the sweep are two reads, each told on its own when it fails five minutes in a row, and neither stops the other. \
A row that does not verify is refused when it says queued or a word nobody ends a request with (written only while it says that word, never over an end, twenty a round) and told otherwise, twenty names a round and the rest in one event; \
a queued row that does not read as a request at all (a text that is no UTF-8 in its id or prefix, which SQL cannot tell) is refused by the bytes of its id, within the queue's twenty rows a round; \
the rows no read can select are counted in one event, never named; the cap lists the rows it found unsigned by their key. \
For an edited row the token server's poll answers refused ('this request could not be verified: look at the drive before you ask again'), never the stored word. \
The token server's tick drops, in batches of 1,000 rows and five batches of each kind a tick (a flood of 100,000 rows takes twenty ticks, and the rest is told), rows whose columns have no shape or whose stamp lies past the clock at the delete by five minutes, rows that wait with no signature of the shape an hour after they were written, rows that wait and that no token master the server holds signed an hour after they were written (it checks the signature, 2,500 rows a tick), and what ended after 30 days or has not ended after seven. \
Still open: a request a node put to done that no leader read within its reach - a leaderless stretch of more than an hour (a leader that has just taken over starts at the hour: its replica is the only witness of what the group applied, and a longer reach would run again a restore a rebuilt group never saw) - is not run, and the poll answers its stored word, done; \
since X-DELTA-OFFSITE5-4 the leader's first sweep reads the requests of the last six days outside its hour that say they ended and tells, in one event, the ones its replica never applied, but runs none; \
a request is hidden from the sweep by the rows between the pass's cursor and itself in the order the sweep reads (newer, or of its own stamp with a greater id), and only by those: the place of a signed request in that order is fixed by its signed columns, the rows before it are the node token's - it writes them and it moves the ones it wrote. A sweep reads 1,000 rows (five pages of 200) and its hour holds 60 sweeps. \
A node token that writes rows ONCE needs 60,000 well-formed ones (a signature's length of garbage, a word that ended, a stamp from the request's own up to the database's clock) in front of the request, by one statement (an insert from a recursive select: 0.14 s and 11 MB for the 60,000 on SQLite 3.43.2), to keep it out of every sweep of its hour, and 59,999 do not: a request with n rows in front of it is first read by sweep number ceil((n + 1) / 1,000) (a test runs the pass over both numbers: the sixtieth sweep reads the request, the sixty-first when there are 60,000). \
A node token that writes AGAIN between two sweeps needs 1,000: after each sweep it takes the junk the sweep read to a stamp behind the cursor and in front of the request, and the next sweep reads the same thousand rows again; one UPDATE statement after each sweep does it (`update restore_requests set requested_at = requested_at - 1 where ..`: 13 ms for 1,000 rows on SQLite 3.43.2), and the pass reaches the request in none of the sixty sweeps of its hour (a test runs it: sixty-one sweeps and a move after each; the same thousand rows left where they are, the second sweep reads the request). The key of a row does not cure this: it fixes where a signed row stands, never how many rows the node token puts before it. \
Nothing clears the rows inside that hour: the leader refuses at most twenty rows of an odd word a round and the tick drops a row that waits an hour after it was written, but a row that says done is kept 30 days and leaves the sweep's window only after an hour. \
The junk is told once (a page, twenty ids by name a round, the rest in one event) and the request is not named, and the poll answers its stored word, done. \
The word comes first: a request that still says queued when the leader's queue is read, every three seconds, is run by the queue whatever the sweep reads, so a node token has to put it to done in those three seconds or while the leader is inside a long restore. \
The price assumes the leader's rounds are on time (a round that begins more than a minute after the one before it, as after a restore that holds the loop, starts the pass again from the top). \
With the experiment C04 run (X-AR2-A3: a node token loses INSERT and DELETE) the 60,000 rows written at once are gone - the rows in front of the request would have to exist, and the table holds the requests of the last 30 days - and the 1,000 moved rows are not: a node token takes any 1,000 rows of the table (each a customer's request that no longer verifies, told as such) into the window by UPDATE and moves them after each sweep, so the grant ends the one-statement flood and leaves the price at one UPDATE after each sweep wherever the table holds 1,000 other rows (the hiding ends for a table of fewer: a sweep reads its whole window); X-DELTA-OFFSITE8B-4, open: no key cures it, a table that no node token writes does; \
the database side of the sweep is not bounded by the shape (its statement visits every row of the six days: the tick's drops bound the table); \
the executor's report (status, done_at, objects, error) is an unsigned report any node token can write - it is to be a node-signed row the poll shows (RF19, B30-T-SCHEMA), after which the word route is gone, and the structural cure of the shapes is a check on the table that no writer can bypass (X-OFFSITE5-S1, B30-T-SCHEMA); \
and the cap of the token server reads the oldest 100 waiting rows of a drive's shape (WAITING_ROWS_MAX), counts the ones that verify, leaves the others it read out of the queueing guard by key and counts every row beyond the hundred whatever it is: \
103 junk rows of the shape shut the drive's restores (429, too_many_restores, said to the customer) until the tick drops them an hour after they were written, \
and a finished signed request a node token puts back to queued counts as a restore that waits until the leader reports it again (the next round, three seconds), \
so a node token that repeats the flip of three requests holds the drive at 429 for as long as it repeats it and nothing pages (X-OFFSITE2-1, open: count the rows that verify, read in pages; a denial and no loss)",
    },
];

/// Every table of `iso/schema/control.sql`, with what the roles hold on it today.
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
        Auth::RoleOnly,
        &[],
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
        Auth::RoleOnly,
        &[],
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
        Auth::RoleOnly,
        &[],
        &[Use::Money],
    ),
    row(
        "price_ladders",
        GRANTS_NONE_NONE,
        Auth::MasterSigned,
        &[],
        &[Use::Money],
    ),
    row(
        "price_changes",
        GRANTS_NONE_NONE,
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
    // The columns exist (node_id, sig), the type is nodesig::FrozenRecord, the leader signs what it
    // records and the poll reads it; the node does not judge the rows yet (nodesig::judge_frozen,
    // B30-N-NODE, B30-N-STATUS): until it does the row is a value a node reads and trusts that no
    // verified signature covers, which is what UNSIGNED_ACTED_ON says. The commit that judges them
    // empties this list and deletes the allowance (the gate fails once B2-6 is closed in the
    // register).
    row(
        "bucket_frozen",
        GRANTS_ALL_NONE,
        Auth::NodeSigned,
        &["sealed", "at"],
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
    // the request (id, bucket, prefix, as_of, requested_at) is signed; status, done_at, objects and
    // error are a report any node token can write (the matrix grants per table). The leader acts on
    // none of them (restore_status::leader_next); only the token server's cap counts `status`
    // (UNSIGNED_ACTED_ON), and it displays done_at, objects and error to the drive's members, for a
    // row whose five signed columns still verify (rowsig::restore_signed) and as `refused` otherwise.
    row(
        "restore_requests",
        GRANTS_RESTORE_REQUESTS,
        Auth::MasterSigned,
        &["status"],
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
        "token_rate_limits",
        GRANTS_NONE_NONE,
        Auth::RoleOnly,
        &[],
        &[Use::Authorize],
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

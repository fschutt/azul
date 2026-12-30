//! The columns of the registry's tables (planning/architecture.md section 5.3 "Registry: accounts,
//! members, devices"; section 5.15 R1 and R3, the schema gate; build unit S9, lane W1-S9a).
//!
//! [`REGISTRY_COLUMNS`] lists every column of every table of the rows of [`crate::rows`], one
//! [`Column`] each, built by the same declaration that declares the row's struct: a field added to
//! a row is a column added to the list (the doc-table test of S9A-01 compares the list with the
//! tables of section 5.3, and each column not in the plan is a named ADDITION with its drift row).
//!
//! The R3 gate (the integration unit S9-int, which writes the DDL) reads the list: a column that
//! holds a time is a day start unless the plan says it is exact (`reg_device.hold_until`, and the
//! key windows of the replicated key state), and no column holds an address (R1).
//!
//! [`NODE_STATE_COLUMNS`] lists the replicated key state that has no row struct: the anchors and
//! the voters (DRIFT D-5, D-3).

pub use crate::rows::REGISTRY_COLUMNS;

/// What a time column is (planning/architecture.md section 5.3: "Times are day starts (D37) except
/// where a column says otherwise").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeKind {
    /// The column holds no time (a counter, an id, a span of days).
    NotATime,
    /// The column holds a `DayStart`.
    DayStart,
    /// The column holds an exact `LeaderTime`: only where the plan says so.
    Exact,
}

/// What a column holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColumnKind {
    /// An id (account, member, device, group, credential, subject).
    Id,
    /// A public key.
    Key,
    /// A hash.
    Hash,
    /// A sealed blob the server never opens.
    Sealed,
    /// A signed structure kept verbatim.
    Signed,
    /// A word of a closed set, a bounded set of words, or a version.
    Word,
    /// A number: a counter, a size, a span of days.
    Count,
    /// A boolean.
    Flag,
    /// A time (see [`TimeKind`]).
    Time,
    /// The account policy (core fields and the bytes of the fields other units own).
    Policy,
}

/// One column of one table.
///
/// Implements planning/architecture.md section 5.3 and section 5.15 R3.
///
/// Caller: [`REGISTRY_COLUMNS`]; the doc-table tests; the schema gate of S9-int.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Column {
    /// The table (`reg_account`).
    pub table: &'static str,
    /// The column (`account_id`).
    pub name: &'static str,
    /// Whether and how the column is a time.
    pub time: TimeKind,
    /// What the column holds.
    pub holds: ColumnKind,
}

/// A column of the replicated key state: `reg_anchor` has one row per trusted key window and
/// `reg_voter` one per voter. Their times are EXACT (a key's window is a leader stamp, not a day):
/// DRIFT X-DELTA-W1S9A-12, the schema gate lists them as the exact columns it allows.
const fn node(
    table: &'static str,
    name: &'static str,
    time: TimeKind,
    holds: ColumnKind,
) -> Column {
    Column {
        table,
        name,
        time,
        holds,
    }
}

/// The columns of the replicated key state (the anchors and the voters).
pub const NODE_STATE_COLUMNS: &[Column] = &[
    node("reg_anchor", "role", TimeKind::NotATime, ColumnKind::Word),
    node(
        "reg_anchor",
        "meta_group",
        TimeKind::NotATime,
        ColumnKind::Id,
    ),
    node("reg_anchor", "public", TimeKind::NotATime, ColumnKind::Key),
    node(
        "reg_anchor",
        "not_before",
        TimeKind::Exact,
        ColumnKind::Time,
    ),
    node("reg_anchor", "not_after", TimeKind::Exact, ColumnKind::Time),
    node(
        "reg_anchor",
        "revoked_from",
        TimeKind::Exact,
        ColumnKind::Time,
    ),
    node(
        "reg_anchor",
        "map_number",
        TimeKind::NotATime,
        ColumnKind::Count,
    ),
    node(
        "reg_anchor",
        "map_hash",
        TimeKind::NotATime,
        ColumnKind::Hash,
    ),
    node("reg_voter", "voter_id", TimeKind::NotATime, ColumnKind::Id),
];

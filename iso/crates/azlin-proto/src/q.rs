//! Typed control-database reads: the kit of ARCH31-5 (ARCH29 9.10.2 B1.3), the generalisation of
//! `restore_status::Col`. A read of the control database is a `const` [`Select`] of typed, bounded
//! columns; its rows come back through [`Strict`], which has no default and no lenient accessor; a
//! value a node can write is a [`NodeWritten`] that decides nothing until a [`Verifier`] made a
//! [`Verified`] of it.
//!
//! The one door of a statement is [`Checked::new`] (ARCH31R-7): a [`Select`] is data until it is
//! checked, the assertions are inside the constructor and not beside the type, `signed` of a column is
//! generated from [`authority::TABLES`] ([`signed_of`]) and not typed, and a [`Verified`] has no door but
//! [`NodeWritten::verify`].
//!
//! What the compiler refuses (each form is a `compile_fail` doctest below, with the control that
//! imports the same names):
//!
//! - a select without a row bound (`E0063`), a worst answer over [`ANSWER_MAX`] (`E0080`), an order, a
//!   cursor or a filter on a column its writer controls (`E0080`): the writers are [`authority::TABLES`]'
//!   node grants until the control database is split by writer (ARCH31-4d), the database a table lives
//!   in after it;
//! - a node-written value where a verified one is taken (`E0308`), a [`Verified`] built by hand
//!   (`E0451`), a column the nodes write read through [`Strict::trusted`] (`E0308`).
//!
//! What stays for the registry test (`q_registry`, run by SQLite in memory, no provider; azlin-proto has
//! no SQLite - the Workers share it - so a crate that tests with one implements `q_registry::Sql`
//! over it): that the statement prepares on `control.sql` and on every older schema, that a `filter`
//! orders and limits nothing and names no column `decide_on` does not, and what each schema version
//! needs.
//!
//! One reader is converted: AzCtl's schema gate (`azctl` `ctl/schema.rs`, `found`: code the target
//! keeps). The node's token renewal (azinit `s3d/node_token.rs`) was the first leaf planned and is
//! not: the target replaces it (ARCH29 9.10.10, rule 1: no new work in code the target deletes). The
//! money family follows inside ARCH31-3 and `restore_requests` after OFFSITE8. The lenient accessors
//! of `hrana::Row` stay until each crate has moved.

use crate::authority::{self, Access, Home, Role};
use crate::hrana::{Client, ColumnError, HranaError, HttpPost, Row, Rows, Value};
use crate::outcome::Read;

/// The most bytes the control database answers in one statement (sqld's limit; OFFSITE5-2).
pub const ANSWER_MAX: u64 = 10_000_000;

/// What one value costs in Hrana's JSON beyond its payload: `{"type":"integer","value":"-9223372036854775808"}`
/// is 48 bytes, and every value counts so much, a text's hex too.
pub const VALUE_OVERHEAD: u64 = 48;

/// The eight control databases of the target architecture (`planning/architecture.md` section 4.1), one
/// kind of writer each: AzCtl writes `ctl`, `rel` and `ops`; the payments service writes `accounts` (the
/// drive side) and `biz` (the payer side), which stay apart (D37); the nodes write `fleet`, `tele` and `bulk`,
/// each only its own signed rows. A column of a database a node writes is [`NodeWritten`] when it is read.
/// Today there is ONE control database with four writers and [`authority::TABLES`] is the only record of
/// who writes what: see [`db_of`] for what it gives until the split exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Db {
    Ctl,
    Rel,
    Ops,
    Accounts,
    Biz,
    Fleet,
    Tele,
    Bulk,
}

/// Who writes a database (architecture 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// AzCtl alone: `ctl`, `rel`, `ops`.
    AzCtl,
    /// The payments service alone: `accounts`, `biz`.
    Payments,
    /// The nodes, many writers, each its own signed rows: `fleet`, `tele`, `bulk`.
    Nodes,
}

impl Db {
    /// All eight, in the order of the architecture's table.
    pub const ALL: [Db; 8] = [
        Db::Ctl,
        Db::Rel,
        Db::Ops,
        Db::Accounts,
        Db::Biz,
        Db::Fleet,
        Db::Tele,
        Db::Bulk,
    ];

    /// What a NODE's token may do on this database (planning/architecture.md 4.1; ARCH29 9.12.3): read-write on
    /// the databases whose tables carry the nodes' own signed rows, read-only on `rel`, and NOTHING on `ops`,
    /// `accounts` and `biz`, for ever. The token server's mint and the export's mint refuse a database whose scope
    /// is [`Access::None`].
    #[must_use]
    pub const fn node_scope(self) -> Access {
        match self {
            Db::Ctl | Db::Fleet | Db::Tele | Db::Bulk => Access::ReadWrite,
            Db::Rel => Access::Read,
            Db::Ops | Db::Accounts | Db::Biz => Access::None,
        }
    }

    /// Who writes it.
    #[must_use]
    pub const fn writer(self) -> Writer {
        match self {
            Db::Ctl | Db::Rel | Db::Ops => Writer::AzCtl,
            Db::Accounts | Db::Biz => Writer::Payments,
            Db::Fleet | Db::Tele | Db::Bulk => Writer::Nodes,
        }
    }

    /// Its name in the architecture (`fleet`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Db::Ctl => "ctl",
            Db::Rel => "rel",
            Db::Ops => "ops",
            Db::Accounts => "accounts",
            Db::Biz => "biz",
            Db::Fleet => "fleet",
            Db::Tele => "tele",
            Db::Bulk => "bulk",
        }
    }
}

/// How a column leaves SQL: an integer is the value when its type is integer and NULL otherwise; text
/// is the HEX of its bytes when it is text of at most `max` bytes and NULL otherwise (so that a NUL, a
/// control character or bytes that are no UTF-8 never reach the control database's JSON, which may
/// refuse an answer it cannot write); a word is the text itself when it is one of the listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Int,
    Hex { max: u32 },
    Word(&'static [&'static str]),
}

/// Which way an `order by` column runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Asc,
    Desc,
}

/// A column of a table: its type and size, where it lives and whether a signature covers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Col {
    pub table: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub db: Db,
    /// A signature or a MAC covers the column: a node that edits it breaks the row's check, and the row
    /// is told as altered, not hidden. Generated by [`signed_of`], never typed.
    pub signed: bool,
    /// The column may be NULL (read as `Option`).
    pub null: bool,
}

impl Col {
    /// A column of `table`: `db` and `signed` from the authority matrix and from nothing typed by hand
    /// (see [`db_of`] and [`signed_of`]; a table the matrix lacks fails the constant it is in).
    #[must_use]
    pub const fn new(table: &'static str, name: &'static str, kind: Kind) -> Col {
        Col {
            table,
            name,
            kind,
            db: db_of(table),
            signed: signed_of(table, name),
            null: false,
        }
    }

    /// The same column, which may be NULL.
    #[must_use]
    pub const fn nullable(self) -> Col {
        Col { null: true, ..self }
    }

    /// The row number of `table`: no signature covers it and a plain UPDATE of a writer changes it, so
    /// it is never signed (X-DELTA-OFFSITE7-1: a cursor on it is `E0080` on a node-written table).
    #[must_use]
    pub const fn rowid(table: &'static str) -> Col {
        Col::new(table, "rowid", Kind::Int)
    }

    /// The most bytes one value of the column adds to an answer.
    #[must_use]
    pub const fn worst_cell(&self) -> u64 {
        VALUE_OVERHEAD
            + match self.kind {
                Kind::Int => 20,
                Kind::Hex { max } => 2 * max as u64,
                Kind::Word(words) => longest(words),
            }
    }

    /// The column as a read takes it (see [`Kind`]): its value when it is of the column's type and
    /// size, else NULL. The table's own name qualifies it, so a column the statement renames is still
    /// the table's.
    #[must_use]
    pub fn bounded_sql(&self) -> String {
        let c = format!("{}.{}", self.table, self.name);
        match self.kind {
            Kind::Int => format!("case when typeof({c}) = 'integer' then {c} end"),
            Kind::Hex { max } => format!(
                "case when typeof({c}) = 'text' and length(cast({c} as blob)) <= {max} then hex(cast({c} as blob)) end"
            ),
            Kind::Word(words) => {
                let list: Vec<String> = words.iter().map(|w| format!("'{w}'")).collect();
                format!(
                    "case when typeof({c}) = 'text' and {c} in ({}) then {c} end",
                    list.join(", ")
                )
            }
        }
    }
}

const fn longest(words: &[&str]) -> u64 {
    let (mut i, mut most) = (0, 0);
    while i < words.len() {
        if words[i].len() > most {
            most = words[i].len();
        }
        i += 1;
    }
    most as u64
}

/// `a == b`, for a `const fn`.
pub(crate) const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The database `table` lives in: the private three from [`authority::HOMES`] (ARCH29 9.12.1, since version 5), the rest as far as [`authority::TABLES`] tells until the node databases exist
/// (architecture 4.1): the matrix records only whether a node token can write the table, so a table a node
/// can write is the first of the node databases ([`Db::Fleet`]: `tele` and `bulk` have the same writer, the
/// nodes) and any other the first of AzCtl's ([`Db::Ctl`]). What the kit's rules read is the WRITER
/// ([`Db::writer`]), which this gets right; the table-by-table list that tells `ops` from `accounts` and
/// `tele` from `fleet` is the deliverable of the split (4P, 4b) and replaces this body, not its callers.
/// Evaluated at compile time where a [`Col`] is a constant, so a table the matrix lacks is `E0080`.
#[must_use]
#[allow(
    clippy::panic,
    reason = "a table the matrix lacks fails the constant it is in (E0080): the compile error is the point"
)]
pub const fn db_of(table: &str) -> Db {
    // a table that lives in a private database (ARCH29 9.12.1: `ops`, `accounts`, `biz`), or in every one
    match authority::home_of(table) {
        Home::One(Db::Ctl) => {}
        Home::One(db) => return db,
        Home::Every => return Db::Ctl,
    }
    let mut i = 0;
    while i < authority::TABLES.len() {
        let t = &authority::TABLES[i];
        if str_eq(t.name, table) {
            let mut g = 0;
            while g < t.grants.len() {
                if let (Role::Node, verbs) = t.grants[g] {
                    if verbs.writes() {
                        return Db::Fleet;
                    }
                }
                g += 1;
            }
            return Db::Ctl;
        }
        i += 1;
    }
    panic!("a table the authority matrix does not list")
}

/// Whether a signature or a MAC covers column `name` of `table`, GENERATED from [`authority::TABLES`] and
/// never typed by hand (ARCH31R-7): the table's [`authority::Auth`] is one a key signs (`MasterSigned`,
/// `MasterMac`, `NodeSigned`) and the matrix does not list the column as one the signature leaves out
/// (`mutable_unsigned`). The row number is no column of the schema and nothing covers it; a table the
/// matrix lacks or one no key signs has no signed column.
///
/// The flag is as right as the matrix: its `restore_requests` row lists only `status` as unsigned
/// while its own comment says `done_at`, `objects` and `error` are node-written reports too, so those
/// three read as signed here until the row is completed (X-DELTA-ARCH31B-1).
#[must_use]
pub const fn signed_of(table: &str, name: &str) -> bool {
    if str_eq(name, "rowid") {
        return false;
    }
    let mut i = 0;
    while i < authority::TABLES.len() {
        let t = &authority::TABLES[i];
        if str_eq(t.name, table) {
            let by_a_key = matches!(
                t.auth,
                authority::Auth::MasterSigned
                    | authority::Auth::MasterMac
                    | authority::Auth::NodeSigned
            );
            if !by_a_key {
                return false;
            }
            let mut k = 0;
            while k < t.mutable_unsigned.len() {
                if str_eq(t.mutable_unsigned[k], name) {
                    return false;
                }
                k += 1;
            }
            return true;
        }
        i += 1;
    }
    false
}

/// A read of one table: typed columns, a filter on bound parameters, an order, a row bound.
///
/// Every field is written out: there is no default, so a select without `rows` is `E0063`. The
/// statement it stands for is [`Select::sql`]. A bare `Select` is data and nothing reads through it: what
/// [`FromRow`] and [`Entry`] take is a [`Checked`], which only [`Checked::new`] makes - and that asserts
/// (the macro [`select!`] is its sugar).
#[derive(Debug, Clone, Copy)]
pub struct Select {
    /// The columns the read takes, and nothing else.
    pub cols: &'static [Col],
    /// The table (one; a join stays a raw statement until a kit step of its own).
    pub from: &'static str,
    /// A `where` clause on `?` parameters: no order, no limit, no `rowid` ([`filter_problem`]).
    pub filter: &'static str,
    /// The columns the filter names: what the read decides on beyond its order.
    pub decide_on: &'static [Col],
    /// The order: a column and its direction, the first the most significant.
    pub order: &'static [(Col, Dir)],
    /// The most rows the read returns: its `limit`.
    pub rows: u32,
}

impl Select {
    /// The most bytes an answer holds: `rows` times the worst row.
    #[must_use]
    pub const fn worst_answer(&self) -> u64 {
        let (mut i, mut row) = (0, 0);
        while i < self.cols.len() {
            row += self.cols[i].worst_cell();
            i += 1;
        }
        row * self.rows as u64
    }

    /// Whether every column the read decides on - the filter's, the order's - is signed or lives in a
    /// database no node writes (AzCtl's or the payments service's). A cursor, an order or a filter on a column the writer controls
    /// would let it move where the read stands.
    #[must_use]
    pub const fn decides_on_signed_only(&self) -> bool {
        let mut i = 0;
        while i < self.decide_on.len() {
            if !self.decide_on[i].signed && matches!(self.decide_on[i].db.writer(), Writer::Nodes) {
                return false;
            }
            i += 1;
        }
        let mut i = 0;
        while i < self.order.len() {
            let c = &self.order[i].0;
            if !c.signed && matches!(c.db.writer(), Writer::Nodes) {
                return false;
            }
            i += 1;
        }
        true
    }

    /// Whether every column the read names lives in the database of `from`: one read, one database (ARCH29 9.12.3, 4.1). The guard of a
    /// `Handle` refuses a statement of another database before it is sent, so a select whose columns came from two would never run.
    /// [`Select::is_well_formed`] already holds every column to the table, which has one home; a column built by hand with another
    /// `db` is what this refuses.
    #[must_use]
    pub const fn is_one_database(&self) -> bool {
        let db = db_of(self.from) as u8;
        let mut i = 0;
        while i < self.cols.len() {
            if self.cols[i].db as u8 != db {
                return false;
            }
            i += 1;
        }
        let mut i = 0;
        while i < self.decide_on.len() {
            if self.decide_on[i].db as u8 != db {
                return false;
            }
            i += 1;
        }
        let mut i = 0;
        while i < self.order.len() {
            if self.order[i].0.db as u8 != db {
                return false;
            }
            i += 1;
        }
        true
    }

    /// Whether every column named is a column of `from`, there is at least one, and the read is
    /// bounded below by one row (a copied column of another table is a different statement).
    #[must_use]
    pub const fn is_well_formed(&self) -> bool {
        if self.rows == 0 || self.cols.is_empty() {
            return false;
        }
        let mut i = 0;
        while i < self.cols.len() {
            if !str_eq(self.cols[i].table, self.from) {
                return false;
            }
            i += 1;
        }
        let mut i = 0;
        while i < self.decide_on.len() {
            if !str_eq(self.decide_on[i].table, self.from) {
                return false;
            }
            i += 1;
        }
        let mut i = 0;
        while i < self.order.len() {
            if !str_eq(self.order[i].0.table, self.from) {
                return false;
            }
            i += 1;
        }
        true
    }

    /// The statement: `select <the bounded columns> from <table> [where <filter>] [order by ..] limit <rows>`.
    /// Each column is named as itself, and the order names the table's own column (a bare name would
    /// mean the output column of the same name, which is the hex or the cleaned integer).
    #[must_use]
    pub fn sql(&self) -> String {
        let cols: Vec<String> = self
            .cols
            .iter()
            .map(|c| format!("{} as {}", c.bounded_sql(), c.name))
            .collect();
        let mut sql = format!("select {} from {}", cols.join(", "), self.from);
        if !self.filter.is_empty() {
            sql.push_str(&format!(" where {}", self.filter));
        }
        if !self.order.is_empty() {
            let order: Vec<String> = self
                .order
                .iter()
                .map(|(c, d)| {
                    let dir = match d {
                        Dir::Asc => "asc",
                        Dir::Desc => "desc",
                    };
                    format!("{}.{} {dir}", c.table, c.name)
                })
                .collect();
            sql.push_str(&format!(" order by {}", order.join(", ")));
        }
        sql.push_str(&format!(" limit {}", self.rows));
        sql
    }
}

/// A [`Select`] that passed its assertions: the only thing [`FromRow::SELECT`] and [`Entry::select`] take
/// (ARCH31R-7). Its field is private and its one constructor, [`Checked::new`], is a `const fn` that
/// asserts - it reads at least one row of columns of its own table, all in one database, its worst answer is within
/// [`ANSWER_MAX`], and no column it filters or orders on is one its writer controls - so a statement
/// that breaks one is `E0080` where it is declared (`E0080` binds declarations; the registry test binds
/// the text the declaration generates), and a `Checked` built by hand is `E0451`:
///
/// ```compile_fail,E0451
/// use azlin_proto::q::{Checked, Col, Dir, Kind, Select};
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// const FAT: Select = Select {
///     cols: &[ID],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
///     rows: 5_000_000,
/// };
/// let unchecked = Checked { select: FAT };
/// ```
///
/// and a bare `Select` where a `Checked` is taken is `E0308`:
///
/// ```compile_fail,E0308
/// use azlin_proto::q::{Checked, Col, Dir, Kind, Select};
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// const BARE: Select = Select {
///     cols: &[ID],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
///     rows: 10,
/// };
/// fn read_through(_: &Checked) {}
/// read_through(&BARE);
/// ```
///
/// a select whose columns live in two databases is `E0080` (ARCH29 9.12.3: one read, one database; here a column that says it is the payments
/// service's and a table that is the payer side's):
///
/// ```compile_fail,E0080
/// use azlin_proto::q::{Checked, Col, Db, Dir, Kind, Select};
/// const ID: Col = Col::new("checkouts", "id", Kind::Hex { max: 64 });
/// const STRAY: Col = Col { db: Db::Accounts, ..ID };
/// const MIXED: Checked = Checked::new(Select {
///     cols: &[ID, STRAY],
///     from: "checkouts",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
///     rows: 10,
/// });
/// ```
///
/// and so is one that names columns of another table, which lives in another database:
///
/// ```compile_fail,E0080
/// use azlin_proto::q::{Checked, Col, Dir, Kind, Select};
/// const ID: Col = Col::new("checkouts", "id", Kind::Hex { max: 64 });
/// const DRIVE: Col = Col::new("drives", "id", Kind::Hex { max: 64 });
/// const MIXED: Checked = Checked::new(Select {
///     cols: &[ID, DRIVE],
///     from: "checkouts",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
///     rows: 10,
/// });
/// ```
///
/// The same names with the door: the select checked by [`Checked::new`] reads.
///
/// ```
/// use azlin_proto::q::{Checked, Col, Dir, Kind, Select};
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// const OK: Checked = Checked::new(Select {
///     cols: &[ID],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
///     rows: 10,
/// });
/// fn read_through(_: &Checked) {}
/// read_through(&OK);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Checked {
    select: Select,
}

impl Checked {
    /// The select, asserted. In a constant a failed assertion is `E0080` with its sentence; called at run
    /// time it panics with it.
    #[must_use]
    pub const fn new(select: Select) -> Checked {
        assert!(
            select.is_well_formed(),
            "a select reads at least one row of columns of its own table"
        );
        assert!(
            select.is_one_database(),
            "a select's columns live in one database: the database of its table"
        );
        assert!(
            select.worst_answer() <= ANSWER_MAX,
            "worst answer over the limit of the control database"
        );
        assert!(
            select.decides_on_signed_only(),
            "order, cursor or filter on a column its writer controls"
        );
        Checked { select }
    }
}

impl std::ops::Deref for Checked {
    type Target = Select;

    fn deref(&self) -> &Select {
        &self.select
    }
}

/// Why a `filter` is not one the kit takes: it orders or limits (the `Select` says how), it names a
/// `rowid` (a number a node can reassign), or it holds a second statement or a comment. `None`: it is
/// a clean `where` clause. The registry test asks it of every registered select.
#[must_use]
pub fn filter_problem(filter: &str) -> Option<&'static str> {
    let lower = filter.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    let has = |w: &str| words.contains(&w);
    if has("order") || has("group") || has("having") {
        return Some("it orders or groups: the order is the select's `order`");
    }
    if has("limit") || has("offset") {
        return Some("it limits: the bound is the select's `rows`");
    }
    if has("rowid") || has("oid") || has("_rowid_") {
        return Some("it names a rowid: a number a node can reassign");
    }
    if has("select") || has("union") || has("insert") || has("update") || has("delete") {
        return Some("it holds a second statement or a subquery");
    }
    if lower.contains(';') || lower.contains("--") || lower.contains("/*") {
        return Some("it holds a second statement or a comment");
    }
    None
}

/// Declares a [`Select`] as a [`Checked`] `const` (the sugar of [`Checked::new`], where the assertions
/// are): it reads at least one row of one table's columns, its worst answer is within [`ANSWER_MAX`], and
/// no column it filters or orders on is one its writer controls. A violation is `E0080` with the
/// sentence of the failed assertion.
///
/// ```
/// use azlin_proto::q::{Col, Dir, Kind, Select};
/// // the leader's sweep: ordered by what the token server signs, 200 rows of three columns
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// const AT: Col = Col::new("restore_requests", "requested_at", Kind::Int);
/// const PREFIX: Col = Col::new("restore_requests", "prefix", Kind::Hex { max: 1_024 });
/// azlin_proto::select!(SWEEP = Select {
///     cols: &[ID, AT, PREFIX],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(AT, Dir::Asc), (ID, Dir::Asc)],
///     rows: 200,
/// });
/// assert_eq!(SWEEP.worst_answer(), 200 * (3 * 48 + 20 + 128 + 2_048));
/// ```
///
/// An order on the row number of a table the nodes write (X-DELTA-OFFSITE7-1's cursor):
///
/// ```compile_fail,E0080
/// use azlin_proto::q::{Col, Dir, Kind, Select};
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// const AT: Col = Col::new("restore_requests", "requested_at", Kind::Int);
/// const ROWID: Col = Col::rowid("restore_requests");
/// azlin_proto::select!(SWEEP = Select {
///     cols: &[ID, AT],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(AT, Dir::Asc), (ROWID, Dir::Asc)],
///     rows: 200,
/// });
/// ```
///
/// The same order on a table no node writes is allowed (the token server and the operator write it):
///
/// ```
/// use azlin_proto::q::{Col, Dir, Kind, Select};
/// const SEALED: Col = Col::new("node_tokens", "sealed", Kind::Hex { max: 4_096 });
/// const ROWID: Col = Col::rowid("node_tokens");
/// azlin_proto::select!(LATEST = Select {
///     cols: &[SEALED],
///     from: "node_tokens",
///     filter: "",
///     decide_on: &[],
///     order: &[(ROWID, Dir::Desc)],
///     rows: 1,
/// });
/// assert!(LATEST.decides_on_signed_only());
/// ```
///
/// A page of fat rows over the control database's answer (OFFSITE5-2: 5,000 rows of an id and a
/// 1,024-byte prefix are 11 MB):
///
/// ```compile_fail,E0080
/// use azlin_proto::q::{Col, Dir, Kind, Select};
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// const PREFIX: Col = Col::new("restore_requests", "prefix", Kind::Hex { max: 1_024 });
/// azlin_proto::select!(FAT = Select {
///     cols: &[ID, PREFIX],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
///     rows: 5_000,
/// });
/// ```
///
/// A select with no row bound (a select has no default):
///
/// ```compile_fail,E0063
/// use azlin_proto::q::{Col, Dir, Kind, Select};
/// const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
/// azlin_proto::select!(NO_ROWS = Select {
///     cols: &[ID],
///     from: "restore_requests",
///     filter: "",
///     decide_on: &[],
///     order: &[(ID, Dir::Asc)],
/// });
/// ```
#[macro_export]
macro_rules! select {
    ($(#[$m:meta])* $vis:vis $n:ident = $e:expr) => {
        $(#[$m])*
        $vis const $n: $crate::q::Checked = $crate::q::Checked::new($e);
    };
}

/// A column whose writer is not a node (AzCtl or the payments service): [`Strict::trusted`] takes this and
/// nothing else, and what it reads may decide. Made by [`trusted_col!`], which checks the column's writer
/// at compile time.
#[derive(Debug, Clone, Copy)]
pub struct TrustedCol(Col);

/// A column of a database the nodes write (`fleet`, `tele`, `bulk`): [`Strict::node`] takes this and gives a
/// [`NodeWritten`], which decides nothing until a verifier made a [`Verified`] of it. Made by [`node_col!`].
#[derive(Debug, Clone, Copy)]
pub struct NodeCol(Col);

impl TrustedCol {
    /// For [`trusted_col!`]: the column, when no node writes its database; a constant of a node database is
    /// `E0080`.
    #[must_use]
    pub const fn new(col: Col) -> TrustedCol {
        assert!(
            !matches!(col.db.writer(), Writer::Nodes),
            "this column is written by nodes"
        );
        TrustedCol(col)
    }
}

impl NodeCol {
    /// For [`node_col!`]: the column, when the nodes write its database.
    #[must_use]
    pub const fn new(col: Col) -> NodeCol {
        assert!(
            matches!(col.db.writer(), Writer::Nodes),
            "this column is not written by nodes"
        );
        NodeCol(col)
    }
}

/// A [`TrustedCol`] of `$col`, checked where it stands: a column of a table nodes write is `E0080`.
///
/// ```
/// use azlin_proto::q::{Col, Kind, TrustedCol};
/// const SEALED: Col = Col::new("node_tokens", "sealed", Kind::Hex { max: 4_096 });
/// const READ: TrustedCol = azlin_proto::trusted_col!(SEALED);
/// ```
///
/// ```compile_fail,E0080
/// use azlin_proto::q::{Col, Kind, TrustedCol};
/// const STATUS: Col = Col::new("restore_requests", "as_of", Kind::Int);
/// const READ: TrustedCol = azlin_proto::trusted_col!(STATUS);
/// ```
#[macro_export]
macro_rules! trusted_col {
    ($col:expr) => {
        const { $crate::q::TrustedCol::new($col) }
    };
}

/// A [`NodeCol`] of `$col`, checked where it stands: a column of a table no node writes is `E0080`.
///
/// ```
/// use azlin_proto::q::{Col, Kind, NodeCol};
/// const AS_OF: Col = Col::new("restore_requests", "as_of", Kind::Int);
/// const READ: NodeCol = azlin_proto::node_col!(AS_OF);
/// ```
#[macro_export]
macro_rules! node_col {
    ($col:expr) => {
        const { $crate::q::NodeCol::new($col) }
    };
}

/// A value read from a column a node can write: it decides nothing. It has no `Deref`, no getter and
/// no `Clone`; the one way out is [`NodeWritten::verify`], which a sealed [`Verifier`] answers, and
/// only [`Strict::node`] makes one.
#[derive(Debug)]
pub struct NodeWritten<T>(T);

/// A value a [`Verifier`] of this crate checked. Its field is private and it has no `Clone` and no
/// `Default`: the type is the witness that the check ran, and only [`NodeWritten::verify`] makes one.
///
/// A cursor takes a verified value and nothing weaker (`E0308` for a node-written one):
///
/// ```compile_fail,E0308
/// use azlin_proto::q::{NodeWritten, Verified};
/// fn cursor_after(_at: &Verified<i64>) {}
/// # fn demo(rowid: NodeWritten<i64>) {
/// cursor_after(&rowid);
/// # }
/// ```
///
/// ```
/// use azlin_proto::q::{NodeWritten, Verified};
/// fn cursor_after(_at: &Verified<i64>) {}
/// # fn demo(signed: Verified<i64>, _unverified: NodeWritten<i64>) {
/// cursor_after(&signed);
/// # }
/// ```
///
/// and it is not built by hand (`E0451`):
///
/// ```compile_fail,E0451
/// use azlin_proto::q::Verified;
/// let forged = Verified { value: 1_i64 };
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct Verified<T> {
    value: T,
}

/// Why a node-written value did not verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the value does not verify")]
pub struct Unverified;

mod sealed {
    /// A trait only this crate implements: the owners of a signature scheme live here.
    pub trait Sealed {}
}

/// What decides that a node-written value is genuine: a signature check under a key the verifier
/// holds. Sealed: a crate cannot implement it, so no caller supplies "a closure that says yes"
/// (the second door of STRUCT4-1 and DRIVEE-1); the verifiers are `rowsig` and `nodesig` of this crate.
pub trait Verifier<T>: sealed::Sealed {
    /// Whether `value` is what the signer signed.
    fn holds(&self, value: &T) -> bool;
}

impl<T> NodeWritten<T> {
    /// The value as a [`Verified`], when `by` holds it genuine.
    ///
    /// # Errors
    /// [`Unverified`] when the verifier does not hold it; the value is gone with it (a caller that
    /// wants to say what it saw tells the row, not the value).
    pub fn verify<V: Verifier<T>>(self, by: &V) -> Result<Verified<T>, Unverified> {
        if by.holds(&self.0) {
            Ok(Verified { value: self.0 })
        } else {
            Err(Unverified)
        }
    }
}

impl<T> Verified<T> {
    /// The verified value.
    #[must_use]
    pub fn get(&self) -> &T {
        &self.value
    }

    /// The verified value, taken.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.value
    }
}

/// Reads one column of a row as the column's kind says. NULL is an error where the column may not be
/// NULL, and a value of another type is an error: nothing reads as a default.
pub trait Decode: Sized {
    /// The value of `v`, a cell of column `col`.
    ///
    /// # Errors
    /// [`ColumnError`] for NULL where none may be, and for a value of another kind than `col`'s.
    fn decode(col: &Col, v: &Value) -> Result<Self, ColumnError>;
}

fn wrong(col: &Col, want: &'static str, found: &Value) -> ColumnError {
    match found {
        Value::Null => ColumnError::Null(col.name.to_string()),
        other => ColumnError::Type {
            col: col.name.to_string(),
            want,
            found: other.kind_name(),
        },
    }
}

impl Decode for i64 {
    fn decode(col: &Col, v: &Value) -> Result<i64, ColumnError> {
        match (col.kind, v) {
            (Kind::Int, Value::Integer(i)) => Ok(*i),
            _ => Err(wrong(col, "an integer", v)),
        }
    }
}

impl Decode for Vec<u8> {
    fn decode(col: &Col, v: &Value) -> Result<Vec<u8>, ColumnError> {
        match (col.kind, v) {
            (Kind::Hex { .. }, Value::Text(hex)) => {
                crate::hex_decode(hex).ok_or_else(|| ColumnError::Type {
                    col: col.name.to_string(),
                    want: "hex",
                    found: "text",
                })
            }
            _ => Err(wrong(col, "hex", v)),
        }
    }
}

impl Decode for String {
    fn decode(col: &Col, v: &Value) -> Result<String, ColumnError> {
        match (col.kind, v) {
            (Kind::Word(_), Value::Text(w)) => Ok(w.clone()),
            (Kind::Hex { .. }, Value::Text(_)) => {
                let bytes = Vec::<u8>::decode(col, v)?;
                String::from_utf8(bytes).map_err(|_| ColumnError::Type {
                    col: col.name.to_string(),
                    want: "UTF-8 text",
                    found: "bytes that are no UTF-8",
                })
            }
            _ => Err(wrong(col, "text", v)),
        }
    }
}

impl<T: Decode> Decode for Option<T> {
    fn decode(col: &Col, v: &Value) -> Result<Option<T>, ColumnError> {
        match v {
            Value::Null if col.null => Ok(None),
            other => T::decode(col, other).map(Some),
        }
    }
}

/// A row that is read strictly: there is no `str`, no `i64`, no `bool` that turns a column that does not
/// read into `""`, 0 or false. A column is asked for by a [`TrustedCol`] or a [`NodeCol`], so what a node
/// can write comes out as a [`NodeWritten`]. Only the client makes one ([`Client::try_rows`]).
pub struct Strict<'a>(Row<'a>);

impl Strict<'_> {
    /// A value of the database nodes only read.
    ///
    /// # Errors
    /// [`ColumnError`] when the row lacks the column or its cell is not of the column's kind.
    pub fn trusted<T: Decode>(&self, c: &TrustedCol) -> Result<T, ColumnError> {
        T::decode(&c.0, self.0.column(c.0.name)?)
    }

    /// A value a node wrote: [`NodeWritten`], which decides nothing until it is verified.
    ///
    /// # Errors
    /// As [`Strict::trusted`].
    pub fn node<T: Decode>(&self, c: &NodeCol) -> Result<NodeWritten<T>, ColumnError> {
        T::decode(&c.0, self.0.column(c.0.name)?).map(NodeWritten)
    }
}

/// A type that is one row of a [`Select`].
///
/// A column of the other database does not fit (`E0308`):
///
/// ```compile_fail,E0308
/// use azlin_proto::hrana::ColumnError;
/// use azlin_proto::q::{Col, Kind, Strict};
/// const AS_OF: Col = Col::new("restore_requests", "as_of", Kind::Int);
/// const NODE: azlin_proto::q::NodeCol = azlin_proto::node_col!(AS_OF);
/// fn decide(row: &Strict<'_>) -> Result<i64, ColumnError> {
///     row.trusted::<i64>(&NODE)
/// }
/// ```
///
/// ```
/// use azlin_proto::hrana::ColumnError;
/// use azlin_proto::q::{Col, Kind, NodeWritten, Strict};
/// const AS_OF: Col = Col::new("restore_requests", "as_of", Kind::Int);
/// const NODE: azlin_proto::q::NodeCol = azlin_proto::node_col!(AS_OF);
/// fn word(row: &Strict<'_>) -> Result<NodeWritten<i64>, ColumnError> {
///     row.node::<i64>(&NODE)
/// }
/// ```
pub trait FromRow: Sized {
    /// The read this row comes from.
    const SELECT: &'static Checked;

    /// The row, every column strictly read.
    ///
    /// # Errors
    /// [`ColumnError`] for a column that does not read as its kind.
    fn from_row(r: &Strict<'_>) -> Result<Self, ColumnError>;
}

/// Why a typed read failed: the database's error as it is (so `is_schema_gap` and the rest of the
/// classifier still work), a column that does not read, or more rows than the select's bound.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Db(HranaError),
    #[error("{0}")]
    Column(ColumnError),
    #[error("the answer holds {got} rows, the read's bound is {bound}")]
    TooMany { got: usize, bound: u32 },
}

/// The rows of `rows` as `R`s, each strictly; the answer is over the select's bound or a row does not
/// read: an error, never a shorter list and never a default.
///
/// # Errors
/// [`Error::TooMany`] and [`Error::Column`].
pub fn decode_rows<R: FromRow>(rows: &Rows) -> Result<Vec<R>, Error> {
    if rows.len() > R::SELECT.rows as usize {
        return Err(Error::TooMany {
            got: rows.len(),
            bound: R::SELECT.rows,
        });
    }
    rows.iter()
        .map(|r| R::from_row(&Strict(r)).map_err(Error::Column))
        .collect()
}

impl<H: HttpPost> Client<H> {
    /// The rows of `R`'s select, strictly read.
    ///
    /// # Errors
    /// The database's ([`Error::Db`]), a row that does not read ([`Error::Column`]), or an answer
    /// over the select's bound ([`Error::TooMany`]).
    pub async fn try_rows<R: FromRow>(&self, args: Vec<Value>) -> Result<Vec<R>, Error> {
        let rows = self
            .query(&R::SELECT.sql(), args)
            .await
            .map_err(Error::Db)?;
        decode_rows(&rows)
    }

    /// The first row of `R`'s select, none when it answers none.
    ///
    /// # Errors
    /// As [`Client::try_rows`].
    pub async fn try_one<R: FromRow>(&self, args: Vec<Value>) -> Result<Option<R>, Error> {
        Ok(self.try_rows::<R>(args).await?.into_iter().next())
    }

    /// [`Client::try_rows`] as a [`Read`]: a failure is `Failed` with its words, never an empty list.
    pub async fn rows<R: FromRow>(&self, args: Vec<Value>) -> Read<Vec<R>> {
        Read::total(self.try_rows::<R>(args).await)
    }

    /// [`Client::try_one`] as a [`Read`]: found, absent, or failed - a row that does not decode is
    /// `Failed`, never a default.
    pub async fn one<R: FromRow>(&self, args: Vec<Value>) -> Read<R> {
        Read::lookup(self.try_one::<R>(args).await)
    }
}

/// One statement of a crate's registry: what it is, and the first schema version it prepares on
/// (`from_version`). The registry test (`q_registry`, behind the `pins` feature) prepares each against
/// every schema version it keeps and compares the answer with `from_version`.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// Where the statement is used: `module::function`.
    pub name: &'static str,
    /// The first schema version it prepares on (`hrana::SCHEMA_VERSION` at the time its last
    /// table or column was added).
    pub from_version: u32,
    pub what: What,
}

/// The statement of an [`Entry`].
#[derive(Debug, Clone, Copy)]
pub enum What {
    /// A typed read.
    Select(&'static Checked),
    /// A write (or a read the kit does not type yet), as the SQL it sends.
    Raw(&'static str),
}

impl Entry {
    /// A typed read.
    #[must_use]
    pub const fn select(name: &'static str, s: &'static Checked, from_version: u32) -> Entry {
        Entry {
            name,
            from_version,
            what: What::Select(s),
        }
    }

    /// A raw statement.
    #[must_use]
    pub const fn raw(name: &'static str, sql: &'static str, from_version: u32) -> Entry {
        Entry {
            name,
            from_version,
            what: What::Raw(sql),
        }
    }

    /// The statement's SQL.
    #[must_use]
    pub fn sql(&self) -> String {
        match self.what {
            What::Select(s) => s.sql(),
            What::Raw(sql) => sql.to_string(),
        }
    }
}

#[cfg(test)]
#[path = "tests/q_tests.rs"]
mod tests;

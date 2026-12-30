//! The typed control-database reads (azlin-proto `q`, ARCH31-5) on a real SQLite: azctl's statement
//! registry against the schemas the registry keeps, the shapes a column can be stored in, and the work of a
//! statement counted in VM steps. azlin-proto has no SQLite (the Workers share the crate), so what needs one
//! is here, in the crate of the first reader converted (`schema::found`, `planning/architecture.md` 4.1).

use azlin_proto::hrana::{ColumnError, Rows, Value};
use azlin_proto::q::{self, Checked, Col, Dir, Entry, FromRow, Kind, Select, Strict, TrustedCol};
use azlin_proto::q_registry::{self, Sql};
use rusqlite::types::{Value as SqlValue, ValueRef};

use super::schema::{SCHEMA_ROW, SCHEMA_ROW_OF_EPOCH_0};

/// A SQLite in memory: the registry's database.
struct Mem(rusqlite::Connection);

fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Integer(i) => SqlValue::Integer(*i),
        Value::Float(f) => SqlValue::Real(*f),
        Value::Text(t) => SqlValue::Text(t.clone()),
        Value::Blob(b) => SqlValue::Blob(b.clone()),
    }
}

fn from_sql(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Integer(i),
        ValueRef::Real(f) => Value::Float(f),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    }
}

impl Mem {
    /// Runs `sql` with `args` and answers its rows as a database's answer is read.
    fn run(&self, sql: &str, args: &[Value]) -> Result<Rows, String> {
        self.run_counting(sql, args).map(|(rows, _)| rows)
    }

    /// [`Mem::run`], and the VM steps the statement took to its end (`SQLITE_STMTSTATUS_VM_STEP`).
    fn run_counting(&self, sql: &str, args: &[Value]) -> Result<(Rows, u64), String> {
        let mut st = self.0.prepare(sql).map_err(|e| e.to_string())?;
        let cols: Vec<String> = st.column_names().into_iter().map(String::from).collect();
        for (i, a) in args.iter().enumerate() {
            st.raw_bind_parameter(i + 1, to_sql(a))
                .map_err(|e| e.to_string())?;
        }
        let before = self.0.total_changes();
        let mut rows = Vec::new();
        let mut out = st.raw_query();
        while let Some(row) = out.next().map_err(|e| e.to_string())? {
            let mut values = Vec::with_capacity(cols.len());
            for i in 0..cols.len() {
                values.push(from_sql(row.get_ref(i).map_err(|e| e.to_string())?));
            }
            rows.push(values);
        }
        drop(out);
        let steps = u64::try_from(st.get_status(rusqlite::StatementStatus::VmStep))
            .map_err(|e| e.to_string())?;
        let affected_rows = if self.0.total_changes() > before {
            self.0.changes()
        } else {
            0
        };
        Ok((
            Rows {
                cols,
                rows,
                affected_rows,
                last_insert_rowid: None,
            },
            steps,
        ))
    }
}

impl Sql for Mem {
    fn open(schema: &str) -> Result<Mem, String> {
        let conn = rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?;
        conn.execute_batch(schema).map_err(|e| e.to_string())?;
        Ok(Mem(conn))
    }

    fn prepare(&self, sql: &str) -> Result<(), String> {
        self.0.prepare(sql).map(|_| ()).map_err(|e| e.to_string())
    }

    fn columns(&self, table: &str) -> Result<Vec<String>, String> {
        let mut st = self
            .0
            .prepare(&format!("pragma table_info({table})"))
            .map_err(|e| e.to_string())?;
        let names = st
            .query_map([], |r| r.get::<_, String>("name"))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<String>, _>>()
            .map_err(|e| e.to_string())?;
        if names.is_empty() {
            return Err(format!("the table {table} is not in the schema"));
        }
        Ok(names)
    }

    fn steps(&self, sql: &str, args: &[Value]) -> Result<u64, String> {
        self.run_counting(sql, args).map(|(_, steps)| steps)
    }
}

// ---- the registry ------------------------------------------------------------------------------------------------

/// azctl's registered statements: each with the first schema version it prepares on. The schema gate's
/// read of `schema_meta` is the first; a statement of AzCtl that reads the control database is a line here
/// when its reader converts.
const STATEMENTS: &[Entry] = &[
    Entry::select("schema::found", &SCHEMA_ROW, 2),
    Entry::select("schema::found_epoch_0", &SCHEMA_ROW_OF_EPOCH_0, 2),
];

/// Every registered statement prepares on every schema the registry keeps, from its version on, and the
/// report is the list of what each older schema lacks - X-AR3-N6's structural answer, from the DDL of
/// the repository and not from a node's reading of an error. RED on the old code: the gate's read of
/// `schema_meta` was `select *`, a literal no test prepared against any schema.
#[test]
fn every_registered_statement_prepares_on_every_schema_from_its_version() {
    let report = q_registry::check_current::<Mem>(STATEMENTS).unwrap_or_else(|p| panic!("{p:#?}"));
    assert_eq!(
        report.lacks,
        (2..=11).map(|v| (v, vec![])).collect::<Vec<_>>()
    );
    assert_eq!(
        report.to_string(),
        (2..=11)
            .map(|v| format!("schema {v}: every registered statement prepares\n"))
            .collect::<String>()
    );
}

const DRIVE_MAC: &str = "select d.id, d.status, d.period_until, d.version, d.mac from drives d where d.deleted_at is null and d.id = ?";
const EVENT_RECEIPT: &str = "select received_at from node_events where node_id = ? limit 1";
const QUEUE: &str = "select r.id, r.requested_at, r.sig from restore_requests r where r.status = 'queued' order by r.requested_at limit 10";
const NO_SUCH_COLUMN: &str = "select d.id, d.paid_until from drives d where d.id = ?";

/// The three statements of the review's by-hand run (ARCH29 9.10.8 (b)): the drive's MAC reads and the
/// event receipt need schema 3, the queue prepares on both; the report says so.
#[test]
fn the_report_lists_what_an_older_schema_lacks() {
    let review = [
        Entry::raw("drives::entitlement", DRIVE_MAC, 3),
        Entry::raw("events::receipt", EVENT_RECEIPT, 3),
        Entry::raw("restore::queue", QUEUE, 2),
    ];
    let report = q_registry::check_current::<Mem>(&review).unwrap_or_else(|p| panic!("{p:#?}"));
    assert_eq!(
        report.lacks,
        vec![
            (2, vec!["drives::entitlement", "events::receipt"]),
            (3, vec![]),
            (4, vec![]),
            (5, vec![]),
            (6, vec![]),
            (7, vec![]),
            (8, vec![]),
            (9, vec![]),
            (10, vec![]),
            (11, vec![]),
        ]
    );
    let text = report.to_string();
    assert!(
        text.contains("schema 2: 2 need a later one: drives::entitlement, events::receipt")
            && text.contains("schema 3: every registered statement prepares"),
        "{text}"
    );
}

/// Negative controls: a statement on a column the DDL lacks, a version too high (it prepares earlier), a
/// version too low (it is refused where it says it prepares) and a name twice each fail with a sentence
/// that names the statement and the schema.
#[test]
fn a_wrong_version_or_a_column_the_ddl_lacks_fails_the_registry() {
    let one = |e: Entry| {
        q_registry::check_current::<Mem>(&[e])
            .expect_err("a problem")
            .join(" | ")
    };
    let missing = one(Entry::raw("drives::paid", NO_SUCH_COLUMN, 3));
    assert!(
        missing.contains("drives::paid (from schema 3) is refused on schema 3")
            && missing.contains("no such column"),
        "{missing}"
    );
    let low = one(Entry::raw("drives::entitlement", DRIVE_MAC, 2));
    assert!(
        low.contains("drives::entitlement (from schema 2) is refused on schema 2"),
        "{low}"
    );
    let high = one(Entry::raw("restore::queue", QUEUE, 3));
    assert!(
        high.contains(
            "restore::queue says it needs schema 3 and prepares on schema 2: lower its from_version"
        ),
        "{high}"
    );
    let twice =
        q_registry::check_current::<Mem>(&[Entry::raw("a", QUEUE, 2), Entry::raw("a", QUEUE, 2)])
            .expect_err("a twin")
            .join(" | ");
    assert!(twice.contains("a is registered twice"), "{twice}");
}

const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
const AT: Col = Col::new("restore_requests", "requested_at", Kind::Int);
const AS_OF: Col = Col::new("restore_requests", "as_of", Kind::Int);
const GHOST: Col = Col::new("restore_requests", "ghost", Kind::Int);
const SHOUT: Col = Col::new("restore_requests", "status", Kind::Word(&["Queued"]));

const CLEAN_SELECT: Select = Select {
    cols: &[ID, AT],
    from: "restore_requests",
    filter: "requested_at > ?",
    decide_on: &[AT],
    order: &[(AT, Dir::Asc), (ID, Dir::Asc)],
    rows: 20,
};
// each below is the clean select with one thing wrong that the constructor's assertions do not see (a
// filter that orders, a rowid, a column the filter names and `decide_on` does not, a column the table
// lacks, a word that is not plain): the registry's rules do
const CLEAN: Checked = Checked::new(CLEAN_SELECT);
const ORDERS_IN_ITS_FILTER: Checked = Checked::new(Select {
    filter: "requested_at > ? order by requested_at",
    ..CLEAN_SELECT
});
const NAMES_A_ROWID: Checked = Checked::new(Select {
    filter: "rowid > ?",
    ..CLEAN_SELECT
});
const UNDECLARED: Checked = Checked::new(Select {
    filter: "requested_at > ? and as_of > ?",
    ..CLEAN_SELECT
});
const UNKNOWN_COLUMN: Checked = Checked::new(Select {
    cols: &[ID, GHOST],
    ..CLEAN_SELECT
});
const LOUD_WORD: Checked = Checked::new(Select {
    cols: &[ID, SHOUT],
    ..CLEAN_SELECT
});
const DECLARED: Checked = Checked::new(Select {
    cols: &[ID, AT, AS_OF],
    filter: "requested_at > ? and as_of > ?",
    decide_on: &[AT, AS_OF],
    ..CLEAN_SELECT
});

/// What the harness holds a select to beyond its statement preparing: a clean filter, every column of the
/// filter declared, columns that exist, plain words. Each control is the clean select with one thing wrong,
/// so a refusal is for that thing.
#[test]
fn a_select_is_held_to_a_clean_filter_declared_columns_and_plain_words() {
    let problems = |s: &'static Checked| {
        q_registry::check_current::<Mem>(&[Entry::select("restore::sweep", s, 2)])
            .err()
            .map(|p| p.join(" | "))
            .unwrap_or_default()
    };
    assert_eq!(problems(&CLEAN), "", "the clean select is accepted");
    assert_eq!(
        problems(&DECLARED),
        "",
        "a filter on declared columns is accepted"
    );
    assert!(problems(&ORDERS_IN_ITS_FILTER).contains("it orders"));
    assert!(problems(&NAMES_A_ROWID).contains("it names a rowid"));
    assert!(
        problems(&UNDECLARED).contains("names the column as_of, which decide_on does not declare")
    );
    assert!(problems(&UNKNOWN_COLUMN).contains("restore_requests.ghost is no column"));
    assert!(problems(&LOUD_WORD).contains("the word \"Queued\" of status is not plain"));
}

// ---- the shapes a column can be stored in --------------------------------------------------------------------------

const CELL_INT: Col = Col::new("node_tokens", "not_after", Kind::Int);
const CELL_HEX: Col = Col::new("node_tokens", "sealed", Kind::Hex { max: 8 });
const CELL_WORD: Col = Col::new("node_tokens", "sealed", Kind::Word(&["queued", "done"]));

azlin_proto::select!(
    INT_CELL = Select {
        cols: &[CELL_INT],
        from: "node_tokens",
        filter: "",
        decide_on: &[],
        order: &[],
        rows: 1,
    }
);
azlin_proto::select!(
    HEX_CELL = Select {
        cols: &[CELL_HEX],
        from: "node_tokens",
        filter: "",
        decide_on: &[],
        order: &[],
        rows: 1,
    }
);
azlin_proto::select!(
    WORD_CELL = Select {
        cols: &[CELL_WORD],
        from: "node_tokens",
        filter: "",
        decide_on: &[],
        order: &[],
        rows: 1,
    }
);

const INT_COL: TrustedCol = azlin_proto::trusted_col!(CELL_INT);
const HEX_COL: TrustedCol = azlin_proto::trusted_col!(CELL_HEX);
const WORD_COL: TrustedCol = azlin_proto::trusted_col!(CELL_WORD);

#[derive(Debug, PartialEq, Eq)]
struct IntCell(i64);
#[derive(Debug, PartialEq, Eq)]
struct HexCell(String);
#[derive(Debug, PartialEq, Eq)]
struct WordCell(String);

impl FromRow for IntCell {
    const SELECT: &'static Checked = &INT_CELL;
    fn from_row(r: &Strict<'_>) -> Result<IntCell, ColumnError> {
        Ok(IntCell(r.trusted(&INT_COL)?))
    }
}

impl FromRow for HexCell {
    const SELECT: &'static Checked = &HEX_CELL;
    fn from_row(r: &Strict<'_>) -> Result<HexCell, ColumnError> {
        Ok(HexCell(r.trusted(&HEX_COL)?))
    }
}

impl FromRow for WordCell {
    const SELECT: &'static Checked = &WORD_CELL;
    fn from_row(r: &Strict<'_>) -> Result<WordCell, ColumnError> {
        Ok(WordCell(r.trusted(&WORD_COL)?))
    }
}

/// What a stored shape reads as.
#[derive(Debug)]
enum Want<T> {
    /// The value.
    Is(T),
    /// NULL (the statement made it NULL: wrong type, past the bound, outside the words): an error.
    Null,
    /// A value of another type than the column says: an error.
    Type,
}

/// Stores `expr` (an SQL expression) in the column `column` of a table that keeps any shape (the real
/// `node_tokens` has affinities and NOT NULL, which would turn a shape into another one) and reads the
/// cell as `R`.
fn read_shape<R: FromRow + std::fmt::Debug + PartialEq>(
    column: &str,
    expr: &str,
    want: &Want<R>,
    shape: &str,
) {
    let lab = Mem(rusqlite::Connection::open_in_memory().expect("a SQLite"));
    lab.0
        .execute_batch("create table node_tokens (node_id, not_after, sealed, created_at)")
        .expect("the lab table");
    lab.0
        .execute_batch(&format!(
            "insert into node_tokens({column}) values ({expr})"
        ))
        .expect("a stored shape");
    let rows = lab
        .run(&R::SELECT.sql(), &[])
        .unwrap_or_else(|e| panic!("{shape}: the statement runs: {e}"));
    let read = q::decode_rows::<R>(&rows);
    match (want, read) {
        (Want::Is(v), Ok(mut got)) => {
            assert_eq!(got.len(), 1, "{shape}");
            assert_eq!(&got.remove(0), v, "{shape}");
        }
        (Want::Null, Err(q::Error::Column(ColumnError::Null(c)))) => {
            assert_eq!(c, column, "{shape}");
        }
        (Want::Type, Err(q::Error::Column(ColumnError::Type { col, .. }))) => {
            assert_eq!(col, column, "{shape}");
        }
        (want, read) => panic!("{shape}: wanted {want:?}, read {read:?}"),
    }
}

/// Every storage shape of a column of each kind reads as its value or as an error, and never as a default
/// (X-DELTA-OFFSITE5-1: `Row::str` gave "" for a BLOB id; a number in a text column, a text in an integer
/// one, a megabyte, bytes that are no UTF-8): this is the property the shape matrix of `restore_matrix` was
/// written column by column for, asked once of `Kind`.
#[test]
fn every_storage_shape_of_a_column_reads_as_its_value_or_fails_and_never_as_a_default() {
    // an integer column: only a stored integer
    let int = |expr: &str, want: Want<IntCell>, shape: &str| {
        read_shape::<IntCell>("not_after", expr, &want, shape)
    };
    int("7", Want::Is(IntCell(7)), "an integer");
    int(
        "-9223372036854775808",
        Want::Is(IntCell(i64::MIN)),
        "the least integer",
    );
    int("null", Want::Null, "NULL");
    int("7.5", Want::Null, "a real");
    int("7.0", Want::Null, "a real that is whole");
    int("'7'", Want::Null, "a number as text");
    int("x'37'", Want::Null, "a blob");

    // a text column of at most 8 bytes: text only, hex out of SQL
    let hex = |expr: &str, want: Want<HexCell>, shape: &str| {
        read_shape::<HexCell>("sealed", expr, &want, shape)
    };
    hex("'abc'", Want::Is(HexCell("abc".into())), "short text");
    hex(
        "''",
        Want::Is(HexCell(String::new())),
        "empty text (a value, not a default)",
    );
    hex(
        "'abcdefgh'",
        Want::Is(HexCell("abcdefgh".into())),
        "text of the bound",
    );
    hex("'abcdefghi'", Want::Null, "text past the bound");
    hex(
        "cast(x'610062' as text)",
        Want::Is(HexCell("a\0b".into())),
        "text with a NUL (it never reaches the JSON as one)",
    );
    hex("'é'", Want::Is(HexCell("é".into())), "text of two bytes");
    hex("cast(x'ff' as text)", Want::Type, "text that is no UTF-8");
    hex("null", Want::Null, "NULL");
    hex("7", Want::Null, "an integer");
    hex("7.5", Want::Null, "a real");
    hex("x'414243'", Want::Null, "a blob");

    // a word column: the listed words only
    let word = |expr: &str, want: Want<WordCell>, shape: &str| {
        read_shape::<WordCell>("sealed", expr, &want, shape)
    };
    word("'queued'", Want::Is(WordCell("queued".into())), "a word");
    word("'done'", Want::Is(WordCell("done".into())), "another word");
    word("'Queued'", Want::Null, "a word in another case");
    word("'queued '", Want::Null, "a word with a space");
    word("'other'", Want::Null, "a text outside the words");
    word("null", Want::Null, "NULL");
    word("7", Want::Null, "an integer");
    word("x'717565756564'", Want::Null, "the word as a blob");
}

// ---- the work of a statement ----------------------------------------------------------------------------------------

const TOKEN_ID: Col = Col::new("node_tokens", "node_id", Kind::Int);
const TOKEN_AT: Col = Col::new("node_tokens", "not_after", Kind::Int);
const TOKEN_SEALED: Col = Col::new("node_tokens", "sealed", Kind::Hex { max: 4_096 });

/// The newest token row of a node (the read the node's renewal made, which the target replaces): the
/// positive control of the work check, an index seek and one row. A select of the test, not of the product.
const NEWEST_TOKEN_SELECT: Select = Select {
    cols: &[TOKEN_SEALED],
    from: "node_tokens",
    filter: "node_id = ?",
    decide_on: &[TOKEN_ID],
    order: &[(TOKEN_AT, Dir::Desc)],
    rows: 1,
};
const NEWEST_TOKEN: Checked = Checked::new(NEWEST_TOKEN_SELECT);

/// Its fixture: `rows` tokens of node 7 and `rows` of two other nodes, the newest of node 7 last.
fn token_fill(db: &Mem, rows: usize) -> Vec<Value> {
    db.0.execute_batch("begin").expect("a transaction");
    for i in 0..rows {
        for node in [7_i64, 8, 9] {
            db.0.execute(
                "insert into node_tokens(node_id, not_after, sealed, created_at) values (?, ?, 'x', 1)",
                rusqlite::params![node, i64::try_from(i).expect("a count") + 1],
            )
            .expect("a token row");
        }
    }
    db.0.execute_batch("commit").expect("the fixture");
    vec![Value::Integer(7)]
}

/// The statement of OFFSITE6-4's complaint, in the kit's words: the next requests after a cursor that pass a
/// filter no index serves (`as_of`; `status` has `restore_requests_queue`): the planner takes the index on
/// `requested_at`, which serves the range and the order, and walks every row behind the cursor testing
/// the filter on each.
const WALKER_SELECT: Select = Select {
    cols: &[ID, AT],
    from: "restore_requests",
    filter: "requested_at > ? and as_of = 0",
    decide_on: &[AT],
    order: &[(AT, Dir::Asc)],
    rows: 5,
};
const WALKER: Checked = Checked::new(WALKER_SELECT);

/// `rows` requests after the cursor that fail the filter and stand in front of the match, then three that
/// pass it.
fn walker_fill(db: &Mem, rows: usize) -> Vec<Value> {
    db.0.execute_batch("begin").expect("a transaction");
    for i in 0..rows {
        db.0.execute(
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (?, 'b', '', 1, ?, 'done')",
            rusqlite::params![format!("d{i}"), i64::try_from(i).expect("a count") + 100],
        )
        .expect("a request that fails the filter");
    }
    for i in 0..3 {
        db.0.execute(
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (?, 'b', '', 0, ?, 'queued')",
            rusqlite::params![format!("q{i}"), i64::MAX / 2 + i],
        )
        .expect("a request that passes it");
    }
    db.0.execute_batch("commit").expect("the fixture");
    vec![Value::Integer(0)]
}

/// The registry counts the work, not the plan (ARCH31R-8): the node's token read takes about the same VM
/// steps on a table eight times as big (an index seek and one row); the walker of OFFSITE6-4 takes about
/// eight times as many (the same index, the same plan text) and is refused. RED on a plan-text check: it
/// passes both.
#[test]
fn the_work_of_a_statement_is_counted_in_vm_steps_and_not_read_from_its_plan() {
    let leaf = q_registry::Work::<Mem> {
        name: "the newest token of a node",
        select: &NEWEST_TOKEN,
        fill: token_fill,
    };
    let (small, big) = q_registry::work(&leaf, 250).expect("the leaf runs");
    assert!(
        big <= small * q_registry::WORK_GROWTH_MAX,
        "the leaf is bounded by its row: {small} steps on 250 rows, {big} on 2,000"
    );
    q_registry::check_work(&leaf, 250).expect("the leaf holds");

    let walker = q_registry::Work::<Mem> {
        name: "restore::walker",
        select: &WALKER,
        fill: walker_fill,
    };
    let (small, big) = q_registry::work(&walker, 250).expect("the walker runs");
    assert!(
        big > small * q_registry::WORK_GROWTH_MAX,
        "the walker's work grows with its table: {small} steps on 250 rows, {big} on 2,000"
    );
    let refused = q_registry::check_work(&walker, 250).expect_err("the walker is refused");
    assert!(
        refused.contains("restore::walker") && refused.contains("grows with the table"),
        "{refused}"
    );
    // and the plan text is the same at both sizes: what a plan check passes
    let plan = |rows: usize| {
        let (_, schema) = q_registry::SCHEMAS.last().expect("the live schema");
        let db = Mem::open(schema).expect("the schema");
        let args = walker_fill(&db, rows);
        let rows = db
            .run(&format!("explain query plan {}", WALKER.sql()), &args)
            .expect("a plan");
        rows.rows
            .iter()
            .map(|r| format!("{:?}", r.last()))
            .collect::<Vec<_>>()
            .join(" | ")
    };
    assert_eq!(plan(250), plan(2_000), "the plan does not tell the work");
}

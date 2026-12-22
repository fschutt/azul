//! X-DELTA-OFFSITE7-1 (the fourth round on one threat): no statement over `restore_requests` orders, pages or names a row by its
//! `rowid`.
//!
//! A node token holds every verb on the table (Turso grants per table and verb), so the `rowid` is the one key of a row it can
//! change with a plain `UPDATE` (the other keys are signed: the id and the stamp). Two rounds in a row a fix to a read of this
//! table stood on it - the sweep's cursor, the cap's guard, the refusal of a row that does not read, the rotation's and the
//! tick's pages - and each time a node token moved a signed request across it between two reads: 1,000 junk rows and two
//! UPDATEs a pass kept a request out of 60 sweeps. The rule is one line, and a source gate states it where a reviewer who has
//! read only the statement in front of him cannot miss it: a string of code that holds a statement over the table names a row
//! by `rowid` nowhere (the key is `restore_status::key_sql`, the hex of the id).
//!
//! The one thing it reads is an item (a function, a constant) whose string literals name `restore_requests` and name `rowid`. The
//! single shape it takes for no violation is a delete that selects its rows and deletes them in ONE statement
//! (`delete from restore_requests where rowid in (select rowid from restore_requests where ... limit N)`, the batched drops
//! of the token server's tick): the number is chosen and used inside one statement, which no write of a node token can come
//! between; it is a shape, not an allowance, and a second `rowid` anywhere in such a statement is a violation. Nothing is counted.
//! The one file the rule does not read is the matrix kit (`restore_matrix.rs`, compiled only with the tests' feature `pins`): it holds
//! the node token's own statements - the UPDATEs that renumber a row - which are what every reader is tested against and no reader's;
//! its hits are set aside by name (the kit is data, and no reader).
//!
//! What it does not see, stated: a statement is read by its literals, one that starts with a verb. A statement assembled from several
//! literals (a `push_str` of ` where r.rowid > ?` to a literal that starts the statement) is found only where a literal starts with
//! a verb and names the number; the statements of this backend are single `format!` literals, and a fragment that names a `rowid`
//! alone passes. The gate is the second line: the first is that no reader needs a number (`restore_status::key_sql` is the key of
//! every one of them), and the `x_delta_offsite7_1_*` tests of azinit and azlin-token change the table between two reads of every
//! reader.

use crate::pins::gate::{self, Code, Needle, Root};
use crate::pins::source;

/// Every crate of the backend and the two Workers, production code (comments and test items blanked).
const ALL: [Root; 2] = [
    Root {
        dir: "iso/crates",
        min_files: 300,
    },
    Root {
        dir: "iso/azworker",
        min_files: 2,
    },
];

/// The one statement shape that may name a `rowid`: a delete that selects and deletes in one statement.
const IN_ONE_STATEMENT: &str =
    "delete from restore_requests where rowid in (select rowid from restore_requests where ";

/// Whether a string literal is that shape: it starts so and names the `rowid` exactly twice (the two of the idiom).
fn one_statement(literal: &str) -> bool {
    literal.starts_with(IN_ONE_STATEMENT) && literal.matches("rowid").count() == 2
}

/// The first line of `code` that names the item `name` (a function or a constant); 1 when none does.
fn line_of(code: &str, name: &str) -> usize {
    let (f, c) = (format!("fn {name}"), format!("const {name}"));
    code.lines()
        .position(|l| l.contains(&f) || l.contains(&c))
        .map_or(1, |i| i + 1)
}

/// Whether a string literal is SQL: it starts with a verb of a statement. (Prose that names the `rowid` - the allowance text of
/// `authority.rs`, an event's words, a doc - is no statement and no violation.)
fn is_sql(literal: &str) -> bool {
    let head = literal.trim_start().to_ascii_lowercase();
    [
        "select ", "update ", "delete ", "insert ", "with ", "replace ",
    ]
    .iter()
    .any(|verb| head.starts_with(verb))
}

/// The lines (of the items) whose string literals name the table and hold a statement that names a `rowid` in any way but the one
/// shape.
fn rowid_statements(code: &str) -> Vec<usize> {
    let toks = source::lex(code);
    source::items(&toks)
        .into_iter()
        .filter(|item| {
            let strings: Vec<&str> = item.strings().collect();
            strings.iter().any(|s| s.contains("restore_requests"))
                && strings
                    .iter()
                    .any(|s| is_sql(s) && s.contains("rowid") && !one_statement(s))
        })
        .map(|item| line_of(code, &item.name))
        .collect()
}

/// How many items of `code` hold a string that names the table: what a statement over it would be found in.
fn items_naming_the_table(code: &str) -> usize {
    let toks = source::lex(code);
    source::items(&toks)
        .into_iter()
        .filter(|item| item.strings().any(|s| s.contains("restore_requests")))
        .count()
}

/// The lines of the items that hold the one shape (the control: the scanner reads the real code).
fn one_statement_batches(code: &str) -> Vec<usize> {
    let toks = source::lex(code);
    source::items(&toks)
        .into_iter()
        .filter(|item| item.strings().any(one_statement))
        .map(|item| line_of(code, &item.name))
        .collect()
}

fn needles() -> Vec<Needle> {
    let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    vec![Needle::spanning(
        "a statement over restore_requests that names a rowid",
        rowid_statements,
        &strings(&[
            // the cursor of a sweep, the order of a page
            r#"let sql = "select r.rowid as rid from restore_requests r where r.rowid < ? order by r.rowid desc";"#,
            // the refusal of a row by its number
            r#"let sql = "update restore_requests set status = 'refused' where rowid = ? and status = 'queued'";"#,
            // the guard of a count
            r#"let sql = "select count(*) from restore_requests r where r.rowid not in (select value from json_each(?))";"#,
            // the table in one literal and the number in another, in one item
            r#"let t = "restore_requests"; let sql = format!("select * from {t} where rowid >= ? order by rowid");"#,
            // the one shape twice over is the number used twice: the second `rowid` is a violation
            r#"let sql = "delete from restore_requests where rowid in (select rowid from restore_requests where rowid > ? limit 10)";"#,
        ]),
        &strings(&[
            // the key of a row: the hex of its id
            r#"let sql = "select hex(cast(r.id as blob)) from restore_requests r where hex(cast(r.id as blob)) > ? order by hex(cast(r.id as blob))";"#,
            // a delete that selects and deletes in one statement
            r#"let sql = format!("delete from restore_requests where rowid in (select rowid from restore_requests where {pred} limit 1000)");"#,
            // another table's number is not this gate's
            r#"let sql = "insert into drive_pool(rowid, slot) values(?, ?)";"#,
            // the word in no statement over the table, or in prose about it
            r#"let rowid = 7; let sql = "select 1 from restore_requests";"#,
            r#"let why = "restore_requests: a node token renumbers the rowid of a row with one UPDATE";"#,
        ]),
    )]
}

/// The matrix kit: the node token's statements, which the readers are tested against.
const KIT: &str = "iso/crates/azlin-proto/src/restore_matrix.rs";

/// The rule, over the whole backend: no item of shipped code holds a statement over `restore_requests` that names a `rowid`
/// but the one-statement delete (the kit's node-token statements are set aside: they are the test data). Planted violations and
/// clean cases first (the scanner's own cases, through [`gate::self_test`]: a scanner that finds none of its planted cases fails),
/// then the code; and the control that the one statement is there to be read (a gate that reads no file passes for nothing).
#[test]
fn x_delta_offsite7_1_no_statement_over_restore_requests_names_a_row_by_its_rowid() {
    gate::self_test(&needles());
    let files: Vec<Code> = gate::files(&ALL);
    let found = gate::hits(&files, &needles());
    let wrong: Vec<String> = found
        .iter()
        .filter(|h| h.rel != KIT)
        .map(|h| format!("{}:{}: {}", h.rel, h.line, h.text))
        .collect();
    assert!(
        wrong.is_empty(),
        "a statement over restore_requests names a row by its rowid - a number a node token reassigns with one UPDATE; use \
         restore_status::key_sql (the hex of the signed id) instead:\n{}",
        wrong.join("\n")
    );
    let batches: Vec<&str> = files
        .iter()
        .filter(|f| !one_statement_batches(&f.text).is_empty())
        .map(|f| f.rel.as_str())
        .collect();
    assert_eq!(
        batches,
        ["iso/crates/azlin-proto/src/restore_status.rs"],
        "the one place a statement selects and deletes its rows by number in one statement"
    );
    // the scanner reaches the items of every file that holds a statement over the table (a file it cannot read into items would
    // be a place a rowid could stand unseen)
    for rel in [
        "iso/crates/azinit/src/s3d/repair.rs",
        "iso/crates/azlin-proto/src/restore_status.rs",
        "iso/crates/azlin-proto/src/rowsig.rs",
        "iso/crates/azlin-token/src/drives.rs",
        "iso/crates/azctl/src/ctl/incident.rs",
        "iso/crates/azctl/src/ctl/trial.rs",
    ] {
        let file = files.iter().find(|f| f.rel == rel);
        let n = file.map_or(0, |f| items_naming_the_table(&f.text));
        assert!(
            n > 0,
            "{rel}: the gate finds no item that names restore_requests (is the file read?)"
        );
    }
}

/// The shape is judged by its text and nothing else: the exact idiom passes, and anything that names the number more than the
/// two times of the idiom - or does not start as it - does not.
#[test]
fn x_delta_offsite7_1_the_one_statement_shape_is_exact() {
    assert!(one_statement(
        "delete from restore_requests where rowid in (select rowid from restore_requests where status in ('done') limit 1000)"
    ));
    assert!(!one_statement(
        "delete from restore_requests where rowid in (select rowid from restore_requests where rowid > ? limit 1000)"
    ));
    assert!(!one_statement(
        "update restore_requests set status = 'x' where rowid in (select rowid from restore_requests where status = 'y' limit 1)"
    ));
    assert!(!one_statement(
        "select rowid from restore_requests where rowid in (select rowid from restore_requests limit 1)"
    ));
}

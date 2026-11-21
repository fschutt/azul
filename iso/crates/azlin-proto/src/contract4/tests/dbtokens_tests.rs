//! The doc-table tests of the databases and their tokens (planning/architecture.md 4.1, its tables in
//! planning/tables.md; build unit S5): the plan's two tables held to `azlin_contract::dbtokens`, cell by cell.

use azlin_contract::dbtokens::{access, Access, Database, NodeToken, Principal, Writer, DB_TABLE};

use crate::contract4::harness::{plain, plan_tables, section_tables, table_with, tables, ticks};

/// The tables of 4.1, from tables.md.
fn t41() -> String {
    section_tables(&plan_tables(), "4.1")
}

/// C4: the first table of 4.1: each database, its writer and what a node's token reaches.
#[test]
fn the_databases_their_writers_and_node_tokens_are_the_plans_first_table() {
    let table = table_with(&t41(), "DB");
    assert_eq!(
        table.header,
        ["DB", "Writer", "Holds", "Node token", "If full or lost"]
    );
    assert_eq!(table.rows.len(), DB_TABLE.len());
    for (row, code) in table.rows.iter().zip(DB_TABLE) {
        let names = ticks(&row[0]);
        assert_eq!(names, [code.db.name()], "the database of {row:?}");
        let writer = Writer::ALL
            .iter()
            .find(|w| row[1].starts_with(w.name()))
            .unwrap_or_else(|| panic!("{}: a writer the code lacks: {:?}", code.db.name(), row[1]));
        assert_eq!(*writer, code.writer, "{}: the writer", code.db.name());
        assert_eq!(
            NodeToken::parse(&row[3]),
            Some(code.node_token),
            "{}: the node's token",
            code.db.name()
        );
    }
    let in_plan: Vec<String> = table.rows.iter().flat_map(|r| ticks(&r[0])).collect();
    let in_code: Vec<&str> = Database::ALL.iter().map(|d| d.name()).collect();
    assert_eq!(in_plan, in_code, "the eight databases, in the plan's order");
}

/// C4: the second table of 4.1: who holds a token for which database, cell by cell.
#[test]
fn the_token_matrix_is_the_plans_second_table() {
    let table = table_with(&t41(), "");
    let columns: Vec<String> = table.header[1..].iter().map(|h| plain(h)).collect();
    let databases: Vec<&str> = Database::ALL.iter().map(|d| d.name()).collect();
    assert_eq!(
        columns, databases,
        "the columns are the eight databases in order"
    );
    assert_eq!(table.rows.len(), Principal::ALL.len());
    for (row, principal) in table.rows.iter().zip(Principal::ALL) {
        assert_eq!(
            row[0],
            principal.doc_label(),
            "the holders, in the plan's order"
        );
        for (cell, db) in row[1..].iter().zip(Database::ALL) {
            let read = Access::ALL
                .iter()
                .find(|a| cell.starts_with(a.label()))
                .unwrap_or_else(|| {
                    panic!(
                        "{} / {}: a cell the code cannot read: {cell:?}",
                        row[0],
                        db.name()
                    )
                });
            assert_eq!(
                access(*principal, *db),
                *read,
                "{} / {}: {cell:?}",
                row[0],
                db.name()
            );
        }
    }
}

/// The section has exactly these two tables of its own kind (a third with the same header would be read
/// instead of one of them).
#[test]
fn the_sections_two_tables_are_the_only_ones_with_these_headers() {
    let all = tables(&t41());
    let count = |first: &str| {
        all.iter()
            .filter(|t| t.header.first().map(String::as_str) == Some(first))
            .count()
    };
    assert_eq!(count("DB"), 1);
    assert_eq!(count(""), 1);
}

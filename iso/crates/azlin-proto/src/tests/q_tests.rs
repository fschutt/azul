//! The kit of typed control-database reads (`q.rs`): the statement a select stands for, the filters it
//! refuses, the rows that do not read, and the three results of a read through the client. What the
//! compiler refuses is in the doctests of `q.rs`; what SQLite says of the statements is
//! `q_registry`'s.

use std::future::Future;
use std::pin::Pin;

use serde_json::json;

use super::*;
use crate::authority::{self, Home, Role};
use crate::hrana::{ready, rows_from_json, Client, ColumnError, HttpPost, Rows, Value};
use crate::outcome::Read;

const SEALED: Col = Col::new("node_tokens", "sealed", Kind::Hex { max: 8 });
const NOT_AFTER: Col = Col::new("node_tokens", "not_after", Kind::Int);
const NODE_ID: Col = Col::new("node_tokens", "node_id", Kind::Int);

crate::select!(
    TOKEN = Select {
        cols: &[SEALED, NOT_AFTER],
        from: "node_tokens",
        filter: "node_id = ?",
        decide_on: &[NODE_ID],
        order: &[(NOT_AFTER, Dir::Desc)],
        rows: 3,
    }
);

const SEALED_COL: TrustedCol = crate::trusted_col!(SEALED);
const NOT_AFTER_COL: TrustedCol = crate::trusted_col!(NOT_AFTER);

#[derive(Debug, PartialEq, Eq)]
struct Token {
    sealed: String,
    not_after: i64,
}

impl FromRow for Token {
    const SELECT: &'static Checked = &TOKEN;

    fn from_row(r: &Strict<'_>) -> Result<Token, ColumnError> {
        Ok(Token {
            sealed: r.trusted(&SEALED_COL)?,
            not_after: r.trusted(&NOT_AFTER_COL)?,
        })
    }
}

/// `sealed` and `not_after` of the rows `rows`, as a database answers them.
fn answer(rows: serde_json::Value) -> Rows {
    rows_from_json(&json!({"cols": [{"name": "sealed"}, {"name": "not_after"}], "rows": rows}))
}

fn text(t: &str) -> serde_json::Value {
    json!({"type": "text", "value": t})
}

fn int(i: i64) -> serde_json::Value {
    json!({"type": "integer", "value": i.to_string()})
}

fn json_null() -> serde_json::Value {
    json!({"type": "null"})
}

/// The statement is what the columns, the filter, the order and the bound say, each column bounded in SQL
/// and named as itself, the order naming the table's own column.
#[test]
fn the_statement_is_what_the_select_says() {
    assert_eq!(
        TOKEN.sql(),
        "select case when typeof(node_tokens.sealed) = 'text' and length(cast(node_tokens.sealed as blob)) <= 8 then hex(cast(node_tokens.sealed as blob)) end as sealed, \
         case when typeof(node_tokens.not_after) = 'integer' then node_tokens.not_after end as not_after \
         from node_tokens where node_id = ? order by node_tokens.not_after desc limit 3"
    );
    // a read with no filter and no order is just its columns and its bound
    const WORD: Col = Col::new(
        "restore_requests",
        "status",
        Kind::Word(&["queued", "done"]),
    );
    const ONE: Select = Select {
        cols: &[WORD],
        from: "restore_requests",
        filter: "",
        decide_on: &[],
        order: &[],
        rows: 1,
    };
    assert_eq!(
        ONE.sql(),
        "select case when typeof(restore_requests.status) = 'text' and restore_requests.status in ('queued', 'done') then restore_requests.status end as status \
         from restore_requests limit 1"
    );
}

/// The worst answer counts every column of every row at its worst; the registered limit of a page of
/// rows is checked where the select stands (`select!`, doctests), and by this number.
#[test]
fn the_worst_answer_is_rows_times_the_worst_row() {
    assert_eq!(
        TOKEN.worst_answer(),
        3 * ((VALUE_OVERHEAD + 16) + (VALUE_OVERHEAD + 20))
    );
    let words = Col::new(
        "restore_requests",
        "status",
        Kind::Word(&["queued", "refused"]),
    );
    assert_eq!(words.worst_cell(), VALUE_OVERHEAD + 7);
}

/// A filter that orders, limits, names a `rowid` or holds a second statement is refused; a clean one is
/// not (the registry test asks it of every select).
#[test]
fn a_filter_orders_nothing_limits_nothing_and_names_no_rowid() {
    for clean in [
        "",
        "node_id = ?",
        "status = 'queued' and requested_at > ?",
        "updated_at is not null",
        "id in (?, ?, ?)",
        "ordered_at > ?",
        "limited = 1",
    ] {
        assert_eq!(filter_problem(clean), None, "{clean:?}");
    }
    for (bad, why) in [
        ("1 = 1 order by id", "orders"),
        ("node_id = ? ORDER BY x", "orders"),
        ("node_id = ? group by node_id", "orders"),
        ("node_id = ? limit 5", "limits"),
        ("id > ? offset 3", "limits"),
        ("rowid > ?", "rowid"),
        ("_rowid_ = ?", "rowid"),
        ("oid = ?", "rowid"),
        ("t.rowid = ?", "rowid"),
        ("id = ?; delete from drives", "second statement"),
        ("id = ? -- and more", "second statement"),
        ("id = ? /* and more */", "second statement"),
        ("id in (select id from drives)", "second statement"),
        ("id = ? union select 1", "second statement"),
    ] {
        let problem = filter_problem(bad).unwrap_or("(none)");
        assert!(problem.contains(why), "{bad:?}: {problem}");
    }
}

/// `db_of` is the matrix, for every table of it and not for the tables of an example. The kit takes a column for one that a server can
/// write when the database is the servers', so no table that a server writes may live anywhere else.
#[test]
fn db_of_follows_the_authority_matrix_for_every_table() {
    for t in authority::TABLES {
        let want = match t.home {
            Home::One(db) => db,
            Home::Every => Db::Ctl,
        };
        assert_eq!(db_of(t.name), want, "{}", t.name);
        assert_eq!(Col::new(t.name, "x", Kind::Int).db, want);
        if t.verbs(Role::Node).writes() {
            assert_eq!(want.writer(), Writer::Nodes, "{}", t.name);
        }
    }
    assert_eq!(db_of("restore_requests"), Db::Fleet);
    assert_eq!(db_of("node_status"), Db::Tele);
    assert_eq!(db_of("node_logs"), Db::Bulk);
    assert_eq!(db_of("images"), Db::Rel);
    assert_eq!(db_of("node_tokens"), Db::Ctl);
    assert_eq!(db_of("drives"), Db::Accounts);
    assert_eq!(db_of("checkouts"), Db::Biz);
    assert_eq!(db_of("sites"), Db::Ops);
    assert_eq!(db_of("tax_journal"), Db::Biz);
    assert_eq!(
        db_of("leases"),
        Db::Ctl,
        "a table of every database reads as ctl's"
    );
    // the row number is never signed: the one cursor a node renumbers
    assert!(!Col::rowid("restore_requests").signed);
}

/// The two assertions of `select!` as functions, on selects the macro would refuse (the macro's own
/// refusal is `E0080`, in its doctests): the order, a filter column and the table are judged.
#[test]
fn a_select_that_orders_on_a_node_column_or_names_a_stranger_is_not_accepted() {
    const REQUESTED: Col = Col::new("restore_requests", "requested_at", Kind::Int);
    const ROWID: Col = Col::rowid("restore_requests");
    const ID: Col = Col::new("restore_requests", "id", Kind::Hex { max: 64 });
    let base = Select {
        cols: &[ID],
        from: "restore_requests",
        filter: "",
        decide_on: &[],
        order: &[(REQUESTED, Dir::Asc), (ID, Dir::Asc)],
        rows: 10,
    };
    assert!(base.decides_on_signed_only() && base.is_well_formed());
    assert!(
        !Select {
            order: &[(REQUESTED, Dir::Asc), (ROWID, Dir::Asc)],
            ..base
        }
        .decides_on_signed_only(),
        "a rowid order on a node-written table"
    );
    assert!(
        !Select {
            decide_on: &[ROWID],
            ..base
        }
        .decides_on_signed_only(),
        "a rowid filter on a node-written table"
    );
    assert!(
        !Select { rows: 0, ..base }.is_well_formed(),
        "no row at all"
    );
    assert!(!Select { cols: &[], ..base }.is_well_formed(), "no column");
    assert!(
        !Select {
            from: "node_tokens",
            ..base
        }
        .is_well_formed(),
        "columns of another table"
    );
    assert!(
        !Select {
            decide_on: &[NODE_ID],
            ..base
        }
        .is_well_formed(),
        "a decision column of another table"
    );
    const TOKEN_ROWID: Col = Col::rowid("node_tokens");
    assert!(
        (Select {
            cols: &[SEALED],
            from: "node_tokens",
            filter: "",
            decide_on: &[],
            order: &[(TOKEN_ROWID, Dir::Desc)],
            rows: 1,
        })
        .decides_on_signed_only(),
        "a rowid order on a table the nodes cannot write"
    );
}

/// Every way a cell can fail to read is an error: NULL, another type, a text that is no hex, bytes that
/// are no UTF-8 for a text, a word outside the list. Never an empty string, a zero or a shorter list.
#[test]
fn a_row_that_does_not_read_is_an_error_and_never_a_default() {
    let ok = decode_rows::<Token>(&answer(json!([[text("4142"), int(7)]]))).unwrap();
    assert_eq!(
        ok,
        [Token {
            sealed: "AB".into(),
            not_after: 7
        }]
    );
    let err = |rows: serde_json::Value| decode_rows::<Token>(&answer(rows)).unwrap_err();
    assert!(matches!(
        err(json!([[json_null(), int(7)]])),
        Error::Column(ColumnError::Null(c)) if c == "sealed"
    ));
    assert!(matches!(
        err(json!([[text("4142"), json_null()]])),
        Error::Column(ColumnError::Null(c)) if c == "not_after"
    ));
    assert!(matches!(
        err(json!([[text("4142"), text("7")]])),
        Error::Column(ColumnError::Type { col, .. }) if col == "not_after"
    ));
    assert!(matches!(
        err(json!([[int(5), int(7)]])),
        Error::Column(ColumnError::Type { col, .. }) if col == "sealed"
    ));
    assert!(matches!(
        err(json!([[text("zz"), int(7)]])),
        Error::Column(ColumnError::Type { col, want: "hex", .. }) if col == "sealed"
    ));
    // 0xFF is no UTF-8: a text column that held it reads as an error, its bytes read as bytes
    assert!(matches!(
        err(json!([[text("FF"), int(7)]])),
        Error::Column(ColumnError::Type {
            want: "UTF-8 text",
            ..
        })
    ));
    let bytes = Vec::<u8>::decode(&SEALED, &Value::Text("FF".into())).unwrap();
    assert_eq!(bytes, [0xFF]);
    // one bad row fails the read: the good rows beside it are not a list
    assert!(matches!(
        err(json!([[text("4142"), int(7)], [json_null(), int(8)]])),
        Error::Column(_)
    ));
    // a column the answer lacks (a table behind the code)
    let lacks = rows_from_json(&json!({"cols": [{"name": "not_after"}], "rows": [[int(7)]]}));
    assert!(matches!(
        decode_rows::<Token>(&lacks).unwrap_err(),
        Error::Column(ColumnError::Missing(c)) if c == "sealed"
    ));
    // more rows than the select's bound is an answer that does not fit, not a truncation
    let four = json!([
        [text("41"), int(1)],
        [text("42"), int(2)],
        [text("43"), int(3)],
        [text("44"), int(4)]
    ]);
    assert!(matches!(
        decode_rows::<Token>(&answer(four)).unwrap_err(),
        Error::TooMany { got: 4, bound: 3 }
    ));
    // an empty answer is an empty list
    assert_eq!(
        decode_rows::<Token>(&answer(json!([]))).unwrap(),
        Vec::<Token>::new()
    );
}

/// A nullable column reads as an `Option`, and only a nullable one: NULL in a column that is not is an
/// error even when the code asks for an `Option`.
#[test]
fn a_nullable_column_reads_as_an_option_and_a_plain_one_never_does() {
    let maybe = Col::new("node_tokens", "created_at", Kind::Int).nullable();
    let plain = Col::new("node_tokens", "created_at", Kind::Int);
    assert_eq!(Option::<i64>::decode(&maybe, &Value::Null), Ok(None));
    assert_eq!(
        Option::<i64>::decode(&maybe, &Value::Integer(4)),
        Ok(Some(4))
    );
    assert_eq!(
        Option::<i64>::decode(&plain, &Value::Null),
        Err(ColumnError::Null("created_at".into()))
    );
    assert_eq!(
        i64::decode(&maybe, &Value::Null),
        Err(ColumnError::Null("created_at".into())),
        "a nullable column read as a plain integer is still no zero"
    );
}

/// A transport that answers every request with one status and body.
struct Canned(u16, String);

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Canned {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let (status, body) = (self.0, self.1.clone().into_bytes());
        Box::pin(async move { Ok((status, body)) })
    }
}

fn pipeline(result: serde_json::Value) -> String {
    json!({"results": [
        {"type": "ok", "response": {"type": "execute", "result": result}},
        {"type": "ok", "response": {"type": "close"}},
    ]})
    .to_string()
}

/// Through the client: rows are found, `one` is absent for no row, and a database that fails, a
/// table that is behind and a row that does not read are `Failed` (never absent, never an empty list).
#[cfg(not(target_family = "wasm"))]
#[test]
fn the_client_answers_found_absent_or_failed() {
    let rows = |c: &Client<Canned>| ready(c.rows::<Token>(vec![Value::Integer(1)]));
    let one = |c: &Client<Canned>| ready(c.one::<Token>(vec![Value::Integer(1)]));
    let found = Client::new(
        Canned(
            200,
            pipeline(json!({
                "cols": [{"name": "sealed"}, {"name": "not_after"}],
                "rows": [[text("4142"), int(7)], [text("4344"), int(5)]],
            })),
        ),
        "libsql://db.example",
        None,
    );
    assert_eq!(
        rows(&found),
        Read::Found(vec![
            Token {
                sealed: "AB".into(),
                not_after: 7
            },
            Token {
                sealed: "CD".into(),
                not_after: 5
            }
        ])
    );
    assert_eq!(
        one(&found),
        Read::Found(Token {
            sealed: "AB".into(),
            not_after: 7
        }),
        "the first row"
    );

    let none = Client::new(
        Canned(
            200,
            pipeline(json!({"cols": [{"name": "sealed"}, {"name": "not_after"}], "rows": []})),
        ),
        "libsql://db.example",
        None,
    );
    assert_eq!(rows(&none), Read::Found(Vec::new()));
    assert_eq!(one(&none), Read::Absent, "no row is absent");

    // the database says no: Failed, with its words
    let down = Client::new(
        Canned(503, "unavailable".into()),
        "libsql://db.example",
        None,
    );
    assert!(rows(&down).failure().is_some_and(|w| w.contains("503")));
    assert!(one(&down).is_failed(), "a failed read is not an absent row");

    // a table the database lacks is a Failed read, and the error the typed form returns keeps its kind
    let behind = Client::new(
        Canned(
            200,
            json!({"results": [
                {"type": "error", "error": {"message": "SQLite error: no such table: node_tokens"}},
                {"type": "ok", "response": {"type": "close"}},
            ]})
            .to_string(),
        ),
        "libsql://db.example",
        None,
    );
    assert!(one(&behind).is_failed());
    let typed = ready(behind.try_one::<Token>(vec![Value::Integer(1)]));
    assert!(
        matches!(&typed, Err(Error::Db(e)) if e.is_schema_gap()),
        "{typed:?}"
    );

    // a row that does not decode is Failed: the sealed column is NULL
    let bad = Client::new(
        Canned(
            200,
            pipeline(json!({
                "cols": [{"name": "sealed"}, {"name": "not_after"}],
                "rows": [[json_null(), int(7)]],
            })),
        ),
        "libsql://db.example",
        None,
    );
    assert!(rows(&bad).failure().is_some_and(|w| w.contains("sealed")));
    assert!(one(&bad).is_failed());
}

/// A verifier of the test: the crate's sealed trait is implemented here because this module is inside
/// the crate; a crate outside cannot (`Sealed` is private).
struct Holds(bool);

impl super::sealed::Sealed for Holds {}

impl Verifier<i64> for Holds {
    fn holds(&self, _value: &i64) -> bool {
        self.0
    }
}

/// A node-written value decides nothing until a verifier holds it: `verify` gives a `Verified`, or
/// `Unverified` and the value is gone; nothing else opens a `NodeWritten`.
#[test]
fn a_node_written_value_is_opened_only_by_a_verifier_that_holds_it() {
    const AS_OF: Col = Col::new("restore_requests", "as_of", Kind::Int);
    const NODE: NodeCol = crate::node_col!(AS_OF);
    let rows =
        rows_from_json(&json!({"cols": [{"name": "as_of"}], "rows": [[int(42)], [json_null()]]}));
    let strict = |i: usize| Strict(rows.iter().nth(i).expect("a row"));
    let word = strict(0).node::<i64>(&NODE).unwrap();
    let verified = word.verify(&Holds(true)).unwrap();
    assert_eq!(*verified.get(), 42);
    assert_eq!(verified.into_inner(), 42);
    let refused = strict(0).node::<i64>(&NODE).unwrap().verify(&Holds(false));
    assert_eq!(refused, Err(Unverified));
    // a node-written NULL is an error at the read, before any verifier is asked
    assert!(matches!(
        strict(1).node::<i64>(&NODE),
        Err(ColumnError::Null(c)) if c == "as_of"
    ));
}

/// `signed` of a column is generated from the authority matrix and typed nowhere (ARCH31R-7): a table a key
/// signs has its columns signed but the ones the matrix lists as left out of the signature, a table no key
/// signs has none, the row number never is - and the rule holds for EVERY table of the matrix.
#[test]
fn signed_is_generated_from_the_matrix_for_every_table() {
    use crate::authority::Auth;
    for t in authority::TABLES {
        let by_a_key = matches!(
            t.auth,
            Auth::MasterSigned | Auth::MasterMac | Auth::NodeSigned
        );
        for name in ["id", "status", "x"] {
            let want = by_a_key && !t.mutable_unsigned.contains(&name);
            assert_eq!(
                Col::new(t.name, name, Kind::Int).signed,
                want,
                "{}.{name}",
                t.name
            );
        }
        assert!(!Col::rowid(t.name).signed, "{}: the row number", t.name);
    }
    // the cases the examples of the kit stand on
    assert!(Col::new("restore_requests", "id", Kind::Int).signed);
    assert!(Col::new("restore_requests", "requested_at", Kind::Int).signed);
    assert!(
        !Col::new("restore_requests", "status", Kind::Int).signed,
        "the word a node token writes is no signed column"
    );
    assert!(
        !Col::new("node_tokens", "sealed", Kind::Int).signed,
        "a table the token server writes and nobody signs"
    );
}

const BAD_ORDER: Select = Select {
    cols: &[Col::new("restore_requests", "id", Kind::Hex { max: 8 })],
    from: "restore_requests",
    filter: "",
    decide_on: &[],
    order: &[(Col::rowid("restore_requests"), Dir::Asc)],
    rows: 10,
};

/// The three assertions are inside the constructor: called at run time `Checked::new` panics with their
/// sentences (in a constant it is `E0080`, in the doctests): an order on a node-written row number, an
/// answer past the control database's limit and a column of another table.
#[test]
#[should_panic(expected = "order, cursor or filter on a column its writer controls")]
fn checked_new_refuses_an_order_on_a_node_written_column() {
    let _ = Checked::new(BAD_ORDER);
}

#[test]
#[should_panic(expected = "worst answer over the limit of the control database")]
fn checked_new_refuses_an_answer_past_the_limit() {
    let _ = Checked::new(Select {
        rows: 1_000_000,
        order: &[],
        ..BAD_ORDER
    });
}

#[test]
#[should_panic(expected = "a select reads at least one row of columns of its own table")]
fn checked_new_refuses_a_column_of_another_table() {
    let _ = Checked::new(Select {
        from: "node_tokens",
        order: &[],
        ..BAD_ORDER
    });
}

const GOOD_ORDER: Select = Select {
    order: &[
        (
            Col::new("restore_requests", "requested_at", Kind::Int),
            Dir::Asc,
        ),
        (
            Col::new("restore_requests", "id", Kind::Hex { max: 8 }),
            Dir::Asc,
        ),
    ],
    ..BAD_ORDER
};

/// And accepts what holds: the same select ordered by the signed stamp and the signed key.
#[test]
fn checked_new_accepts_a_select_that_holds() {
    let ok = Checked::new(GOOD_ORDER);
    assert_eq!(ok.rows, 10);
    assert!(ok.sql().ends_with("limit 10"), "{}", ok.sql());
}

/// ARCH31-4P U1 (ARCH29 9.12.3, 4.1): a select reads columns of one database, the one of its table. The kit builds a column's database from the
/// matrix; a column that says another one is what the assertion of `Checked::new` refuses (the doctests of `Checked` are the `E0080`).
#[test]
fn arch31_4p_a_column_of_another_database_is_not_one_database() {
    const ID: Col = Col::new("checkouts", "id", Kind::Hex { max: 64 });
    const STRAY: Col = Col {
        db: Db::Accounts,
        ..ID
    };
    let base = Select {
        cols: &[ID],
        from: "checkouts",
        filter: "",
        decide_on: &[],
        order: &[(ID, Dir::Asc)],
        rows: 10,
    };
    assert!(base.is_one_database());
    assert!(
        !Select {
            cols: &[ID, STRAY],
            ..base
        }
        .is_one_database(),
        "a column"
    );
    assert!(
        !Select {
            decide_on: &[STRAY],
            ..base
        }
        .is_one_database(),
        "a column the read decides on"
    );
    assert!(
        !Select {
            order: &[(STRAY, Dir::Asc)],
            ..base
        }
        .is_one_database(),
        "a column of the order"
    );
}

use azlin_proto::acme::node::TlsRequest;
use azlin_proto::args;
use azlin_proto::keys::Seed;
use azlin_proto::units::UnixSecs;

use super::*;

/// The files of the store that ask the control database.
const ASKS: &[&str] = &[
    "canary.rs",
    "coldexport.rs",
    "compaction.rs",
    "control.rs",
    "disklife.rs",
    "inventory.rs",
    "map.rs",
    "meta/registry/operator.rs",
    "node_token.rs",
    "repair.rs",
    "s3/mod.rs",
    "status.rs",
    "tls_node.rs",
];

fn store() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/s3d")
}

/// The texts in quotes of a source file before its tests, each with its line.
fn quoted(source: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = source.chars().collect();
    let (mut at, mut line) = (0, 1);
    let mut found = Vec::new();
    while at < chars.len() {
        match chars[at] {
            '\n' => line += 1,
            '/' if chars.get(at + 1) == Some(&'/') => {
                while at + 1 < chars.len() && chars[at + 1] != '\n' {
                    at += 1;
                }
            }
            // a sign in single quotes; a lifetime has no second one
            '\'' if chars.get(at + 1) == Some(&'\\') => at += 3,
            '\'' if chars.get(at + 2) == Some(&'\'') => at += 2,
            '"' => {
                let (begin, mut text) = (line, String::new());
                at += 1;
                while at < chars.len() && chars[at] != '"' {
                    match (chars[at], chars.get(at + 1)) {
                        // the text goes on at the first word of the next line
                        ('\\', Some('\n')) => {
                            line += 1;
                            at += 1;
                            while chars.get(at + 1).is_some_and(|c| c.is_whitespace()) {
                                at += 1;
                            }
                        }
                        ('\\', Some(next)) => {
                            text.push(*next);
                            at += 1;
                        }
                        (c, _) => {
                            line += usize::from(c == '\n');
                            text.push(c);
                        }
                    }
                    at += 1;
                }
                found.push((begin, text));
            }
            _ => {}
        }
        at += 1;
    }
    found
}

/// A text with one sign wherever a value goes in: the lists, the clock of the database, a limit.
fn with_gaps(text: &str) -> String {
    let mut gaps = String::new();
    let mut rest = text.replace(DB_NOW_SQL, "{}");
    if let Some((words, number)) = rest.clone().rsplit_once("limit ") {
        if number.chars().all(|c| c.is_ascii_digit()) {
            rest = format!("{words}limit {{}}");
        }
    }
    let mut rest = rest.as_str();
    while let Some((before, after)) = rest.split_once('{') {
        gaps.push_str(before);
        gaps.push_str("{}");
        rest = after.split_once('}').map_or("", |(_, after)| after);
    }
    gaps + rest
}

fn is_a_statement(text: &str) -> bool {
    ["select ", "insert ", "update ", "delete ", "with "]
        .iter()
        .any(|word| text.starts_with(word))
        && [" from ", " into ", " set "]
            .iter()
            .any(|word| text.contains(word))
}

#[test]
fn every_statement_in_the_source_is_on_the_list() {
    let listed: Vec<String> = Statement::ALL
        .iter()
        .map(|s| with_gaps(&s.text()))
        .collect();
    let mut missing = Vec::new();
    let mut read = 0;
    for file in ASKS {
        let source = std::fs::read_to_string(store().join(file)).unwrap();
        let code = source.split("\nmod tests {").next().unwrap();
        for (line, text) in quoted(code) {
            // the list calls these two for their text
            let is_a_function = file == &"map.rs" && text.contains("from cluster_maps");
            if is_a_statement(&text) && !is_a_function {
                read += 1;
                if !listed.contains(&with_gaps(&text)) {
                    missing.push(format!("{file}:{line}: {text}"));
                }
            }
        }
    }
    assert!(read > 50, "only {read} statements were found");
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn a_file_that_asks_the_control_database_is_read_for_its_statements() {
    fn look(folder: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(store()).unwrap().display().to_string();
            let is_test = ["_test.rs", "_tests.rs", "tests.rs"]
                .iter()
                .any(|end| name.ends_with(end));
            if path.is_dir() {
                look(&path, found);
            } else if name.ends_with(".rs") && !is_test {
                let source = std::fs::read_to_string(&path).unwrap();
                let code = source
                    .split("\nmod tests {")
                    .next()
                    .unwrap()
                    .replace(char::is_whitespace, "");
                if code.contains("control.client()") || code.contains("ControlClient") {
                    found.push(name.replace('\\', "/"));
                }
            }
        }
    }
    let mut found = Vec::new();
    look(&store(), &mut found);
    found.retain(|name| {
        // it makes the client, or hands the store a statement of the list
        name != "node_rows.rs" && name != "mod.rs" && !ASKS.contains(&name.as_str())
    });
    assert!(found.is_empty(), "{found:?} is not in ASKS");
}

#[test]
fn a_statement_that_another_crate_builds_is_on_the_list() {
    let texts = Texts::new();
    let seed = Seed::generate();
    let position = latch::Position {
        stamp: Value::Integer(5),
        kind: "text".to_string(),
        id_prefix: vec![1, 2],
    };
    let page = |after| latch::page_stmt(Some(&[3, 4]), after, latch::PageClock::Database);
    let certificate = TlsRequest {
        node_id: 7,
        csr_pem: "csr".to_string(),
        key_sha256: "k".to_string(),
        names: "n7.test".to_string(),
        created_at: 1,
        sig: "s".to_string(),
    };
    let at = UnixSecs::new(3_600);
    let built = [
        (certificate.upsert(), Statement::AskCertificate),
        (
            azlin_proto::nodesig::frozen_insert(&seed, 7, "b", "s", at),
            Statement::Freeze,
        ),
        (
            azlin_proto::fill::insert(1, "b", at, "s"),
            Statement::BucketFill,
        ),
        (
            azlin_proto::stmts::node_event_once(7, at, "info", "k", "m", 1),
            Statement::Event,
        ),
        (latch::db_now_stmt(), Statement::DatabaseClock),
        (page(None), Statement::RestoresFirst),
        (page(Some(&position)), Statement::RestoresNext),
    ];
    for (stmt, statement) in built {
        let (found, lists) = texts
            .find(&stmt.sql)
            .unwrap_or_else(|| panic!("{}", stmt.sql));
        assert_eq!(found, statement);
        assert_eq!(texts.sql(found, &lists).unwrap(), stmt.sql);
        let step = Step::of(&texts, &stmt).unwrap();
        let sent = step.stmt(&texts, 7, Tests::No).unwrap();
        assert_eq!(
            (sent.sql, sent.args),
            (stmt.sql, stmt.args),
            "{statement:?}"
        );
    }
}

/// Lists that fit `statement`, and its text with them.
fn filled(texts: &Texts, statement: Statement) -> (Vec<List>, String) {
    let (_, pieces) = texts
        .texts
        .iter()
        .find(|(name, _)| *name == statement)
        .unwrap();
    let lists: Vec<List> = pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Words(_) => None,
            Piece::Numbers => Some(List::Numbers(vec![1, -2, 30])),
            Piece::Marks => Some(List::Marks(3)),
        })
        .collect();
    let sql = texts.sql(statement, &lists).unwrap();
    (lists, sql)
}

#[test]
fn every_statement_comes_out_as_it_went_in() {
    let texts = Texts::new();
    for statement in Statement::ALL {
        let (lists, sql) = filled(&texts, *statement);
        assert_eq!(texts.find(&sql), Some((*statement, lists)), "{sql}");
        let name = serde_json::to_string(statement).unwrap();
        assert_eq!(
            serde_json::from_str::<Statement>(&name).unwrap(),
            *statement
        );
    }
}

#[test]
fn the_database_understands_every_statement() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(azlin_proto::schema::CTL_SET).unwrap();
    let texts = Texts::new();
    for statement in Statement::ALL {
        let (_, sql) = filled(&texts, *statement);
        if let Err(why) = db.prepare(&sql) {
            panic!("{statement:?}: {why}");
        }
    }
}

/// The operator can give each database an address of its own (`azctl db move`). A statement that joins the tables of two of them works no
/// more from that day on. These two still do; a new one belongs into two statements.
#[test]
fn a_statement_asks_one_database() {
    let texts = Texts::new();
    let of_two = Statement::ALL.iter().filter(|statement| {
        let (_, sql) = filled(&texts, **statement);
        azlin_proto::dbs::databases_of(&sql).len() > 1
    });
    let of_two: Vec<_> = of_two.copied().collect();
    assert_eq!(of_two, [Statement::FrozenBytes, Statement::QuotaUsage]);
}

#[test]
fn a_text_that_is_not_on_the_list_is_not_sent() {
    let texts = Texts::new();
    for sql in [
        "select * from accounts",
        "select * from node_config; drop table nodes",
        "select * from blocks where id in (1) or 1=1 --)",
        "select * from blocks where id in (select id from blocks)",
        "select * from blocks where id in (1,)",
        "select * from blocks where id in (1",
        "select * from node_config ",
        "",
    ] {
        let refused = Step::of(&texts, &Stmt::new(sql, Vec::new())).unwrap_err();
        assert!(
            matches!(refused, Refused::NotOnTheList(_)),
            "{sql}: {refused:?}"
        );
    }
    assert!(Step::of(
        &texts,
        &Stmt::new("select * from blocks where id in (1,2)", Vec::new())
    )
    .is_ok());
}

#[test]
fn a_step_has_the_lists_of_its_statement() {
    let texts = Texts::new();
    let step = |statement, lists| Step {
        statement,
        lists,
        args: Vec::new(),
    };
    let numbers = || List::Numbers(vec![1]);
    for wrong in [
        step(Statement::Buckets, vec![]),
        step(Statement::Buckets, vec![numbers(), numbers()]),
        step(Statement::Buckets, vec![List::Marks(1)]),
        step(Statement::Settings, vec![numbers()]),
        step(Statement::RestoresFirst, vec![numbers()]),
        Step {
            args: vec![serde_json::json!({"type": "text"})],
            ..step(Statement::Settings, vec![])
        },
    ] {
        let refused = wrong.stmt(&texts, 7, Tests::No).unwrap_err();
        assert_eq!(refused, Refused::DoesNotFit(wrong.statement));
    }
    assert!(step(Statement::Buckets, vec![numbers()])
        .stmt(&texts, 7, Tests::No)
        .is_ok());
}

#[test]
fn a_server_reports_about_itself_only() {
    let texts = Texts::new();
    for statement in Statement::ALL {
        let Own::Arg(at) = statement.own() else {
            continue;
        };
        let (lists, _) = filled(&texts, *statement);
        let sent = |named: Value| {
            let mut args = vec![Value::Integer(9); 16];
            args[at] = named;
            let step = Step {
                statement: *statement,
                lists: lists.clone(),
                args: args.iter().map(Value::to_json).collect(),
            };
            step.stmt(&texts, 7, Tests::No).map(|_| ())
        };
        assert_eq!(sent(Value::Integer(7)), Ok(()), "{statement:?}");
        for named in [
            Value::Integer(8),
            Value::Text("7".to_string()),
            Value::Float(7.0),
            Value::Null,
        ] {
            assert_eq!(sent(named), Err(Refused::AnotherServer(*statement)));
        }
        let none = Step {
            statement: *statement,
            lists: lists.clone(),
            args: Vec::new(),
        };
        assert_eq!(
            none.stmt(&texts, 7, Tests::No).unwrap_err(),
            Refused::AnotherServer(*statement)
        );
    }
}

/// The position in [`Own`] is the one that the text says, and a new report about a server says whose it is.
#[test]
fn the_number_of_the_server_is_where_the_text_has_it() {
    // the fold of the leader writes for the servers of its block
    let folds = [
        Statement::FoldEvents,
        Statement::FoldDiskHealth,
        Statement::DropDiskHealth,
        Statement::DropEventDays,
    ];
    for statement in Statement::ALL {
        let text = statement.text();
        let is_a_change = !text.starts_with("select ");
        let column = ["report_node", "node_id"]
            .into_iter()
            .find(|name| text.contains(name));
        let Some(column) = column.filter(|_| is_a_change) else {
            continue;
        };
        if folds.contains(statement) {
            assert_eq!(statement.own(), Own::Nobody, "{statement:?}");
            continue;
        }
        let Own::Arg(at) = statement.own() else {
            panic!("{statement:?} does not say whose report it is")
        };
        let named = if text.starts_with("insert") {
            let (_, columns) = text.split_once('(').unwrap();
            let (columns, _) = columns.split_once(')').unwrap();
            columns
                .split(',')
                .position(|name| name.trim() == column)
                .unwrap()
        } else {
            let (before, _) = text.split_once(&format!("{column} = ?")).unwrap();
            before.matches('?').count()
        };
        assert_eq!(at, named, "{statement:?}: {text}");
    }
}

#[test]
fn only_a_test_build_makes_a_bucket() {
    let texts = Texts::new();
    let bucket = Stmt::new(
        "update buckets set deleted_at = ? where name = ?",
        args![1i64, "b"],
    );
    let step = Step::of(&texts, &bucket).unwrap();
    assert_eq!(
        step.stmt(&texts, 7, Tests::No).unwrap_err(),
        Refused::OnlyInTests(Statement::DropTestBucket)
    );
    assert_eq!(
        step.stmt(&texts, 7, Tests::Allowed).unwrap().sql,
        bucket.sql
    );
}

//! ARCH31-4P U1 (ARCH29 9.12.3 and 9.12.5; planning/architecture.md 4.1 one writer each, D37): the source gates of the private databases.
//!
//! One reader of every statement of the code (QUALITY rule 2): the lexer of the gate kit reads the non-test code of the six crates, the two
//! Workers and the GUI, and `hrana::tables_of` (through `authority::databases_of`) says which databases each string literal that is SQL goes to.
//!
//! 1. **No statement names a table of another database.** A literal whose tables live in two databases cannot go through the handle of either (the
//!    guard of a `Handle` refuses it before it is sent), so each is listed in [`CROSS_ALLOWED`] with the read that replaces it (9.12.2 A1..A11), and
//!    the list is EMPTY from unit U5. **The composed-SQL rule (4PD-10):** a `{}` in a table position is a statement whose tables the source does not
//!    say; a `{NAME}` that is a `const` of the same crate is read through the const's text, a positional `{}` through every SQL const the same item
//!    names (`KNOB_COLUMNS` spliced into `find_drive`), and one that stays unresolved is listed in [`COMPOSED`] with why: the runtime guard, which
//!    sees the final text, covers it.
//! 2. **A node names no private table, by module (4PD-9).** The modules of `azlin-proto` whose non-test literals name a table of `ops`, `accounts`
//!    or `biz` are computed; the modules the node (`azinit`) imports must not be among them, except those in [`MOVE_PENDING`], which say which unit
//!    ends them.
//!
//! What it does not see, stated: a statement assembled from several literals (a `push_str` of a fragment) is read by the literal that starts with a
//! verb; a table named by a `String` built at run time is the guard's. Both gates run in report mode until U5: a failure prints the rows to
//! paste into the lists, and a row of a list that no longer matches code is a stale allowance and fails too.

use std::collections::{BTreeMap, BTreeSet};

use crate::authority::databases_of;
use crate::pins::gate::{self, Root};
use crate::pins::source::{self, Item, Tok};
use crate::q::Db;

/// The code the gates read: production code (comments and test items blanked) of every crate, the Workers and the GUI.
const ROOTS: [Root; 4] = [
    Root {
        dir: "iso/crates",
        min_files: 300,
    },
    Root {
        dir: "iso/azworker/token/src",
        min_files: 1,
    },
    Root {
        dir: "iso/azworker/watcher/src",
        min_files: 1,
    },
    Root {
        dir: "apps/azctl/src",
        min_files: 40,
    },
];

/// The statements of today's code that name the tables of two databases, `(file, item, the read that replaces it)`: the eleven of 9.12.2 A1..A11. A
/// row is the item (a function, or the constant that holds the statement) in the file. This list is EMPTY from unit U5.
const CROSS_ALLOWED: &[(&str, &str, &str)] = &[
    (
        "iso/crates/azlin-token/src/archive.rs",
        "lock_lapsed",
        "A1: the page of lapsed drives on signed columns in accounts, buckets read in ctl",
    ),
    (
        "iso/crates/azlin-token/src/ban.rs",
        "lock_bans",
        "A2: the sweep of the MAC'd LockDue rows in accounts, the bucket in ctl",
    ),
    (
        "iso/crates/azlin-token/src/drives.rs",
        "read_only_lapsed",
        "A4: as A1",
    ),
    (
        "iso/crates/azctl/src/ctl/drives.rs",
        "BANS_SQL",
        "A6: the drives page from accounts, then the buckets of the page from ctl",
    ),
    (
        "iso/crates/azctl/src/ctl/drives.rs",
        "FACTS_SQL",
        "A7: three point reads in order: the drive, the bucket, the block",
    ),
    (
        "iso/crates/azctl/src/ctl/archive.rs",
        "FACTS_SQL",
        "A8: as A7",
    ),
    (
        "iso/crates/azctl/src/ctl/connections.rs",
        "report",
        "A10: two statements, two numbers (D37: a count is a report, not a transaction)",
    ),
    (
        "iso/crates/azctl/src/ctl/ops.rs",
        "report_doc",
        "A11: as A10",
    ),
    // the servers' databases, which lie beside `ctl`: each row goes before `rel`, `fleet` or `tele` can move
    (
        "iso/crates/azctl/src/ctl/approvers.rs",
        "IMAGES_IN_USE",
        "azctl::ctl::running: the servers in ctl, what each says in tele, the images in rel",
    ),
    (
        "iso/crates/azinit/src/s3d/control.rs",
        "poll_snapshot",
        "the buckets that are held in ctl, then their rows in fleet",
    ),
    (
        "iso/crates/azlin-proto/src/watcher.rs",
        "read_tables_noting",
        "the servers and the tokens made for them in ctl, the end of the one in use in tele",
    ),
];

/// The statements that put a table's name in at run time, `(file, item, why the guard and not the source covers it)`: a `{}` in a table position that no
/// const of the crate resolves. Each is a statement the guard of a `Handle` reads in its final text.
const COMPOSED: &[(&str, &str, &str)] = &[
    (
        "iso/crates/azctl/src/ctl/backup.rs",
        "drill",
        "the tables of an export, by name",
    ),
    (
        "iso/crates/azctl/src/ctl/backup.rs",
        "existing_rows",
        "the tables of an export, by name",
    ),
    (
        "iso/crates/azctl/src/ctl/backup.rs",
        "loaded",
        "the tables of an export, by name",
    ),
    (
        "iso/crates/azctl/src/ctl/control.rs",
        "apply_migrations",
        "MIGRATIONS' tables, one `alter table` each",
    ),
    (
        "iso/crates/azctl/src/ctl/control.rs",
        "copy_target_columns",
        "nodes and sites, by name",
    ),
    (
        "iso/crates/azctl/src/ctl/prices.rs",
        "insert_signed",
        "price_drafts or price_rates, by name",
    ),
    (
        "iso/crates/azctl/src/ctl/servers.rs",
        "put_sealed",
        "the table of the server kind, by name",
    ),
    (
        "iso/crates/azinit/src/s3d/meta/db.rs",
        "migrate",
        "the node's own tables",
    ),
    (
        "iso/crates/azinit/src/s3d/meta/logstore.rs",
        "open_copy",
        "the node's own tables",
    ),
    (
        "iso/crates/azlin-proto/src/backup.rs",
        "read_table",
        "any table of an export, by name",
    ),
    (
        "iso/crates/azlin-proto/src/hrana.rs",
        "add_missing_columns",
        "the tables of the schema file given, by name",
    ),
    (
        "iso/crates/azlin-proto/src/q.rs",
        "sql",
        "the table of a typed select, by name",
    ),
    (
        "iso/crates/azlin-token/src/ban.rs",
        "add_ban_columns",
        "a column list",
    ),
    (
        "iso/crates/azctl/src/ctl/box_keys.rs",
        "in_older_form",
        "one of the constants SEALED: the operator's tables and columns sealed to his keys, never input",
    ),
    (
        "iso/crates/azctl/src/ctl/box_keys.rs",
        "reseal",
        "one of the constants SEALED: the operator's tables and columns sealed to his keys, never input",
    ),
    (
        "iso/crates/azlin-token/src/close.rs",
        "forget",
        "a list in the function: the tables of `accounts` that name the drive",
    ),
];

/// The modules of `azlin-proto` that name a private table and that the node imports until the unit that ends it, `(module, the unit)`. The list only goes down.
const MOVE_PENDING: &[(&str, &str)] = &[
    ("watcher", "U4: the watcher reads the two counters from ctl.service_status and no payment table (and EXPORT_NODES_KEY moves out)"),
];

/// Whether a string literal is a statement: it starts with a verb of one and the word that makes it a statement, in lower case (the code's SQL) or in upper case. Prose
/// that begins like one (`create {c}` of a plan, `Create the block`, `update {}'s nodes row`) is none.
fn is_sql(literal: &str) -> bool {
    let lower = literal.trim_start().to_ascii_lowercase();
    let mut words = lower.split_whitespace();
    let (first, second) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    match first {
        "select" => true,
        "with" => lower.contains(" as (") || lower.contains(" as("),
        "insert" => matches!(second, "into" | "or"),
        "replace" => second == "into",
        "delete" => second == "from",
        "update" => lower.contains(" set "),
        "create" | "drop" | "alter" => matches!(
            second,
            "table" | "index" | "unique" | "trigger" | "view" | "virtual" | "temp" | "temporary"
        ),
        _ => false,
    }
}

/// The crate a file belongs to, as a gate names it: `azlin-token`, `azworker-token`, `apps-azctl`.
fn crate_of(rel: &str) -> String {
    let mut parts = rel.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("iso"), Some("crates"), Some(c)) => c.to_string(),
        (Some("iso"), Some("azworker"), Some(w)) => format!("azworker-{w}"),
        (Some(a), Some(b), _) => format!("{a}-{b}"),
        _ => rel.to_string(),
    }
}

fn is_const_name(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_uppercase())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The `{..}` placeholders of a literal: `(the name inside, whether a table position follows the word before it)`.
fn placeholders(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut rest = text;
    let mut before = String::new();
    while let Some(open) = rest.find('{') {
        before.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let name = rest[open + 1..open + close]
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let word = before
            .trim_end()
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let in_table_position =
            matches!(word.as_str(), "from" | "join" | "into" | "update" | "table");
        out.push((name, in_table_position));
        before.push('?');
        rest = &rest[open + close + 1..];
    }
    out
}

/// One statement of the code and what the gates know of it.
struct Statement {
    rel: String,
    item: String,
    /// The databases its tables live in, with the tables its composed parts add.
    dbs: BTreeSet<Db>,
    /// A `{}` in a table position that nothing resolves.
    unresolved: bool,
}

/// Every statement of the production code, read once.
fn statements() -> Vec<Statement> {
    let files = gate::files(&ROOTS);
    // the SQL constants of each crate, by name: what a `{NAME}` or a positional `{}` of the same crate may stand for
    let mut consts: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut parsed = Vec::new();
    for f in &files {
        let toks = source::lex(&f.text);
        let items = source::items(&toks);
        for item in &items {
            if item.toks.first().is_some_and(|t| t.is_ident("const")) && is_const_name(&item.name) {
                let text: Vec<&str> = item.strings().collect();
                if !text.is_empty() {
                    consts.insert((crate_of(&f.rel), item.name.clone()), text.join(""));
                }
            }
        }
        parsed.push((f.rel.clone(), items));
    }
    let mut out = Vec::new();
    for (rel, items) in &parsed {
        let krate = crate_of(rel);
        for item in items {
            for literal in item.strings().filter(|s| is_sql(s)) {
                out.push(read(rel, &krate, item, literal, &consts));
            }
        }
    }
    out
}

fn read(
    rel: &str,
    krate: &str,
    item: &Item,
    literal: &str,
    consts: &BTreeMap<(String, String), String>,
) -> Statement {
    let mut dbs: BTreeSet<Db> = databases_of(literal).into_iter().collect();
    let mut unresolved = false;
    let named = |n: &str| consts.get(&(krate.to_string(), n.to_string()));
    // the SQL constants this item names: what a positional `{}` may stand for
    let used: Vec<&String> = item
        .toks
        .iter()
        .filter_map(Tok::ident)
        .filter(|n| *n != item.name && is_const_name(n))
        .filter_map(&named)
        .filter(|text| text.contains(' '))
        .collect();
    for (name, table_position) in placeholders(literal) {
        let text = if name.is_empty() { None } else { named(&name) };
        match (text, table_position) {
            // a const that is a table's name
            (Some(t), true) if !t.contains(' ') => {
                dbs.extend(databases_of(&format!("select * from {t}")));
            }
            (Some(t), _) => dbs.extend(databases_of(t)),
            (None, true) => unresolved = true,
            (None, false) => {
                if name.is_empty() {
                    for text in &used {
                        dbs.extend(databases_of(text));
                    }
                }
            }
        }
    }
    Statement {
        rel: rel.to_string(),
        item: item.name.clone(),
        dbs,
        unresolved,
    }
}

/// The rows of `found` that are not in `listed`, and the rows of `listed` that are not in `found`, each in the form of the list.
fn compare(
    found: &BTreeSet<(String, String)>,
    listed: &[(&str, &str, &str)],
    what: &str,
) -> Vec<String> {
    let listed_keys: BTreeSet<(String, String)> = listed
        .iter()
        .map(|(f, i, _)| (f.to_string(), i.to_string()))
        .collect();
    let mut wrong = Vec::new();
    for (f, i) in found.difference(&listed_keys) {
        wrong.push(format!("not in {what}: (\"{f}\", \"{i}\", \"why\"),"));
    }
    for (f, i) in listed_keys.difference(found) {
        wrong.push(format!("{what} lists (\"{f}\", \"{i}\") and no statement of the code is one any more: delete the row"));
    }
    wrong
}

/// 1. No statement of the production code names the tables of two databases but the eleven that are listed, and no statement composes a table's
///    name at run time but the ones that are listed (ARCH29 9.12.3, 9.12.5; 4.1 one writer each, D37).
#[test]
fn arch31_4p_no_statement_names_a_table_of_another_database() {
    let all = statements();
    assert!(
        all.len() > 600,
        "the gate reads the statements of the code: {}",
        all.len()
    );
    let cross: BTreeSet<(String, String)> = all
        .iter()
        .filter(|s| s.dbs.len() > 1)
        .map(|s| (s.rel.clone(), s.item.clone()))
        .collect();
    let composed: BTreeSet<(String, String)> = all
        .iter()
        .filter(|s| s.unresolved)
        .map(|s| (s.rel.clone(), s.item.clone()))
        .collect();
    let mut wrong = compare(&cross, CROSS_ALLOWED, "CROSS_ALLOWED");
    wrong.extend(compare(&composed, COMPOSED, "COMPOSED"));
    assert!(wrong.is_empty(), "statements that name the tables of two databases, or compose a table's name, without a row:\n{}", wrong.join("\n"));
}

/// The negative controls of the gate: a literal that names two databases is read as one, a table's name that is a const of the crate is resolved through
/// it, a positional placeholder through the SQL consts of its item, and prose that begins like a statement is not one.
#[test]
fn arch31_4p_the_gate_reads_what_it_is_asked_to() {
    let item = |name: &str, toks: Vec<Tok>| Item {
        owner: None,
        name: name.to_string(),
        toks,
    };
    let consts: BTreeMap<(String, String), String> = [
        (("k".to_string(), "TABLE".to_string()), "drives".to_string()),
        (
            ("k".to_string(), "KNOB".to_string()),
            "(select value from node_config where key = ?1) as v".to_string(),
        ),
    ]
    .into_iter()
    .collect();
    let it = item("f", vec![Tok::Ident("KNOB".into())]);
    let two = read(
        "f.rs",
        "k",
        &it,
        "select * from drives d join checkouts c on c.id = d.id",
        &consts,
    );
    assert_eq!(two.dbs, BTreeSet::from([Db::Accounts, Db::Biz]));
    let named = read(
        "f.rs",
        "k",
        &it,
        "select * from {TABLE} where id = ?",
        &consts,
    );
    assert_eq!(named.dbs, BTreeSet::from([Db::Accounts]));
    assert!(!named.unresolved);
    let positional = read(
        "f.rs",
        "k",
        &it,
        "select d.*, {} from drives d where d.id = ?",
        &consts,
    );
    assert_eq!(
        positional.dbs,
        BTreeSet::from([Db::Accounts, Db::Ctl]),
        "the knob's sub-select adds node_config"
    );
    let open = read(
        "f.rs",
        "k",
        &item("g", vec![]),
        "select * from {} where id = ?",
        &consts,
    );
    assert!(open.unresolved && open.dbs.is_empty());
    assert!(!is_sql("Create the overflow block {} on {}"));
    assert!(!is_sql("create {c}") && !is_sql("update {u}") && !is_sql("delete {d}"));
    assert!(!is_sql("update {}'s nodes row (cluster_addr), signed"));
    assert!(
        is_sql("update drives set a = 1")
            && is_sql("delete from t")
            && is_sql("create table if not exists t (a)")
    );
    assert!(is_sql("select 1") && is_sql("  insert into t values (1)") && is_sql("SELECT 1"));
}

/// The `azlin_proto::<module>` names the non-test code of `azinit` imports: `use` declarations and path calls.
fn node_imports() -> BTreeSet<String> {
    let files = gate::files(&[Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }]);
    let mut out = BTreeSet::new();
    for f in &files {
        let toks = source::lex(&f.text);
        for decl in source::uses(&toks) {
            if decl.first().is_some_and(|c| c == "azlin_proto") {
                out.extend(decl.into_iter().skip(1));
            }
        }
        for w in toks.windows(4) {
            if w[0].is_ident("azlin_proto") && w[1].is_punct(':') && w[2].is_punct(':') {
                if let Some(m) = w[3].ident() {
                    out.insert(m.to_string());
                }
            }
        }
    }
    out
}

/// The modules of `azlin-proto` (a file's stem) whose non-test literals name a table of `ops`, `accounts` or `biz`.
fn private_modules() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for s in statements() {
        let Some(file) = s.rel.strip_prefix("iso/crates/azlin-proto/src/") else {
            continue;
        };
        if s.dbs
            .iter()
            .any(|d| matches!(d, Db::Ops | Db::Accounts | Db::Biz))
        {
            let module = file
                .split('/')
                .next()
                .unwrap_or(file)
                .trim_end_matches(".rs");
            out.insert(module.to_string());
        }
    }
    out
}

/// 2. A node names no private table, by module (ARCH29 9.12.5, 4PD-9; 4.1): the modules `azinit` imports are not among the modules that name a
///    table of `ops`, `accounts` or `biz`, but those whose move is pending and named.
#[test]
fn arch31_4p_a_node_imports_no_module_that_names_a_private_table() {
    let private = private_modules();
    assert!(
        private.contains("rowsig") || private.contains("private"),
        "the gate finds the modules that name the drive tables: {private:?}"
    );
    let imported = node_imports();
    assert!(
        imported.contains("hrana") && imported.contains("rowsig"),
        "the gate reads the node's imports: {} names",
        imported.len()
    );
    let meeting: BTreeSet<&String> = private.intersection(&imported).collect();
    let pending: BTreeSet<String> = MOVE_PENDING.iter().map(|(m, _)| m.to_string()).collect();
    let mut wrong = Vec::new();
    for m in meeting.iter().filter(|m| !pending.contains(m.as_str())) {
        wrong.push(format!("azinit imports azlin_proto::{m}, which names a table of ops, accounts or biz: move the statements to azlin_proto::private, or list it in MOVE_PENDING with the unit that ends it"));
    }
    for (m, unit) in MOVE_PENDING {
        if !meeting.iter().any(|x| x.as_str() == *m) {
            wrong.push(format!("MOVE_PENDING lists {m} ({unit}) and the node no longer imports a private-table module of that name: delete the row"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The matrix side of the same premise: the node's verbs are none on every table of the three private files (the launch gate of 4.1, as the matrix
/// states it; the token table of `authority::TOKENS` is the rest).
#[test]
fn arch31_4p_the_matrix_gives_a_node_nothing_on_a_private_table() {
    use crate::authority::{Role, Verb, TABLES};
    for t in TABLES {
        if matches!(
            t.home,
            crate::authority::Home::One(Db::Ops | Db::Accounts | Db::Biz)
        ) {
            assert_eq!(
                t.verbs(Role::Node),
                Verb::NONE,
                "{} is a private table and a node holds a verb on it",
                t.name
            );
        }
    }
}

//! Gate: the engine reads no variable of ours without a row in `dll/src/dev_switches.rs`.
//!
//! The library that ships listens to the names in `OPEN` there. Every other name that begins with `AZ_` is a switch of `AZ_DEV`, for
//! developers. A name in neither table would be closed in silence: `env.var("AZ_NEW")` answers `None`, also for the person who wrote
//! it. So this gate compares the names in the code with the two tables, and the tables with the code: a row that nobody reads is a
//! promise without a switch behind it.

use std::collections::{BTreeMap, BTreeSet};

use azul_srcgate::{files, locate, workspace, Located, Orphans, Root, Tok};

static ROOTS: &[Root] = &[
    Root { dir: "core/src", min_files: 10 },
    Root { dir: "css/src", min_files: 10 },
    Root { dir: "layout/src", min_files: 50 },
    Root { dir: "dll/src", min_files: 100 },
];

/// The two tables.
static TABLES: &str = "dll/src/dev_switches.rs";

/// The lifter of the web build is a tool: it reads each of its variables by name (`ProcessEnv::of_a_tool`).
static TOOL: &str = "dll/src/web/";

/// The name of a variable of ours. `AZ_A11Y_` is the beginning of a name, no name.
fn is_name(text: &str) -> bool {
    text.strip_prefix("AZ_").is_some_and(|rest| {
        !rest.is_empty() && !rest.ends_with('_') && rest.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// The names in quotes, each with its line. `env!("AZ_X")` is a value of the build, so it is left out.
fn names(tokens: &[Located]) -> Vec<(String, usize)> {
    let of_the_build = |at: usize| at >= 3 && tokens[at - 1].tok.is_punct('(') && tokens[at - 2].tok.is_punct('!') && tokens[at - 3].tok.is_ident("env");
    let name = |(at, token): (usize, &Located)| match &token.tok {
        Tok::Str(text) if is_name(text) && !of_the_build(at) => Some((text.clone(), token.line)),
        Tok::Str(_) | Tok::Ident(_) | Tok::Punct(_) => None,
    };
    tokens.iter().enumerate().filter_map(name).collect()
}

/// The words of the rows `("scroll-debug", "what it does")`, each as the name it answers for.
fn switches(tokens: &[Located]) -> BTreeSet<String> {
    let row = |at: usize| match (&tokens[at].tok, &tokens[at + 1].tok, &tokens[at + 2].tok, &tokens[at + 3].tok) {
        (Tok::Punct('[' | ','), Tok::Punct('('), Tok::Str(word), Tok::Punct(',')) => Some(format!("AZ_{}", word.replace('-', "_").to_ascii_uppercase())),
        _ => None,
    };
    (0..tokens.len().saturating_sub(3)).filter_map(row).collect()
}

/// What is wrong between the names that the code `reads` (each with its first place) and the two tables.
fn judge(reads: &BTreeMap<String, String>, open: &BTreeSet<String>, switches: &BTreeSet<String>) -> Vec<String> {
    let without_row = reads.iter().filter(|(name, _)| !open.contains(*name) && !switches.contains(*name));
    let mut wrong: Vec<String> = without_row
        .map(|(name, place)| format!("{place}: {name} has no row in {TABLES}: a switch for developers goes into SWITCHES, a variable for everybody into OPEN"))
        .collect();
    let unread = open.union(switches).filter(|name| !reads.contains_key(*name) && *name != "AZ_DEV");
    wrong.extend(unread.map(|name| format!("{TABLES}: nobody reads {name}: the row goes")));
    wrong
}

#[test]
fn every_variable_of_the_engine_has_a_row_and_every_row_a_reader() {
    let read = files(&workspace(), ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let tables = read.iter().find(|file| file.rel == TABLES).unwrap_or_else(|| panic!("{TABLES} is gone"));
    let open: BTreeSet<String> = names(&tables.tokens()).into_iter().map(|(name, _)| name).collect();
    let switches = switches(&tables.tokens());
    assert!(open.len() > 30 && switches.len() > 50, "the tables are read: {} open, {} switches", open.len(), switches.len());

    let mut reads = BTreeMap::new();
    for file in read.iter().filter(|file| file.rel != TABLES && !file.rel.starts_with(TOOL)) {
        for (name, line) in names(&file.tokens()) {
            reads.entry(name).or_insert_with(|| format!("{}:{line}", file.rel));
        }
    }
    let wrong = judge(&reads, &open, &switches);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_name_without_a_row_and_a_row_without_a_reader_are_found() {
    let source = r#"
        let a = env.var("AZ_LOG");
        const TRACE: &str = "AZ_HIT_DEBUG";
        let built = env!("AZ_CODEGEN_DIR");
        let begins = "AZ_A11Y_";
        let said = "AZ_LOG=debug";
        let new = env.is_set("AZ_NEW");
    "#;
    let found: Vec<String> = names(&locate(source)).into_iter().map(|(name, _)| name).collect();
    assert_eq!(found, ["AZ_LOG", "AZ_HIT_DEBUG", "AZ_NEW"]);
    let table = switches(&locate(r#"static SWITCHES: &[(&str, &str)] = &[("hit-debug", "say it"), ("bb-probe", "=X,Y")]; f("no-row", "x");"#));
    assert_eq!(table.iter().map(String::as_str).collect::<Vec<_>>(), ["AZ_BB_PROBE", "AZ_HIT_DEBUG"]);

    let reads: BTreeMap<String, String> = found.into_iter().map(|name| (name, "a.rs:1".to_string())).collect();
    let open = BTreeSet::from(["AZ_LOG".to_string(), "AZ_DEV".to_string()]);
    let wrong = judge(&reads, &open, &table);
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(wrong[0].contains("AZ_NEW has no row") && wrong[1].contains("nobody reads AZ_BB_PROBE"), "{wrong:?}");
}

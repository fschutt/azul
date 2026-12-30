//! The plan has a table with every field of every header. It says the same as the code.

use std::{collections::BTreeMap, fs, path::Path};

use azlin_wire::shape::{Field, Kind, Need};

use crate::samples::rows;

static HEADING: &str = "### 2.5 table: the fields of every header and body";

fn number(least: u64, most: u64) -> String {
    match (least, most) {
        (0, u64::MAX) => "number".to_string(),
        (_, u64::MAX) => format!("number from {least}"),
        _ => format!("{least} to {most}"),
    }
}

fn kind_in_words(kind: &Kind) -> String {
    match kind {
        Kind::Number { least, most } => number(*least, *most),
        Kind::Exactly(count) => format!("{count} bytes"),
        Kind::Bytes { least, most } => format!("{least} to {most} bytes"),
        Kind::Text { least, most } => format!("text of {least} to {most} bytes"),
        Kind::Word(words) => {
            let words: Vec<String> = words
                .iter()
                .map(|(number, word)| format!("{number} {word}"))
                .collect();
            format!("({})", words.join(" / "))
        }
        Kind::Choice(cases) => {
            let cases: Vec<String> = cases
                .iter()
                .map(|case| {
                    let parts: Vec<String> = case
                        .parts
                        .iter()
                        .map(|part| format!("{} {}", part.name, kind_in_words(&part.kind)))
                        .collect();
                    let colon = if parts.is_empty() { "" } else { ": " };
                    format!("{} {}{colon}{}", case.number, case.name, parts.join(", "))
                })
                .collect();
            format!("({})", cases.join(" / "))
        }
        Kind::List { least, most, of } => {
            format!("{least} to {most} times [{}]", kind_in_words(of))
        }
        Kind::Row(kinds) => {
            let kinds: Vec<String> = kinds.iter().map(kind_in_words).collect();
            format!("[{}]", kinds.join(", "))
        }
        Kind::Group(fields) => format!("{{{}}}", in_words(fields)),
    }
}

fn in_words(fields: &[Field]) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|field| {
            let may = match field.need {
                Need::Must => "",
                Need::May => "?",
            };
            format!(
                "{} {}{may}: {}",
                field.key,
                field.name,
                kind_in_words(&field.kind)
            )
        })
        .collect();
    fields.join("; ")
}

/// What a header is for, out of the name of its sample: "`pack_put` question".
fn place(name: &str) -> String {
    let (verb, what) = name.split_once(' ').unwrap();
    let what = match what.split(' ').next().unwrap() {
        what @ ("question" | "answer" | "refusal") => what,
        _ => "body",
    };
    format!("`{verb}` {what}")
}

/// The lines that the table has to have, by the name of the type.
fn expected() -> BTreeMap<&'static str, String> {
    let mut documents: BTreeMap<&str, (Vec<String>, String, u64)> = BTreeMap::new();
    for row in rows() {
        let fields = match in_words(row.fields) {
            fields if fields.is_empty() => "none".to_string(),
            fields => fields,
        };
        let (places, _, _) = documents
            .entry(row.document)
            .or_insert_with(|| (Vec::new(), fields, row.most));
        let place = place(&row.name);
        if !places.contains(&place) {
            places.push(place);
        }
    }
    documents
        .into_iter()
        .map(|(name, (mut places, fields, most))| {
            places.sort();
            let line = format!("| {name} | {} | {fields} | {most} |", places.join(", "));
            (name, line)
        })
        .collect()
}

#[test]
fn the_table_of_the_plan_has_the_fields_of_the_code() {
    let plan = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../planning/tables.md");
    let plan = fs::read_to_string(&plan).unwrap_or_else(|why| panic!("{}: {why}", plan.display()));
    let (_, behind) = plan.split_once(HEADING).expect("the heading of the table");
    let mut table: BTreeMap<&str, &str> = BTreeMap::new();
    let lines = behind
        .lines()
        .skip_while(|line| !line.starts_with("|---"))
        .skip(1)
        .take_while(|line| line.starts_with('|'));
    for line in lines {
        let name = line.split(" | ").next().unwrap().trim_start_matches("| ");
        assert!(table.insert(name, line).is_none(), "{name} stands twice");
    }
    for (name, line) in expected() {
        assert_eq!(table.remove(name), Some(line.as_str()), "{name}");
    }
    assert!(
        table.is_empty(),
        "nothing in the code has these lines: {:?}",
        table.keys()
    );
}

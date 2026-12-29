use super::*;
use crate::{
    sitefile::{self, FILE},
    templates::TEMPLATES,
};

const NOW: &str = crate::pack::AZPROXY_VERSION;
const EXAMPLE: &str = include_str!("../testdata/contract.json");
/// A site of files only whose functions are in a program that it brings.
const MODULE: &str = include_str!("../testdata/contract-module.json");
/// An app of the kind `app`, and a PHP site with every key that the example of the contract does not have.
const APP: &str = include_str!("../testdata/app.json");
const FULL: &str = include_str!("../testdata/full.json");

fn get<'a>(node: &'a Node, key: &str) -> Option<&'a Node> {
    let Node::Obj(members) = node else { return None };
    members.iter().find(|member| member.key == key).map(|member| &member.value.node)
}

fn matches_pattern(pattern: &str, text: &str) -> bool {
    let split = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let digits = split(text);
    let rest = &text[digits..];
    match pattern {
        TIME_PATTERN => text == "0" || ((1..=9).contains(&digits) && !text.starts_with('0') && ["ms", "s", "m", "h", "d", "y"].contains(&rest)),
        RATE_PATTERN => (1..=6).contains(&digits) && ["/s", "/min", "/h", "/day"].contains(&rest),
        SIZE_PATTERN => (1..=6).contains(&digits) && !text.starts_with('0') && ["KB", "MB"].contains(&rest),
        _ => panic!("a pattern that the test does not know: {pattern}"),
    }
}

/// Whether a value is right by the schema, by the part of JSON Schema that the schema uses.
fn valid(schema: &Node, value: &Node) -> bool {
    let Node::Obj(rules) = schema else { panic!() };
    rules.iter().all(|rule| match (rule.key.as_str(), &rule.value.node) {
        ("type", Node::Str(word)) => matches!((word.as_str(), value), ("string", Node::Str(_)) | ("integer", Node::Int(_)) | ("boolean", Node::Bool(_)) | ("array", Node::Arr(_)) | ("object", Node::Obj(_))),
        ("enum", Node::Arr(words)) => words.iter().any(|word| word.node == *value),
        ("pattern", Node::Str(pattern)) => matches!(value, Node::Str(text) if matches_pattern(pattern, text)),
        ("minimum", Node::Int(least)) => matches!(value, Node::Int(number) if number >= least),
        ("maximum", Node::Int(most)) => matches!(value, Node::Int(number) if number <= most),
        ("items", items) => matches!(value, Node::Arr(all) if all.iter().all(|item| valid(items, &item.node))),
        ("anyOf", Node::Arr(all)) => all.iter().any(|one| valid(&one.node, value)),
        ("required", Node::Arr(names)) => names.iter().all(|name| matches!(&name.node, Node::Str(name) if get(value, name).is_some())),
        ("properties", properties) => matches!(value, Node::Obj(members) if members.iter().all(|member| get(properties, &member.key).is_none_or(|schema| valid(schema, &member.value.node)))),
        ("additionalProperties", Node::Bool(false)) => matches!(value, Node::Obj(members) if members.iter().all(|member| get(get(schema, "properties").unwrap(), &member.key).is_some())),
        ("additionalProperties", other) => matches!(value, Node::Obj(members) if members.iter().all(|member| valid(other, &member.value.node))),
        ("$schema" | "title" | "description" | "examples", _) => true,
        (other, _) => panic!("a rule that the test does not know: {other}"),
    })
}

fn schema() -> Node {
    jsontree::parse(&text_of_schema()).unwrap_or_else(|error| panic!("{error:?}")).node
}

#[test]
fn the_schema_in_the_repository_is_the_one_of_the_table() {
    let kept = include_str!("../azproxy.schema.json");
    assert!(kept == text_of_schema(), "write libs/sdt/azproxy.schema.json again: see libs/sdt/examples/schema.rs");
}

#[test]
fn every_example_is_right_by_the_schema_and_by_the_reader() {
    let schema = schema();
    let mut all: Vec<(String, String)> = vec![("contract".to_string(), EXAMPLE.to_string()), ("contract-module".to_string(), MODULE.to_string()), ("app".to_string(), APP.to_string()), ("full".to_string(), FULL.to_string())];
    for template in &TEMPLATES {
        let file = template.files.iter().find(|file| file.path == FILE).unwrap();
        all.push((template.name.to_string(), crate::templates::fill(file.text, "x", "x")));
    }
    for (name, text) in all {
        assert!(valid(&schema, &jsontree::parse(&text).unwrap().node), "{name}");
        sitefile::parse(&text, NOW).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// Every object with known keys: a way to it in one of the examples, and its keys.
fn tables(keys: &'static [Key], path: &str, out: &mut Vec<(String, &'static [Key])>) {
    out.push((path.to_string(), keys));
    for key in keys {
        let below = if path.is_empty() { key.name.to_string() } else { format!("{path}.{}", key.name) };
        if let Some(keys) = key.shape.table() {
            tables(keys, &below, out);
        }
        if let Some(keys) = key.shape.rows() {
            tables(keys, &format!("{below}[0]"), out);
        }
    }
}

/// The object at a path of `tables`, to change it.
fn at<'a>(node: &'a mut Node, path: &str) -> Option<&'a mut Vec<Member>> {
    let mut node = node;
    for part in path.split('.').filter(|part| !part.is_empty()) {
        let (name, row) = part.strip_suffix("[0]").map_or((part, false), |name| (name, true));
        let Node::Obj(members) = node else { return None };
        node = &mut members.iter_mut().find(|member| member.key == name)?.value.node;
        if row {
            let Node::Arr(rows) = node else { return None };
            node = &mut rows.iter_mut().find(|row| matches!(row.node, Node::Obj(_)))?.node;
        }
    }
    if let Node::Obj(members) = node {
        Some(members)
    } else {
        None
    }
}

/// The examples with the object at `path` changed by `change`; the first example that has the object.
fn changed(path: &str, change: impl Fn(&mut Vec<Member>)) -> String {
    changed_in([EXAMPLE, APP, FULL], path, change)
}

fn changed_in(examples: [&str; 3], path: &str, change: impl Fn(&mut Vec<Member>)) -> String {
    for text in examples {
        let mut node = jsontree::parse(text).unwrap().node;
        if let Some(members) = at(&mut node, path) {
            change(members);
            return jsontree::pretty(&node);
        }
    }
    panic!("no example has the object {path}: add it to testdata/full.json, app.json or contract.json");
}

/// The table of keys and the checks of `sitemeta.rs` know the same names. The checks are asked through their own diagnostics, on the text
/// that is signed: a name that they do not know, in each object, is answered with the names that they do know.
#[test]
fn the_table_and_the_checks_know_the_same_keys() {
    let mut all = Vec::new();
    tables(&ROOT, "", &mut all);
    assert!(all.len() >= 25, "{} objects", all.len());
    for (path, keys) in all {
        let text = changed(&path, |_| {});
        let signed = sitefile::parse(&text, NOW).unwrap_or_else(|error| panic!("{path}: {error}")).signed;
        // The place of the object in the signed text.
        let mut parts: Vec<String> = Vec::new();
        let mut below: &'static [Key] = &ROOT;
        for part in path.split('.').filter(|part| !part.is_empty()) {
            let name = part.strip_suffix("[0]").unwrap_or(part);
            let key = below.iter().find(|key| key.name == name).unwrap();
            if key.web {
                parts = vec!["site".to_string(), "web".to_string()];
            }
            parts.push(key.old.to_string());
            below = key.shape.table().or_else(|| key.shape.rows()).unwrap();
        }
        let mut wanted: Vec<&str> = keys.iter().filter(|key| !key.web && key.name != "$schema").map(|key| key.old).collect();
        let answer = names_of_the_checks(&signed, &parts);
        // The four tables that the packager writes are no keys of a person, and `web` is written by it as well.
        let mut known: Vec<&str> = answer.iter().map(String::as_str).filter(|name| !(parts.is_empty() && ["build", "sign", "files"].contains(name)) && !(parts == ["site"] && *name == "web")).collect();
        wanted.sort_unstable();
        known.sort_unstable();
        assert_eq!(known, wanted, "{path}: the keys of sitemeta.rs and the ones of sitekeys.rs");
    }
    // The keys of `[site.web]` stand at two places of the JSON form.
    let web = names_of_the_checks(&sitefile::parse(EXAMPLE, NOW).unwrap().signed, &["site".to_string(), "web".to_string()]);
    let site = ROOT.iter().find(|key| key.name == "site").and_then(|key| key.shape.table()).unwrap();
    let mut wanted: Vec<&str> = ROOT.iter().chain(site).filter(|key| key.web).map(|key| key.old).collect();
    let mut known: Vec<&str> = web.iter().map(String::as_str).collect();
    wanted.sort_unstable();
    known.sort_unstable();
    assert_eq!(known, wanted);
}

/// Puts a name that nobody knows into the object at `parts` of a signed text, and reads the names from the answer of the checks.
fn names_of_the_checks(signed: &str, parts: &[String]) -> Vec<String> {
    use crate::{
        sitemeta::{from_table, Mode, Options},
        tomlite::{self, Table, Value},
    };
    fn add(table: &mut Table, parts: &[String]) {
        let Some((first, rest)) = parts.split_first() else {
            table.put("zzzzzzzzzzzz".to_string(), 0, Value::Bool(true)).unwrap();
            return;
        };
        match table.get_mut(first) {
            Some(Value::Table(inner)) => add(inner, rest),
            Some(Value::Arr(rows)) => {
                let row = rows.iter_mut().find_map(|row| if let Value::Table(row) = row { Some(row) } else { None }).unwrap();
                add(row, rest);
            }
            _ => panic!("{first} is not in the signed text"),
        }
    }
    let mut table = tomlite::parse(signed).unwrap();
    add(&mut table, parts);
    let error = from_table(&table, 0, &Options { mode: Mode::Author, program_version: NOW.to_string() }).expect_err("a name that nobody knows is refused");
    assert_eq!(error.code, "sdt-toml-key", "{error}");
    let list = error.detail.split_once("the keys are ").unwrap_or_else(|| panic!("{error}")).1;
    list.split(", ").map(str::to_string).collect()
}

/// A value of the wrong kind is wrong for the editor and for the reader, at every key of every object.
#[test]
fn a_value_of_the_wrong_kind_is_wrong_for_both() {
    let schema = schema();
    let mut all = Vec::new();
    tables(&ROOT, "", &mut all);
    for (path, keys) in all {
        for key in keys {
            let wrong = if matches!(key.shape, Shape::Flag(_)) { Node::Str("yes".to_string()) } else { Node::Bool(true) };
            let text = changed(&path, |members| {
                members.retain(|member| member.key != key.name);
                members.push(Member { key: key.name.to_string(), at: 0, value: Spot { at: 0, node: wrong.clone() } });
            });
            assert!(!valid(&schema, &jsontree::parse(&text).unwrap().node), "{path} {}: the schema takes a wrong kind", key.name);
            assert!(sitefile::parse(&text, NOW).is_err(), "{path} {}: the reader takes a wrong kind", key.name);
        }
    }
}

/// The ends of a number are the same for the editor and for the reader.
#[test]
fn the_range_of_every_number_is_the_same() {
    let mut all = Vec::new();
    tables(&ROOT, "", &mut all);
    let mut seen = 0;
    for (path, keys) in all {
        for key in keys {
            // The statuses of a redirect are five numbers of a range, and the format is one number.
            let Shape::Int(least, most, _) = key.shape else { continue };
            if ["status", "format"].contains(&key.name) {
                continue;
            }
            let with = |number: u64| {
                let text = changed_in([FULL, APP, EXAMPLE], &path, |members| {
                    members.retain(|member| member.key != key.name);
                    members.push(Member { key: key.name.to_string(), at: 0, value: Spot { at: 0, node: Node::Int(i64::try_from(number).unwrap()) } });
                });
                sitefile::parse(&text, NOW).err().map(|error| error.detail)
            };
            let about = |answer: Option<String>| answer.is_some_and(|detail| detail.contains(key.name) && (detail.contains("outside its range") || detail.contains("a whole number of megabytes")));
            assert!(about(with(most + 1)), "{path} {}: {} is taken", key.name, most + 1);
            assert!(!about(with(most)) && !about(with(least)), "{path} {}", key.name);
            if least > 0 {
                assert!(about(with(least - 1)), "{path} {}: {} is taken", key.name, least - 1);
            }
            seen += 1;
        }
    }
    assert!(seen >= 30, "{seen} numbers");
}

/// A key that the schema calls needed is one without which the reader refuses the file, and the other way round: a file without a key that is
/// not needed is refused only for another reason than that it is missing.
#[test]
fn the_keys_that_are_needed_are_the_same() {
    let schema = schema();
    let mut all = Vec::new();
    tables(&ROOT, "", &mut all);
    for (path, keys) in all {
        for key in keys {
            let mut had = false;
            let without = changed(&path, |_| {});
            let mut node = jsontree::parse(&without).unwrap().node;
            if let Some(members) = at(&mut node, &path) {
                had = members.iter().any(|member| member.key == key.name);
                members.retain(|member| member.key != key.name);
            }
            if !had {
                assert!(!key.needed, "{path} {}: needed, and the example does not have it", key.name);
                continue;
            }
            let text = jsontree::pretty(&node);
            assert_eq!(valid(&schema, &node), !key.needed, "{path} {}", key.name);
            if key.needed {
                assert!(sitefile::parse(&text, NOW).is_err(), "{path} {}: the reader does not need it", key.name);
            } else if let Err(error) = sitefile::parse(&text, NOW) {
                assert!(!error.detail.contains(&format!("{} is missing", key.name)), "{path} {}: the reader needs it: {error}", key.name);
            }
        }
    }
}

#[test]
fn every_key_says_what_it_means() {
    let mut all = Vec::new();
    tables(&ROOT, "", &mut all);
    for (path, keys) in all {
        for key in keys {
            assert!(!key.about.is_empty() && key.about.len() <= 260 && key.about.is_ascii(), "{path} {}", key.name);
            assert_eq!(keys.iter().filter(|other| other.name == key.name).count(), 1, "{path} {}", key.name);
        }
    }
}

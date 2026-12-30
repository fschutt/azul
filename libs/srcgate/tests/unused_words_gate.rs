//! Gate: every text of AzWorkspace is named by code that ships.
//!
//! A page goes, and its texts stay in both catalogs: people translate sentences that no window shows. This gate reads the keys of
//! `apps/workspace/resources/en.ftl` (a test of the app holds `de.ftl` to the same keys) and looks for each of them in the string literals of the
//! code that a build for users compiles. Tests do not count: a text that only a test asks for is shown to nobody.
//!
//! A key can be put together while the program runs. `format!("azworkspace-dash-{id}")` names every key that starts with `azworkspace-dash-`, so
//! those count as named. The one family that is made in another way stands in [`MADE`].

use std::collections::BTreeSet;

use azul_srcgate::{files, workspace, Code, Orphans, Root, Tok};

const CATALOG: &str = "apps/workspace/resources/en.ftl";
/// What every key of the app starts with. As a literal of its own it names no family.
const APP: &str = "azworkspace-";

/// Where the keys are named: the app, and the libraries that answer with one.
const ROOTS: &[Root] = &[
    Root { dir: "apps/workspace/src", min_files: 200 },
    Root { dir: "libs/workspace-core/src", min_files: 80 },
    Root { dir: "libs/metrics/src", min_files: 5 },
    Root { dir: "libs/azci/src", min_files: 50 },
    Root { dir: "libs/azproxy/src", min_files: 50 },
];

/// `ws_alert_words.rs` makes the sentence of an alert out of the key of its metric: `azworkspace-metric-pages-down` becomes `azworkspace-when-pages-down`.
const MADE: &[&str] = &["azworkspace-when-"];

/// The keys of a catalog, and the ones that another text of it shows (`{ azworkspace-title }`).
fn keys_of(catalog: &str) -> (Vec<&str>, BTreeSet<&str>) {
    let keys = catalog.lines().filter_map(|line| line.split_once(" =").map(|(key, _)| key)).filter(|key| is_key(key)).collect();
    let shown = catalog.split('{').skip(1).filter_map(|part| part.split_once('}')).map(|(name, _)| name.trim()).filter(|name| is_key(name)).collect();
    (keys, shown)
}

fn is_key(text: &str) -> bool {
    text.starts_with(APP) && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The keys in the string literals of `code`. One that ends in `-` is the start of a family.
fn named(code: &[Code]) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for file in code {
        for token in file.tokens() {
            if let Tok::Str(text) = &token.tok {
                all.extend(text.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')).filter(|word| is_key(word) && *word != APP).map(str::to_string));
            }
        }
    }
    all
}

/// The keys that nothing names.
fn unused<'a>(catalog: &'a str, named: &BTreeSet<String>) -> Vec<&'a str> {
    let (keys, shown) = keys_of(catalog);
    let families: Vec<&str> = named.iter().map(String::as_str).filter(|name| name.ends_with('-')).chain(MADE.iter().copied()).collect();
    keys.into_iter().filter(|key| !named.contains(*key) && !shown.contains(key) && !families.iter().any(|family| key.starts_with(family))).collect()
}

#[test]
fn every_text_of_azworkspace_is_named_by_code_that_ships() {
    let base = workspace();
    let code = files(&base, ROOTS, Orphans::Ignore).unwrap();
    let catalog = std::fs::read_to_string(base.join(CATALOG)).unwrap();
    let left = unused(&catalog, &named(&code));
    assert!(left.is_empty(), "no code names these texts of {CATALOG}. Take them out there and in de.ftl:\n{}", left.join("\n"));
}

#[test]
fn a_text_without_code_is_found_and_the_others_are_not() {
    let catalog = "azworkspace-gone = Gone\nazworkspace-kept = Kept\nazworkspace-dash-mail = Mail\nazworkspace-name = Azlin\nazworkspace-about = About { azworkspace-name }\nazworkspace-when-pages-down = Down\n";
    let of = |names: &[&str]| names.iter().map(|name| (*name).to_string()).collect::<BTreeSet<String>>();
    assert_eq!(unused(catalog, &of(&["azworkspace-kept", "azworkspace-dash-", "azworkspace-about"])), ["azworkspace-gone"]);
    assert_eq!(unused(catalog, &of(&["azworkspace-kept"])), ["azworkspace-gone", "azworkspace-dash-mail", "azworkspace-about"]);
}

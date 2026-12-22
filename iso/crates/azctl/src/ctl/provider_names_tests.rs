//! The owner (2026-10-29): no provider is hard-coded. A provider is configuration (a name the
//! operator picks, a provider type, that type's fields), and a provider's name appears only where
//! its type is defined: the type's module under `ctl/providers/adapters/` (its id, its label, the
//! calls of its API), its recorded API answers under `iso/fixtures/<type id>*/`, a drill that
//! drives the provider's own command line (`local/drills/providers/<type id>*`), and the type's
//! own section of iso/docs/PROVIDERS.md. Everything else speaks of "a provider of type X" or of what
//! the provider does.
//!
//! This file names the providers it looks for, so it is not looked at itself.

use std::path::Path;

/// The providers, their products and their location codes, lower case; a hit is a whole word
/// (no letter or digit on either side).
const NAMES: [&str; 22] = [
    "hetzner",
    "hcloud",
    "robot",
    "storage box",
    "storagebox",
    "your-server.de",
    "your-storagebox",
    "fsn1",
    "nbg1",
    "hel1",
    "backblaze",
    "backblazeb2",
    "rackrental",
    "leaseweb",
    "ovh",
    "ovhcloud",
    "scaleway",
    "wasabi",
    "contabo",
    "netcup",
    "digitalocean",
    "vultr",
];

/// The provider types whose modules may name their provider: their recorded answers live in
/// `iso/fixtures/<id>*/` (`hetzner-cloud-dns` is the DNS type's second API).
const TYPE_IDS: [&str; 3] = ["hetzner-robot", "hetzner-cloud", "hetzner-dns"];

/// The paths that keep their names, as prefixes of the repository's paths.
const KEPT: [&str; 3] = [
    // the faults of other products, each by its name
    "sync-chaos/catalogue.toml",
    "iso/crates/azctl/src/ctl/providers/adapters/",
    "iso/crates/azctl/src/ctl/provider_names_tests.rs",
];

/// Lines that hold a name's words and mean no provider: the file, and the line without its margin.
const NO_PROVIDER: [(&str, &str); 1] = [(
    // what every sealed box is bound to: with other words, no box that exists opens
    "iso/crates/azlin-proto/src/keys.rs",
    "const BOX_CONTEXT: &[u8] = b\"azlin storage box v1\";",
)];

/// The document with a section per provider type.
const TYPES_DOC: &str = "iso/docs/PROVIDERS.md";

/// Where `word` stands in `line` (lower case) as a whole word.
fn hits(line: &str, word: &str) -> bool {
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(at) = line.get(from..).and_then(|rest| rest.find(word)) {
        let start = from + at;
        let end = start + word.len();
        let alnum = |i: Option<&u8>| i.is_some_and(|b| b.is_ascii_alphanumeric());
        let before = start.checked_sub(1).and_then(|i| bytes.get(i));
        if !alnum(before) && !alnum(bytes.get(end)) {
            return true;
        }
        from = start + 1;
    }
    false
}

/// The directory of the type modules, as a path inside the source tree names it.
const MODULES: &str = "ctl/providers/adapters/";

/// `line` without the paths of the type modules in it, from the directory's name to the end of the
/// word: a table of source files (a gate's allowances) names a module by its path, and a path to a
/// type's module is no more a mention of the provider than the module is.
fn without_module_paths(line: &str) -> String {
    let (mut out, mut rest) = (String::new(), line);
    while let Some(at) = rest.find(MODULES) {
        out.push_str(&rest[..at]);
        let path = &rest[at..];
        let end = path
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ')' | '`' | ':'))
            .unwrap_or(path.len());
        rest = &path[end..];
    }
    out.push_str(rest);
    out
}

/// The names in `line`.
fn names_in(line: &str) -> Vec<&'static str> {
    let lower = without_module_paths(line).to_ascii_lowercase();
    NAMES.iter().copied().filter(|w| hits(&lower, w)).collect()
}

/// Whether `path` is one of a type's recorded answers or its drill.
fn type_fixture(path: &str) -> bool {
    ["iso/fixtures/", "local/drills/providers/"]
        .iter()
        .any(|root| {
            path.strip_prefix(root)
                .and_then(|rest| rest.split('/').next())
                .is_some_and(|name| TYPE_IDS.iter().any(|id| name.starts_with(id)))
        })
}

/// The mentions in `text` of the file `path` that are not allowed there: `path:line: names`.
fn mentions(path: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // the types document: a name only under a heading of a type with a module
    let mut in_type = false;
    for (i, line) in text.lines().enumerate() {
        if path == TYPES_DOC && line.starts_with("## ") {
            in_type = TYPE_IDS.iter().any(|id| line.contains(id));
        }
        if path == TYPES_DOC && in_type {
            continue;
        }
        if NO_PROVIDER.contains(&(path, line.trim())) {
            continue;
        }
        let found = names_in(line);
        if !found.is_empty() {
            out.push(format!("{path}:{}: {}", i + 1, found.join(", ")));
        }
    }
    out
}

/// The repository's files, as git tracks them.
fn tracked(repo: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files", "-z", "--", "iso", "apps/azctl", "sync-chaos"])
        .output()
        .expect("git ls-files");
    assert!(out.status.success(), "git ls-files: {out:?}");
    out.stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}

#[test]
fn a_name_is_found_as_a_whole_word_only() {
    assert!(hits("the robot api", "robot"));
    assert!(!hits("robots.txt", "robot"));
    assert!(hits("x.your-server.de/y", "your-server.de"));
    assert!(!hits("hel10", "hel1"));
    assert_eq!(names_in("Hetzner's Robot"), vec!["hetzner", "robot"]);
    assert!(names_in("a provider of type s3-compatible").is_empty());
}

/// A table of source files lists a type's module by its path; the same word in prose, or in the
/// path of any other file, is still a mention.
#[test]
fn a_path_to_a_type_s_module_is_no_mention_and_the_same_word_elsewhere_is() {
    let path = "(\"iso/crates/azctl/src/ctl/providers/adapters/hetzner_robot.rs\", 2),";
    assert!(names_in(path).is_empty(), "{:?}", names_in(path));
    let both = "(\"azctl/src/ctl/providers/adapters/hetzner_dns.rs\", 5), // Hetzner's DNS";
    assert_eq!(names_in(both), vec!["hetzner"]);
    let elsewhere = "(\"iso/crates/azctl/src/ctl/hetzner_helper.rs\", 2),";
    assert_eq!(names_in(elsewhere), vec!["hetzner"]);
    assert_eq!(
        without_module_paths("a ctl/providers/adapters/x.rs b ctl/providers/adapters/y.rs c"),
        "a  b  c"
    );
}

#[test]
fn the_types_document_names_a_provider_only_in_its_own_section() {
    let doc = "# Provider types\n\nA provider of type manual.\n\n## hetzner-robot (Hetzner Robot)\n\nRobot's user.\n\n## manual\n\nNot Hetzner.\n";
    assert_eq!(
        mentions(TYPES_DOC, doc),
        vec![format!("{TYPES_DOC}:11: hetzner")]
    );
    assert!(type_fixture(
        "iso/fixtures/hetzner-cloud-dns/GET zones.json"
    ));
    assert!(!type_fixture("iso/fixtures/README.md"));
    assert!(type_fixture("local/drills/providers/hetzner-cloud.sh"));
    assert!(!type_fixture("local/drills/growth.sh"));
}

/// The rule itself: every file of iso/, AzCtl and the local stack outside the type modules and their
/// recorded answers is free of provider names.
#[test]
fn no_provider_is_named_outside_its_type_s_module() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let files = tracked(&repo);
    assert!(files.len() > 500, "the repository's files: {}", files.len());
    let mut found = Vec::new();
    for path in &files {
        if KEPT.iter().any(|k| path.starts_with(k)) || type_fixture(path) {
            continue;
        }
        // a binary file (an image, a font) is no text
        let Ok(text) = std::fs::read_to_string(repo.join(path)) else {
            continue;
        };
        found.extend(mentions(path, &text));
    }
    assert!(
        found.is_empty(),
        "{} line(s) name a provider outside its type's module (say \"a provider of type ...\" or \
         what the provider does):\n{}",
        found.len(),
        found.join("\n")
    );
}

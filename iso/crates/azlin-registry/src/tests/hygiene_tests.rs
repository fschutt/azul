//! The crate's hygiene (the common rules of the W1 lanes, rule 7; S9A-21 and S9A-26): the pure logic
//! of the registry has no panicking call, no lenient default, no hash map, no clock, no file, no
//! network, no database and no random source of its own, and no integer named like a time or a size;
//! every source file is a file a build compiles and `#![forbid(unsafe_code)]` stands at the top of
//! both crates.
//!
//! The gate reads EVERY file of the crate's `src/`, the directories of the other registry lanes
//! included: their code answers to the same needles. The gate kit of azlin-proto is the reader (a
//! hit in a comment or a test item is none); every needle carries a case it must find and a case it
//! must not.

use std::fs;
use std::path::PathBuf;

use azlin_proto::pins::gate::kit::{Debt, Gate};
use azlin_proto::pins::gate::{files, Needle, Root};

const ROOT: Root = Root {
    dir: "iso/crates/azlin-registry/src",
    min_files: 12,
};

/// The integer types a raw size, span or stamp would have.
const INTS: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// The names that say a number is a time or a size.
const UNIT_NAMES: [&str; 7] = ["secs", "ms", "millis", "days", "at", "bytes", "size"];

/// How many `name: <integer>` a line has where the name says a time or a size.
fn raw_unit_names(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut count = 0;
    for (i, &c) in bytes.iter().enumerate() {
        if c != b':' || bytes.get(i + 1) == Some(&b':') || (i > 0 && bytes[i - 1] == b':') {
            continue;
        }
        let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let mut end = i;
        while end > 0 && bytes[end - 1] == b' ' {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && ident(bytes[start - 1]) {
            start -= 1;
        }
        let name = line[start..end].to_ascii_lowercase();
        let mut t = i + 1;
        while t < bytes.len() && bytes[t] == b' ' {
            t += 1;
        }
        let mut t_end = t;
        while t_end < bytes.len() && ident(bytes[t_end]) {
            t_end += 1;
        }
        let ty = &line[t..t_end];
        let unit_like = UNIT_NAMES
            .iter()
            .any(|u| name == *u || name.ends_with(&format!("_{u}")));
        if unit_like && INTS.contains(&ty) {
            count += 1;
        }
    }
    count
}

fn needles() -> Vec<Needle> {
    let text = |pat: &str, planted: &str, clean: &str| Needle::text(pat, &[planted], &[clean]);
    vec![
        text(
            ".unwrap()",
            "let a = x.unwrap();",
            "let a = x.unwrap_or_else(g);",
        ),
        text(
            ".expect(",
            "let a = x.expect(\"why\");",
            "let a = expect_that(x);",
        ),
        text("panic!", "panic!(\"no\");", "let a = panicked;"),
        text("unreachable!", "unreachable!();", "let unreachable = 1;"),
        text("todo!", "todo!();", "let todo = 1;"),
        text(
            "unimplemented!",
            "unimplemented!();",
            "let unimplemented = 1;",
        ),
        text(
            "unwrap_or_default",
            "let a = x.unwrap_or_default();",
            "let a = x.unwrap_or_else(f);",
        ),
        text("let _ =", "let _ = write();", "let _x = write();"),
        text(".ok()", "let a = r.ok();", "let a = r.is_ok();"),
        text(
            "map_or(0",
            "let a = o.map_or(0, g);",
            "let a = o.map_or(1, g);",
        ),
        text(
            "HashMap",
            "let m: HashMap<u8, u8> = x;",
            "let m: BTreeMap<u8, u8> = x;",
        ),
        text(
            "HashSet",
            "let m: HashSet<u8> = x;",
            "let m: BTreeSet<u8> = x;",
        ),
        text(
            "SystemTime",
            "let t = SystemTime::now();",
            "let t = system_time;",
        ),
        text(
            "Instant::now",
            "let t = Instant::now();",
            "let t = instant_now;",
        ),
        text(
            "std::fs",
            "let f = std::fs::read(p);",
            "let f = std::fmt::Error;",
        ),
        text(
            "std::net",
            "let s = std::net::TcpStream::connect(a);",
            "let s = std::num::NonZeroU8::MIN;",
        ),
        text("tokio", "let r = tokio::spawn(f);", "let r = spawn(f);"),
        text(
            "rusqlite",
            "let c = rusqlite::Connection::open(p);",
            "let c = open(p);",
        ),
        text(
            "getrandom",
            "getrandom::getrandom(&mut b);",
            "let r = fill(&mut b);",
        ),
        Needle::line(
            "a raw integer named like a time or a size",
            raw_unit_names,
            &[
                "let ttl_secs: u64 = 5;",
                "let created_at: i64 = 5;",
                "let max_bytes: usize = 5;",
            ],
            &[
                "let ttl: Span = Span::secs(5);",
                "let len: usize = 5;",
                "let at: DayStart = x;",
            ],
        ),
    ]
}

/// S9A-21 `the_registry_has_no_clock_file_net_db_or_random_source_and_no_panic`: the hygiene gate
/// over the whole crate (the rule-7 needles of the common rules).
#[test]
fn s9a_21_hygiene_gate() {
    Gate {
        name: "azlin-registry: the pure logic of the registry",
        roots: &[ROOT],
        needles: needles(),
        allows: &[],
        debt: Debt::None,
    }
    .run();
}

/// The kit reads every file the crate compiles under `src/`: at least twelve of the foundation's
/// own (and the stubs of the other lanes' directories), no file that no build compiles (an orphan
/// fails the kit), and the two crates forbid unsafe code at the top.
#[test]
fn s9a_26_the_crates_declare_every_file_and_forbid_what_they_forbid() {
    let read = files(&[ROOT]);
    let names: Vec<&str> = read.iter().map(|code| code.rel.as_str()).collect();
    assert!(
        read.len() >= 12,
        "the registry has {} files: {names:?}",
        read.len()
    );
    for foundation in [
        "lib", "rows", "policy", "family", "store", "apply", "events", "digest", "dump", "columns",
        "error", "canon",
    ] {
        let wanted = format!("iso/crates/azlin-registry/src/{foundation}.rs");
        assert!(
            names.contains(&wanted.as_str()),
            "{wanted} is not compiled: {names:?}"
        );
    }
    for stub in ["session", "devices", "account", "keys", "check", "dispatch"] {
        let wanted = format!("iso/crates/azlin-registry/src/{stub}/mod.rs");
        assert!(names.contains(&wanted.as_str()), "{wanted} is not declared");
    }
    let lib =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    assert!(lib.contains("#![forbid(unsafe_code)]"));
    for lint in [
        "clippy::unwrap_used",
        "clippy::expect_used",
        "clippy::panic",
        "clippy::unreachable",
        "clippy::todo",
        "clippy::unimplemented",
    ] {
        assert!(lib.contains(lint), "lib.rs does not deny {lint}");
    }
    // the sibling crate in the azul checkout (the CI has it beside this repository)
    let regbase = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../azul/examples/azlin-regbase/src");
    match fs::read_dir(&regbase) {
        Ok(entries) => {
            let sources: Vec<PathBuf> = entries
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|ext| ext == "rs"))
                .collect();
            assert!(sources.len() >= 8, "regbase has {} files", sources.len());
            let text = fs::read_to_string(regbase.join("lib.rs")).unwrap();
            assert!(text.contains("#![forbid(unsafe_code)]"));
            for source in sources {
                let name = source.file_stem().unwrap().to_string_lossy().to_string();
                if name != "lib" {
                    assert!(
                        text.contains(&format!("mod {name};")),
                        "regbase's lib.rs does not declare {name}"
                    );
                }
            }
        }
        Err(error) => println!("SKIPPED: the azul checkout is not beside this one ({error})"),
    }
}

/// The manifest lists no forbidden crate (the brief's section 3): the registry's dependencies are
/// the final manifest's, and its dev-dependency is azlin-proto with the gate kit.
#[test]
fn s9a_21_the_manifest_lists_no_forbidden_crate() {
    let manifest =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    for forbidden in [
        "tokio",
        "hyper",
        "reqwest",
        "rusqlite",
        "openraft",
        "serde_json",
        "getrandom",
        "proptest",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "Cargo.toml names {forbidden}"
        );
    }
    assert!(manifest.contains("[features]\ntestkit = []"));
    assert!(manifest.contains("azlin-regbase"));
}

//! ARCH27 RF5's gate: no control-database write is decided on a read from before it. Each rule
//! names writes that go through one helper only - the helper holds the compare-and-set, the
//! transaction or the guard - and a hit anywhere else in the control plane's code (the token
//! server, azctl, azlin-proto) is a bypass. The bypass count is 0: a new hit fails here until it
//! goes through the helper.
//!
//! Test code is not scanned (`*_tests.rs`, `tests/` folders, a file's `#[cfg(test)]` module), nor
//! azctl's chaos harness (`ctl/testing/`), whose writes forge rows on purpose.

use std::path::{Path, PathBuf};

/// One rule: the needles that mark such a write, and the files (paths from `iso/crates/`) that
/// are its helpers.
struct Rule {
    what: &'static str,
    needles: &'static [&'static str],
    helpers: &'static [&'static str],
}

const RULES: &[Rule] = &[
    Rule {
        what: "a signed bucket row changes only by rowsig's compare-and-set (BucketRow::change), \
               its read-only state only through the holds of its writers (K1-1)",
        needles: &[
            "update buckets set",
            ".set_read_only(",
            ".lock_archived(",
            ".unlock_archived(",
        ],
        helpers: &["azlin-proto/src/rowsig.rs", "azlin-proto/src/control.rs"],
    },
    Rule {
        what: "a provider event's id is noted only by payments' webhook_note (in its effect's \
               transaction) or webhook_applied (an event whose effect wrote nothing) (K2-17)",
        needles: &["into webhook_events("],
        helpers: &["azlin-token/src/payments.rs"],
    },
    Rule {
        what: "a token-master generation is written once, never replaced (K2-9)",
        needles: &["replace into master_generations"],
        helpers: &[],
    },
    Rule {
        what: "a node's token or block key is sealed only while the node is there with its key \
               (upkeep::sealed_to_node, stmts::block_key_sealed) (K2-11)",
        needles: &[
            "into node_tokens(",
            "into export_tokens(",
            "into block_keys(",
        ],
        helpers: &["azlin-token/src/upkeep.rs", "azlin-proto/src/stmts.rs"],
    },
];

/// The crates of the control plane whose sources the gate reads.
const SCANNED: &[&str] = &["azlin-token/src", "azctl/src", "azlin-proto/src"];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("iso/crates")
        .to_path_buf()
}

/// Every `.rs` file under `dir` that is not test code.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if p.is_dir() {
            if name != "tests" && name != "testing" {
                sources(&p, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            out.push(p);
        }
    }
}

/// The text of a source file without its test module: an inline `#[cfg(test)] mod x { ... }`
/// ends the file by convention; a `#[cfg(test)]` path module is one line.
fn without_tests(text: &str) -> String {
    let mut out = String::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim() == "#[cfg(test)]" {
            // the attributes after it, then the item
            while lines
                .peek()
                .is_some_and(|l| l.trim_start().starts_with("#["))
            {
                lines.next();
            }
            match lines.next() {
                Some(item) if item.trim_end().ends_with('{') && item.contains("mod ") => break,
                _ => continue,
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// `text` as the gate reads it, with the line each byte came from: lower case, a string's line
/// continuation (`\` and its line break) taken out, every run of white space one space, none
/// before `(`. So `INSERT INTO webhook_events (` reads `insert into webhook_events(`, also when
/// the code splits it over lines (TESTREVIEW27 rf5_gate_tests.rs:20: a needle was matched as
/// written, and `into webhook_events (` passed `into webhook_events(`).
fn normalized(text: &str) -> (String, Vec<usize>) {
    let mut out = String::new();
    let mut lines = Vec::new();
    let mut line = 1;
    let mut space = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'\n') {
            continue;
        }
        if c.is_whitespace() {
            if c == '\n' {
                line += 1;
            }
            space = true;
            continue;
        }
        if space && !out.is_empty() && c != '(' {
            out.push(' ');
            lines.push(line);
        }
        space = false;
        for l in c.to_lowercase() {
            let before = out.len();
            out.push(l);
            lines.extend(std::iter::repeat(line).take(out.len() - before));
        }
    }
    (out, lines)
}

/// The lines (from 1) of `text` where `needle` is written, as [`normalized`] reads both.
fn hits(text: &str, needle: &str) -> Vec<usize> {
    let (read, lines) = normalized(text);
    let (needle, _) = normalized(needle);
    let mut found: Vec<usize> = read
        .match_indices(needle.as_str())
        .map(|(at, _)| lines[at])
        .collect();
    found.dedup();
    found
}

#[test]
fn rf5_gate_no_control_database_write_bypasses_its_helper() {
    let root = crates_dir();
    let mut files = Vec::new();
    for dir in SCANNED {
        sources(&root.join(dir), &mut files);
    }
    assert!(
        files.len() > 50,
        "the gate reads the control plane's sources: {} files under {}",
        files.len(),
        root.display()
    );
    let mut bypasses = Vec::new();
    let mut seen = vec![0usize; RULES.len()];
    for f in &files {
        let rel = f
            .strip_prefix(&root)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        let text = without_tests(&std::fs::read_to_string(f).unwrap());
        let source: Vec<&str> = text.lines().collect();
        for (i, rule) in RULES.iter().enumerate() {
            let mut at: Vec<usize> = rule
                .needles
                .iter()
                .flat_map(|needle| hits(&text, needle))
                .collect();
            at.sort_unstable();
            at.dedup();
            for n in at {
                seen[i] += 1;
                if !rule.helpers.contains(&rel.as_str()) {
                    let line = source.get(n - 1).map_or("", |l| l.trim());
                    bypasses.push(format!("{rel}:{n}: {line} ({})", rule.what));
                }
            }
        }
    }
    assert!(
        bypasses.is_empty(),
        "{} write(s) bypass their helper:\n{}",
        bypasses.len(),
        bypasses.join("\n")
    );
    for (i, rule) in RULES.iter().enumerate() {
        // a rule with a helper finds the helper's own writes: its needles still match the code
        assert!(
            rule.helpers.is_empty() || seen[i] > 0,
            "the rule finds its helper's own writes: {}",
            rule.what
        );
    }
}

/// The gate's reading of a file: a test module is left out, the code before and after a test
/// helper is read.
#[test]
fn rf5_gate_reads_code_and_leaves_out_test_modules() {
    let text = "fn a() {}\n#[cfg(test)]\nfn helper() {}\nfn b() { update buckets set }\n#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod x_tests;\nfn c() {}\n#[cfg(test)]\nmod tests {\n    fn t() { update buckets set }\n}\n";
    let kept = without_tests(text);
    assert!(kept.contains("fn a()") && kept.contains("fn b()") && kept.contains("fn c()"));
    assert!(!kept.contains("fn helper()"), "{kept}");
    assert!(!kept.contains("fn t()"), "{kept}");
    assert_eq!(kept.matches("update buckets set").count(), 1);
}

/// TESTREVIEW27 (rf5_gate_tests.rs:20, :151, P1): every needle of every rule is found in a line
/// planted for it, written each way code may write it - as is, in capitals, with a space before
/// `(`, with two spaces, and split over two lines by a string's continuation - not only one
/// needle per rule; and a statement of another kind is no hit.
#[test]
fn rf5_gate_finds_every_needle_however_it_is_written() {
    for rule in RULES {
        for needle in rule.needles {
            let variants = [
                needle.to_string(),
                needle.to_uppercase(),
                needle.replace('(', " ("),
                needle.replacen(' ', "  ", 1),
                needle.replacen(' ', " \\\n            ", 1),
            ];
            for v in variants {
                let src = format!("fn planted() {{\n    let sql = \"{v} x\";\n}}\n");
                assert_eq!(
                    hits(&src, needle),
                    vec![2],
                    "{needle}: not found in {src:?} ({})",
                    rule.what
                );
            }
        }
    }
    for other in [
        "let q = \"select * from webhook_events where event_id = ?\";",
        "let q = \"update buckets_stats set n = 1\";",
        "let q = \"select gen from master_generations\";",
    ] {
        for rule in RULES {
            for needle in rule.needles {
                assert!(hits(other, needle).is_empty(), "{needle} in {other}");
            }
        }
    }
}

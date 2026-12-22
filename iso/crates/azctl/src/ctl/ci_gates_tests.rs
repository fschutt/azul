//! ARCH27 RF12, the CI half (K9-14, C34, n11): the workflows run every supply-chain gate and
//! excuse none, the Workers' deny.toml are iso's, cargo audit takes deny.toml's ignores, the
//! nightly's witness test is one that exists, and docs/COMMANDS.md is checked against the built
//! azctl. And ARCH28 RF32 (REVIEW28 T2-*): the workflows are read as YAML, not as text -
//! `iso/scripts/workflow_lint.py` holds WL1-WL10 and these tests ask it (`--runs` for the run
//! scripts) - every manifest is built, the fuzz crate resolves and its matrix is its manifest's,
//! every `#[ignore]` and every moved pin is accounted for, and `iso/scripts/ci-local.sh` runs what
//! the `check` job runs.
//!
//! The workflows are `workflow_dispatch` only (the owner starts CI by hand), so no gate they hold
//! runs on a push: what these tests certify is their structure, and they run in every `cargo test`;
//! ci-local.sh is the per-commit gate that runs the same checks (REVIEW28 C2-TS5).
//!
//! The Python tools need python3 with PyYAML (and Python 3.11 for tomllib). Without them a test says
//! SKIP, unless `AZ_REQUIRE=1` (CI sets it): then it fails, because a gate that passes by not
//! running is no gate.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn read(rel: &str) -> String {
    let p = repo().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// `AZ_REQUIRE=1`: a tool that is missing fails the test that wanted it instead of skipping it.
fn required() -> bool {
    std::env::var("AZ_REQUIRE").is_ok_and(|v| v == "1")
}

/// Whether python3 with PyYAML and tomllib is there; the test returns when it is not (and says so),
/// or fails under AZ_REQUIRE=1.
fn python() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    let ok = *OK.get_or_init(|| {
        Command::new("python3")
            .args(["-c", "import yaml, tomllib"])
            .output()
            .is_ok_and(|o| o.status.success())
    });
    if !ok {
        assert!(
            !required(),
            "AZ_REQUIRE=1 and python3 with PyYAML and tomllib is missing (pip3 install PyYAML==6.0.2; Python 3.11 or later)"
        );
        eprintln!("SKIP: python3 with PyYAML and tomllib is not installed (the workflow gates did not run)");
    }
    ok
}

/// Runs `python3 iso/scripts/<script> <args>` in the repository: (exit code, stdout and stderr).
fn script(script: &str, args: &[&str]) -> (i32, String) {
    let out = Command::new("python3")
        .arg(repo().join("iso/scripts").join(script))
        .args(args)
        .current_dir(repo())
        .output()
        .unwrap_or_else(|e| panic!("python3 {script}: {e}"));
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), text)
}

/// One `run:` step as the lint reads it (`workflow_lint.py --runs`): the YAML parsed, not scanned.
#[derive(Debug, Clone, serde::Deserialize)]
struct Run {
    file: String,
    job: Option<String>,
    step: String,
    working_directory: Option<String>,
    lines: Vec<String>,
    script: String,
    continue_on_error: bool,
}

/// Every `run:` step of the workflows and composite actions, in file order; None where the Python
/// tools are missing (see [`python`]).
fn runs() -> Option<&'static Vec<Run>> {
    static RUNS: OnceLock<Option<Vec<Run>>> = OnceLock::new();
    RUNS.get_or_init(|| {
        if !python() {
            return None;
        }
        let (code, text) = script("workflow_lint.py", &["--runs"]);
        assert_eq!(code, 0, "workflow_lint.py --runs: {text}");
        Some(serde_json::from_str(&text).unwrap_or_else(|e| panic!("--runs said {e}: {text}")))
    })
    .as_ref()
}

/// The non-blank lines of the `run:` steps of workflow `file` (its file name), of `job` if named.
fn lines(file: &str, job: Option<&str>) -> Vec<String> {
    runs()
        .map(|all| {
            all.iter()
                .filter(|r| r.file.ends_with(&format!("workflows/{file}")))
                .filter(|r| job.is_none() || r.job.as_deref() == job)
                .flat_map(|r| r.lines.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// n11: the Workers' deny.toml are copies of iso's, so the policy cannot drift between them.
/// `UPDATE_PINS=1` copies iso/deny.toml over them.
#[test]
fn rf12_pin_workers_deny_toml() {
    let policy = read("iso/deny.toml");
    assert!(policy.contains("[advisories]"), "iso/deny.toml");
    for w in ["token", "watcher"] {
        azlin_proto::pins::file(&repo().join(format!("iso/azworker/{w}/deny.toml")), &policy);
    }
}

/// K9-14, C34: CI runs every supply-chain gate (run_all.sh: lockfile, build-script digests,
/// environment reads, cargo-deny, cargo-audit, cargo-vet) with every tool required, the weekly run
/// with the cooldown floor too, and no workflow excuses a gate's failure with `|| true` or with
/// `continue-on-error` (read from the YAML: the old check looked at `run:` lines only and never saw
/// the key on a line of its own, REVIEW28 C2-TS5, X-AR4-34).
#[test]
fn k9_14_ci_runs_every_supply_chain_gate_and_excuses_none() {
    let Some(all_runs) = runs() else { return };
    let audit = lines("iso.yml", Some("audit"));
    assert!(
        audit
            .iter()
            .any(|l| l == "AZ_SC_REQUIRE=1 scripts/supply-chain/run_all.sh"),
        "the audit job runs every gate with the tools required: {audit:?}"
    );
    assert!(
        audit
            .iter()
            .any(|l| l.starts_with("cargo install cargo-vet ")),
        "cargo-vet is installed: {audit:?}"
    );
    assert!(
        lines("iso-weekly.yml", None)
            .iter()
            .any(|l| l.contains("AZ_SC_REQUIRE=1 scripts/supply-chain/run_all.sh --with-cooldown")),
        "the weekly run has the cooldown floor"
    );
    let gates = ["cargo deny", "cargo audit", "cargo vet", "run_all.sh"];
    let mut files = std::collections::BTreeSet::new();
    for r in all_runs {
        files.insert(r.file.clone());
        for l in &r.lines {
            if gates.iter().any(|g| l.contains(g)) {
                assert!(!l.contains("|| true"), "{}: a gate excused: {l}", r.file);
            }
        }
        if r.continue_on_error {
            assert!(
                !r.lines.iter().any(|l| gates.iter().any(|g| l.contains(g))),
                "{}: step {} runs a gate and may fail: {:?}",
                r.file,
                r.step,
                r.lines
            );
        }
    }
    assert!(files.len() >= 5, "{} files read: {files:?}", files.len());
    // the gates need azul's scripts beside the contract crate
    let sibling = read(".github/actions/azul-sibling/action.yml");
    assert!(
        sibling.contains("git sparse-checkout set examples scripts/supply-chain"),
        "the azul sibling brings scripts/supply-chain"
    );
    // run_all.sh: a missing tool fails under AZ_SC_REQUIRE, and cargo audit's verdict counts
    let all = read("iso/scripts/supply-chain/run_all.sh");
    assert!(
        !all.lines()
            .any(|l| l.trim_start().starts_with("echo") && l.contains("not installed")),
        "a missing tool only echoed is a gate that passes by not running"
    );
    let audit = all
        .split("cargo audit ${ignores")
        .nth(1)
        .and_then(|a| a.split("\nelse").next())
        .expect("run_all.sh runs cargo audit");
    assert!(
        audit.contains("PIPESTATUS"),
        "cargo audit's exit counts: {audit}"
    );
    assert!(
        all.contains("--ignore \"$id\""),
        "cargo audit takes deny.toml's ids"
    );
}

/// C34: deny.toml is the one list of ignored advisories (run_all.sh hands its ids to cargo audit):
/// every entry says why, and the two only cargo audit sees are on it.
#[test]
fn c34_every_ignored_advisory_is_in_deny_toml_with_its_reason() {
    let deny = read("iso/deny.toml");
    let entries: Vec<&str> = deny
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("{ id = \"RUSTSEC-"))
        .collect();
    assert!(entries.len() >= 6, "{entries:?}");
    for e in &entries {
        let reason = e
            .split("reason = \"")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .unwrap_or("");
        assert!(reason.len() > 40, "an ignore without its reason: {e}");
    }
    for id in ["RUSTSEC-2023-0089", "RUSTSEC-2026-0253"] {
        assert!(
            entries.iter().any(|e| e.contains(&format!("\"{id}\""))),
            "{id} (cargo audit lists it) is not in deny.toml"
        );
    }
}

/// TESTREVIEW27 (iso-nightly.yml): the nightly's independent Reed-Solomon step names a test that
/// exists, in the crate that has it, and fails unless it ran: `-p azctl` matched 0 tests and
/// passed every night.
#[test]
fn rf12_the_nightly_s_independent_rs_step_names_a_test_that_exists() {
    let runs = lines("iso-nightly.yml", None);
    if runs.is_empty() {
        return;
    }
    let i = runs
        .iter()
        .position(|l| l.contains("independent_rs"))
        .expect("the nightly runs independent_rs");
    let line = &runs[i];
    let krate = line
        .split("-p ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .unwrap();
    let path = line
        .split("--exact ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .expect("the step names the test by its path");
    let segs: Vec<&str> = path.split("::").collect();
    let (name, modules) = segs.split_last().unwrap();
    // the inline module is the last module; the file is the ones before it
    let (inline, files) = modules.split_last().unwrap();
    let file = repo()
        .join("iso/crates")
        .join(krate)
        .join("src")
        .join(files.join("/"))
        .with_extension("rs");
    let src = std::fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("{path}: {} ({e})", file.display()));
    assert!(
        src.contains(&format!("mod {inline} {{")) && src.contains(&format!("fn {name}()")),
        "{path} is no test of {}",
        file.display()
    );
    assert!(
        runs[i + 1..]
            .iter()
            .any(|l| l.contains("grep -q \"test result: ok. 1 passed\"")),
        "the step fails unless the one test ran: {runs:?}"
    );
}

/// RF12: docs/COMMANDS.md is generated from a built azctl's help; CI checks it against the azctl
/// it built, and runs the generator's own tests.
#[test]
fn rf12_ci_checks_commands_md_against_the_built_azctl() {
    let runs = lines("iso.yml", None);
    if runs.is_empty() {
        return;
    }
    assert!(
        runs.iter()
            .any(|l| l == "python3 scripts/gen_commands_md.py --check target/debug/azctl"),
        "{runs:?}"
    );
    assert!(runs
        .iter()
        .any(|l| l == "python3 -m unittest scripts/test_gen_commands_md.py"));
    let build = runs
        .iter()
        .position(|l| l.starts_with("cargo build -p azctl -p azinit --features azctl/dev"))
        .expect("the stack job builds azctl");
    let check = runs
        .iter()
        .position(|l| l.contains("gen_commands_md.py --check"))
        .unwrap();
    assert!(build < check, "the check runs after the build");
}

/// ARCH27 RF12, the hand-kept lists of K9 (ae0efa7e, 103678e5, 4a89d797): local/e2e.sh's list of
/// the checks `--only` takes missed one three times. It is now read from the script's own
/// `check <name> <function>` lines, and every such line names a function the script defines.
#[test]
fn rf12_e2e_sh_takes_its_check_names_from_its_check_lines() {
    let script = read("local/e2e.sh");
    assert!(
        !script
            .lines()
            .filter_map(|l| l
                .strip_prefix("CHECKS=\"")
                .or(l.strip_prefix("APPS_CHECKS=\"")))
            .any(|rest| !rest.starts_with("$(")),
        "a hand-kept list of the checks"
    );
    assert!(
        script.contains("CHECKS=\"$(sed -n 's/^check ")
            && script.contains("APPS_CHECKS=\"$(sed -n 's/^  check "),
        "the lists are read from the check lines"
    );
    // the same rule as the script's sed: `check <name> t_<fn>`, the apps' indented by two
    let mut checks = Vec::new();
    let mut apps = Vec::new();
    for line in script.lines() {
        let (list, rest) = if let Some(r) = line.strip_prefix("check ") {
            (&mut checks, r)
        } else if let Some(r) = line.strip_prefix("  check ") {
            (&mut apps, r)
        } else {
            continue;
        };
        let mut words = rest.split_whitespace();
        let (Some(name), Some(func), None) = (words.next(), words.next(), words.next()) else {
            panic!("e2e.sh: a check line is `check <name> <function>`: {line:?}");
        };
        assert!(func.starts_with("t_"), "{line:?}");
        assert!(
            script.contains(&format!("\n{func}() {{")),
            "e2e.sh: {name} runs {func}, which the script does not define"
        );
        list.push(name.to_string());
    }
    assert!(checks.len() >= 15, "{checks:?}");
    for want in ["stack", "purchase", "contract", "money", "chaos-token"] {
        assert!(checks.iter().any(|c| c == want), "{want}: {checks:?}");
    }
    assert!(apps.iter().any(|c| c == "conformance"), "{apps:?}");
}

/// C29: the Workers are workspaces of their own, which iso's fmt job does not reach: the workers
/// job checks their formatting, in each Worker's directory.
#[test]
fn c29_the_workers_formatting_is_checked() {
    let Some(all_runs) = runs() else { return };
    let fmt = all_runs
        .iter()
        .find(|r| {
            r.file.ends_with("workflows/iso.yml")
                && r.job.as_deref() == Some("workers")
                && r.lines.iter().any(|l| l == "cargo fmt -- --check")
        })
        .expect("the workers job checks formatting");
    assert_eq!(
        fmt.working_directory.as_deref(),
        Some("iso/azworker/${{ matrix.worker }}"),
        "the job runs in each Worker"
    );
}

/// Where the ALL scan reads: every file the iso crates and AzCtl compile, outside their tests.
const ALL_ROOTS: &[azlin_proto::pins::gate::Root] = &[
    azlin_proto::pins::gate::Root {
        dir: "iso/crates",
        min_files: 300,
    },
    azlin_proto::pins::gate::Root {
        dir: "apps/azctl/src",
        min_files: 50,
    },
];

/// Those files' tokens, as the shared gate reads them (test items and comments left out by the
/// lexer; a file it cannot read, or one no build compiles, fails it), by path.
fn shipped_tokens() -> Vec<(String, Vec<azlin_proto::pins::source::Tok>)> {
    azlin_proto::pins::gate::files(ALL_ROOTS)
        .into_iter()
        .map(|f| (f.rel, azlin_proto::pins::source::lex(&f.text)))
        .collect()
}

/// Each `enum` of `t` with the names at its body's top level (its variants).
fn enum_variants(t: &[azlin_proto::pins::source::Tok]) -> Vec<(String, Vec<String>)> {
    use azlin_proto::pins::source::Tok;
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 < t.len() {
        let Some(name) = t[i + 1].ident().filter(|_| t[i].is_ident("enum")) else {
            i += 1;
            continue;
        };
        let Some(open) = (i + 2..t.len()).find(|&j| t[j].is_punct('{') || t[j].is_punct(';'))
        else {
            break;
        };
        if !t[open].is_punct('{') {
            i = open;
            continue;
        }
        let (mut depth, mut k, mut variants) = (0, open, Vec::new());
        while k < t.len() {
            match &t[k] {
                Tok::Punct('{' | '(' | '[') => depth += 1,
                Tok::Punct('}' | ')' | ']') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Ident(v) if depth == 1 => {
                    let before = &t[k - 1];
                    let after = t.get(k + 1);
                    let starts =
                        before.is_punct('{') || before.is_punct(',') || before.is_punct(']');
                    let ends = after.is_some_and(|a| {
                        a.is_punct(',')
                            || a.is_punct('}')
                            || a.is_punct('(')
                            || a.is_punct('{')
                            || a.is_punct('=')
                    });
                    if starts && ends {
                        variants.push(v.clone());
                    }
                }
                _ => {}
            }
            k += 1;
        }
        out.push((name.to_string(), variants));
        i = k;
    }
    out
}

/// One `const ALL` (or `static`) of a file.
#[derive(Debug, PartialEq)]
struct AllList {
    /// Its first token.
    at: usize,
    /// The enum it lists: `T` of a `[T; N]` or a `&[T]` (`Self` resolved to its impl's type);
    /// None for any other type.
    ty: Option<String>,
    /// Its type as written, tokens joined.
    written: String,
    /// The `T::Variant` and `Self::Variant` names it lists.
    listed: Vec<String>,
}

/// A token's text, for a type as written.
fn tok_text(t: &azlin_proto::pins::source::Tok) -> String {
    use azlin_proto::pins::source::Tok;
    match t {
        Tok::Ident(s) => s.clone(),
        Tok::Str(s) => format!("{s:?}"),
        Tok::Punct(c) => c.to_string(),
    }
}

/// The type of the nearest `impl` before token `at` (`impl<..> T`, `impl X for T`).
fn enclosing_impl(t: &[azlin_proto::pins::source::Tok], at: usize) -> Option<String> {
    let k = (0..at).rev().find(|&k| t[k].is_ident("impl"))?;
    let mut j = k + 1;
    if t.get(j).is_some_and(|x| x.is_punct('<')) {
        let mut depth = 0;
        while j < at {
            if t[j].is_punct('<') {
                depth += 1;
            } else if t[j].is_punct('>') {
                depth -= 1;
                if depth == 0 {
                    j += 1;
                    break;
                }
            }
            j += 1;
        }
    }
    let mut name = t.get(j)?.ident()?.to_string();
    let mut m = j + 1;
    while m < at && !t[m].is_punct('{') {
        if t[m].is_ident("for") {
            name = t.get(m + 1)?.ident()?.to_string();
        }
        m += 1;
    }
    Some(name)
}

/// Every `const ALL:` (or `static`) of `t`, whatever its type: the scan names what it cannot
/// read instead of passing over it (TESTREVIEW27 ci_gates_tests.rs:416).
fn all_lists(t: &[azlin_proto::pins::source::Tok]) -> Vec<AllList> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < t.len() {
        let head = (t[i].is_ident("const") || t[i].is_ident("static"))
            && t[i + 1].is_ident("ALL")
            && t[i + 2].is_punct(':');
        if !head {
            i += 1;
            continue;
        }
        let end = azlin_proto::pins::source::item_end(t, i);
        let body = &t[i..end];
        let eq = body
            .iter()
            .position(|x| x.is_punct('='))
            .unwrap_or(body.len());
        let ty_toks = &body[3..eq];
        let written = ty_toks.iter().map(tok_text).collect::<String>();
        let named = match ty_toks {
            [open, name, semi, ..] if open.is_punct('[') && semi.is_punct(';') => name.ident(),
            [amp, open, name, close]
                if amp.is_punct('&') && open.is_punct('[') && close.is_punct(']') =>
            {
                name.ident()
            }
            _ => None,
        };
        let ty = match named {
            Some("Self") => enclosing_impl(t, i),
            other => other.map(str::to_string),
        };
        let listed = body[eq..]
            .windows(4)
            .filter(|w| {
                (w[0].is_ident("Self") || ty.as_deref().is_some_and(|ty| w[0].is_ident(ty)))
                    && w[1].is_punct(':')
                    && w[2].is_punct(':')
            })
            .filter_map(|w| w[3].ident().map(str::to_string))
            .collect();
        out.push(AllList {
            at: i,
            ty,
            written,
            listed,
        });
        i = end;
    }
    out
}

/// `ALL` lists the scan cannot check against an enum, each by its file and its type (the enum's
/// name, or the type as written), with why. Anything else it cannot read fails. The table is one
/// exception with one register id, X-DELTA-TESTFIX-10: lists of structs, names and constants, the
/// bit set of the verbs, and the lists a macro writes with their enum from one table ("complete by
/// construction").
const ALL_UNCHECKED: &[(&str, &str, &str)] = &[
    (
        "apps/azctl/src/runbooks.rs",
        "Runbook",
        "a list of structs, no enum (X-DELTA-TESTFIX-10)",
    ),
    (
        "iso/crates/azlin-tax/src/books.rs",
        "[&str;5]",
        "a list of names (X-DELTA-TESTFIX-10)",
    ),
    (
        "iso/crates/azlin-proto/src/placement/map.rs",
        "[(&str,Rule);6]",
        "named struct constants (X-DELTA-TESTFIX-10)",
    ),
    (
        "iso/crates/azinit/src/s3d/state.rs",
        "StateFile",
        "the macro writes the enum and its ALL from one table: complete by construction (X-DELTA-TESTFIX-10)",
    ),
    (
        "iso/crates/azlin-proto/src/events.rs",
        "EventKind",
        "the macro writes the enum and its ALL from one table: complete by construction (X-DELTA-TESTFIX-10)",
    ),
    (
        "iso/crates/azlin-proto/src/admin_doc.rs",
        "Route",
        "the macro writes the enum and its ALL from one table: complete by construction (X-DELTA-TESTFIX-10)",
    ),
    (
        "iso/crates/azlin-proto/src/authority.rs",
        "Verb",
        "the set of all four verbs as one bit set (Verb::ALL = READ | ADD | UPDATE | DELETE), no enum (X-DELTA-TESTFIX-10)",
    ),
];

/// The lines of `code` (a file's `gate::code`) where an `ALL` leaves out a variant of that file's
/// enum of its type: the scan's needle, read within one file.
fn all_gaps(code: &str) -> Vec<usize> {
    let (spanned, _) = azlin_proto::pins::source::lex_spans(code);
    let t: Vec<azlin_proto::pins::source::Tok> = spanned.iter().map(|(t, _)| t.clone()).collect();
    let enums = enum_variants(&t);
    all_lists(&t)
        .into_iter()
        .filter(|l| {
            enums.iter().any(|(n, v)| {
                l.ty.as_ref() == Some(n)
                    && !v.is_empty()
                    && !l.listed.is_empty()
                    && v.iter().any(|x| !l.listed.contains(x))
            })
        })
        .map(|l| code[..spanned[l.at].1.start].matches('\n').count() + 1)
        .collect()
}

/// The ALL scan's needle with its own cases (the coordinator's gate rules).
fn all_needle() -> azlin_proto::pins::gate::Needle {
    azlin_proto::pins::gate::Needle::spanning(
        "an ALL that leaves out a variant of its enum",
        all_gaps,
        &["enum E { A, B, C }\nconst ALL: [E; 2] = [E::A, E::B];".to_string()],
        &["enum E { A, B }\nconst ALL: [E; 2] = [E::A, E::B];".to_string()],
    )
}

/// `ALL` lists that leave variants out on purpose: (enum, the variants left out, why).
const ALL_SUBSETS: &[(&str, &[&str], &str)] = &[(
    "Phase",
    &["Done"],
    "disklife::burnin::Phase::ALL is every phase that does work; Done does none",
)];

/// ARCH27 RF12 (hand-kept lists; STATE_FILES was one): an enum's `ALL` names every variant of the
/// enum, so a variant added without its line in `ALL` (never walked, never carried, never shown)
/// fails here. Lists named otherwise are subsets by their name; an `ALL` that leaves a variant out
/// on purpose says why in ALL_SUBSETS.
#[test]
fn rf12_every_all_list_names_every_variant_of_its_enum() {
    azlin_proto::pins::gate::self_test(&[all_needle()]);
    let files = shipped_tokens();
    let mut enums: Vec<(String, String, Vec<String>)> = Vec::new();
    for (p, t) in &files {
        for (name, variants) in enum_variants(t) {
            enums.push((p.clone(), name, variants));
        }
    }
    let (mut checked, mut wrong, mut used) = (0, Vec::new(), Vec::new());
    let mut unchecked_used = Vec::new();
    for (p, t) in &files {
        for list in all_lists(t) {
            // the enum of this file, else the one of that name anywhere
            let found = list.ty.as_ref().and_then(|ty| {
                enums
                    .iter()
                    .filter(|(_, n, v)| n == ty && !v.is_empty())
                    .min_by_key(|(ep, _, _)| ep != p)
            });
            let readable = found.filter(|_| !list.listed.is_empty());
            let Some((_, _, variants)) = readable else {
                // a list the scan cannot check is named in ALL_UNCHECKED or fails
                let key = list.ty.clone().unwrap_or_else(|| list.written.clone());
                match ALL_UNCHECKED
                    .iter()
                    .position(|(f, k, _)| p.ends_with(f) && *k == key)
                {
                    Some(k) => unchecked_used.push(k),
                    None => wrong.push(format!(
                        "{p}: ALL: {} cannot be checked against an enum (list it in ALL_UNCHECKED with why): {list:?}",
                        list.written
                    )),
                }
                continue;
            };
            let ty = list
                .ty
                .clone()
                .expect("a list checked against its enum has one");
            let listed = list.listed;
            checked += 1;
            let left: Vec<&String> = variants.iter().filter(|v| !listed.contains(v)).collect();
            if left.is_empty() {
                continue;
            }
            let excused = ALL_SUBSETS
                .iter()
                .position(|(e, out, _)| *e == ty && left.iter().all(|v| out.contains(&v.as_str())));
            match excused {
                Some(k) => used.push(k),
                None => wrong.push(format!("{p}: {ty}::ALL leaves out {left:?}")),
            }
        }
    }
    assert!(checked >= 20, "the scan read the ALL lists ({checked})");
    assert!(
        wrong.is_empty(),
        "an ALL that misses variants of its enum (add them, or say why in ALL_SUBSETS):\n{}",
        wrong.join("\n")
    );
    for (k, (e, _, _)) in ALL_SUBSETS.iter().enumerate() {
        assert!(
            used.contains(&k),
            "ALL_SUBSETS names {e}, whose ALL is whole now"
        );
    }
    for (k, (f, ty, _)) in ALL_UNCHECKED.iter().enumerate() {
        assert!(
            unchecked_used.contains(&k),
            "ALL_UNCHECKED names {f} {ty}, which the scan reads now or which is gone"
        );
    }
}

/// The scan's readers: an enum's variants (with fields, discriminants, attributes) and an ALL's
/// names.
#[test]
fn rf12_the_all_scan_reads_variants_and_lists() {
    use azlin_proto::pins::source::lex;
    let t = lex("pub enum E<T> { #[default] A, B(u8), C { x: T }, D = 4 }\nimpl E<u8> { pub const ALL: [E<u8>; 2] = [E::A, E::B(0)]; }\nconst ALL: [E; 3] = [E::A, E::C { x: 1 }, E::D];");
    assert_eq!(
        enum_variants(&t),
        vec![(
            "E".to_string(),
            vec!["A".to_string(), "B".into(), "C".into(), "D".into()]
        )]
    );
    // `[E<u8>; 2]` is no plain `[Type; N]`: the scan names it as unreadable, it does not skip it
    assert_eq!(
        all_lists(&t)
            .into_iter()
            .map(|l| (l.ty, l.written, l.listed))
            .collect::<Vec<_>>(),
        vec![
            (None, "[E<u8>;2]".to_string(), vec![]),
            (
                Some("E".to_string()),
                "[E;3]".to_string(),
                vec!["A".to_string(), "C".into(), "D".into()]
            ),
        ]
    );
    // the needle names the line of the ALL that leaves a variant out, after a test module too
    let code = azlin_proto::pins::gate::code(
        "enum E { A, B }\n#[cfg(test)]\nmod t { const ALL: [E; 1] = [E::A]; }\nconst ALL: [E; 1] = [E::B];\n",
    );
    assert_eq!(all_gaps(&code), vec![4]);
}

/// TESTREVIEW27 ci_gates_tests.rs:416: the scan passed over (`continue`) a `[Self; N]`, a
/// `&[T]`, `Self::X` entries and any list it could not read. `Self` resolves to its impl's type,
/// a `&'static [T]` reads as `T`, and a list of another shape is named, not dropped.
#[test]
fn rf12_the_all_scan_names_what_it_cannot_read() {
    use azlin_proto::pins::source::lex;
    let t = lex("pub enum S { A, B }\nimpl S { pub const ALL: [Self; 2] = [Self::A, Self::B]; }\nimpl Tr for S { const ALL: &'static [S] = &[S::A]; }\nconst ALL: [(&str, S); 1] = [(\"a\", S::A)];");
    let lists: Vec<_> = all_lists(&t)
        .into_iter()
        .map(|l| (l.ty, l.written, l.listed))
        .collect();
    assert_eq!(
        lists,
        vec![
            (
                Some("S".to_string()),
                "[Self;2]".to_string(),
                vec!["A".to_string(), "B".into()]
            ),
            (
                Some("S".to_string()),
                "&[S]".to_string(),
                vec!["A".to_string()]
            ),
            (None, "[(&str,S);1]".to_string(), vec![]),
        ]
    );
    // with its enum's variants, the second list is the one a check fails on (it misses B)
    let variants = &enum_variants(&t)[0].1;
    assert!(variants.iter().all(|v| lists[0].2.contains(v)));
    assert!(!variants.iter().all(|v| lists[1].2.contains(v)));
    // and the needle names it
    let code = azlin_proto::pins::gate::code(
        "enum S { A, B }\nimpl S { const ALL: [Self; 1] = [Self::A]; }\n",
    );
    assert_eq!(all_gaps(&code), vec![2]);
}

/// ARCH27 K13 (chaos-catalogue.sh:67-75): a scenario run that failed with one FAIL naming the
/// features it needs was counted as pending, so a check that failed for a missing status
/// feature left the round green. Run against a stand-in azctl: a failed run is a failure
/// whatever its checks say; only a run that passed with an allowed check not run is pending.
#[cfg(unix)]
#[test]
fn k13_a_failed_scenario_naming_its_needs_is_a_failure_not_pending() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("azctl");
    std::fs::write(
        &fake,
        r#"#!/usr/bin/env bash
case "$*" in
  "test chaos --list") printf 'store scenario  stage  needs\na-fails  0  gc\nb-allowed  0  mode_a\n' ;;
  *"--scenario a-fails"*) echo '  FAIL the environment has what the scenario needs  0 ms  pending: needs gc (P6 garbage)'; echo 'result: FAILED (1 checks)'; exit 1 ;;
  *"--scenario b-allowed"*) echo '  pend the environment has what the scenario needs  0 ms  pending: needs mode_a (P7 mode (a))'; echo '  not run (allowed: client-side coding is not built): x: y'; echo 'result: ok (1 suites)' ;;
  "dev down") ;;
  *) echo "unexpected: $*" >&2; exit 3 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = dir.path().join("out");
    let run = std::process::Command::new("bash")
        .arg(repo().join("iso/tests/chaos-catalogue.sh"))
        .args(["store", "0", "1"])
        .env("AZCTL", &fake)
        .env("OUT", &out)
        .env("STATE", dir.path().join("state"))
        .output()
        .unwrap();
    let summary = std::fs::read_to_string(out.join("summary.txt")).unwrap();
    assert!(
        summary.contains("store share 0 of 1: 1 failed, 1 pending"),
        "{summary}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.status.code(), Some(1), "{summary}");
    let line = |name: &str| {
        summary
            .lines()
            .find(|l| l.starts_with(name))
            .map(String::from)
    };
    assert!(
        line("a-fails").is_some_and(|l| l.contains("result: FAILED")),
        "{summary}"
    );
    assert!(
        line("b-allowed").is_some_and(|l| l.contains("not run (allowed:")),
        "{summary}"
    );
}

// ---------------------------------------------------------------------------------------------
// ARCH28 RF32: the workflows and the manifests are read as what they are (REVIEW28 T2-*, X-AR4-*)
// ---------------------------------------------------------------------------------------------

/// X-AR4-34, C2-TS5: the repository's workflows and composite actions hold WL1-WL10 (workflow_lint.py).
/// A finding is a line `path:line: WLn: what`. Never weaken a rule to make a workflow pass: fix the
/// workflow (the tables of exceptions in the script carry a reason each).
#[test]
fn x_ar4_34_the_workflow_lint_finds_nothing() {
    if !python() {
        return;
    }
    let (code, text) = script("workflow_lint.py", &[]);
    assert_eq!(code, 0, "workflow_lint.py:\n{text}");
}

/// The lint's and the manifests script's own tests (each rule has a planted case it must find and a
/// clean one it must not): an oracle nothing tests may be one that cannot fail (ARCH28 rule 22).
#[test]
fn x_ar4_34_the_lint_and_manifest_scripts_pass_their_own_tests() {
    if !python() {
        return;
    }
    for file in [
        "test_workflow_lint.py",
        "test_manifests_built.py",
        "test_wrangler_deploy_config.py",
        // the ratchet of the source gates' baselines (X-DELTA-STRUCT-KIT-2): git on small repositories
        "test_gates_ratchet.py",
    ] {
        let out = Command::new("python3")
            .args(["-m", "unittest"])
            .arg(format!("scripts/{file}"))
            .current_dir(repo().join("iso"))
            .env("AZ_REQUIRE", if required() { "1" } else { "0" })
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{file}:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// T2-2, X-AR4-35: every Cargo.toml is a member of a workspace a workflow builds, or is built by
/// `--manifest-path` / a `working-directory:` with `--locked` and its lock beside it.
#[test]
fn t2_2_every_manifest_is_built_by_a_job() {
    if !python() {
        return;
    }
    let (code, text) = script("manifests_built.py", &[]);
    assert_eq!(code, 0, "manifests_built.py:\n{text}");
}

/// A workflow as it was before the fix, written to a temporary file named `name`, linted: (clean?, the
/// lint's report). The rules look at the file's name for their exceptions, so `iso.yml` is iso.yml.
fn lint_planted(name: &str, yaml: &str) -> Option<(bool, String)> {
    if !python() {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(name);
    std::fs::write(&file, yaml).unwrap();
    let (code, text) = script("workflow_lint.py", &[file.to_str().unwrap()]);
    Some((code == 0, text))
}

/// A planted workflow must be found by the rule: its report names `rule` (the first RED of each
/// finding, kept as a test so the lint cannot go blind to it).
fn assert_found(rule: &str, name: &str, yaml: &str) {
    let Some((clean, text)) = lint_planted(name, yaml) else {
        return;
    };
    assert!(!clean, "{rule} found nothing in the planted {name}");
    assert!(
        text.contains(&format!(": {rule}: ")),
        "{rule} not reported:\n{text}"
    );
}

const HEAD: &str = "name: t\non:\n  workflow_dispatch:\n    inputs:\n      jobs: {description: x, default: ''}\npermissions:\n  contents: read\n";
const PINNED: &str = "actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683 # v4.2.2";

macro_rules! planted {
    ($name:ident, $rule:literal, $file:literal, $yaml:expr) => {
        #[test]
        fn $name() {
            assert_found($rule, $file, &$yaml);
        }
    };
}

planted!(
    t2_6_a_workflow_with_an_azul_commit_of_its_own_is_found,
    "WL8",
    "azctl-standalone.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    env:\n      AZUL: e7a31f5f2cc5c2feb705b86162d614554c24f715\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n")
);
planted!(
    t2_9_a_tag_input_checked_out_as_a_ref_is_found,
    "WL7",
    "iso-release.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with:\n          ref: ${{{{ github.event.inputs.tag }}}}\n          persist-credentials: false\n")
);
planted!(
    t2_9_a_deploy_token_beside_an_install_is_found,
    "WL4",
    "iso-release.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - env:\n          CLOUDFLARE_API_TOKEN: ${{{{ secrets.CLOUDFLARE_API_TOKEN }}}}\n        run: |\n          cargo install worker-build --version 0.8.7 --locked\n          npx --yes wrangler@4.148.0 deploy --env trial\n")
);
planted!(
    t2_10_a_step_output_in_a_run_line_is_found,
    "WL3",
    "iso-kernel-check.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - run: ./target/release/azctl build bump-kernel ${{{{ steps.check.outputs.kernel_latest }}}}\n")
);
planted!(
    t2_10_a_checkout_that_keeps_its_token_is_found,
    "WL5",
    "iso-kernel-check.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n")
);
planted!(
    t2_13_a_concurrency_group_without_the_jobs_input_is_found,
    "WL9",
    "iso.yml",
    format!("{HEAD}concurrency:\n  group: ${{{{ github.workflow }}}}-${{{{ github.ref }}}}\n  cancel-in-progress: true\njobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n")
);
planted!(
    t2_14_an_unpinned_pip_install_is_found,
    "WL6",
    "iso.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - run: pip3 install --user awscli >/dev/null\n")
);
planted!(
    t2_14_an_apt_installed_tool_is_found,
    "WL6",
    "iso.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - run: sudo apt-get update && sudo apt-get install -y --no-install-recommends rclone\n")
);
planted!(
    t2_14_three_cargo_tools_on_one_unpinned_line_are_found,
    "WL6",
    "iso.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - run: cargo install cargo-audit cargo-deny cargo-vet --locked\n")
);
planted!(
    x_ar4_32_a_dispatch_input_in_a_run_line_is_found,
    "WL3",
    "iso-nightly.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - run: azctl test chaos --minutes ${{{{ github.event.inputs.minutes || 60 }}}}\n")
);
planted!(
    x_ar4_33_an_unpinned_nightly_toolchain_is_found,
    "WL6",
    "iso-nightly.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - uses: dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87 # stable\n        with:\n          toolchain: nightly\n")
);
planted!(
    c2_ts5_a_gate_excused_with_continue_on_error_is_found,
    "WL10",
    "iso.yml",
    format!("{HEAD}jobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: {PINNED}\n        with: {{persist-credentials: false}}\n      - name: audit\n        continue-on-error: true\n        run: AZ_SC_REQUIRE=1 scripts/supply-chain/run_all.sh\n")
);

/// X-AR4-12: the release half of the build axis is every unit test of the node, the contract and the
/// token server without `dev` - nothing filtered by name (the old step ran `-- k10_` only).
#[test]
fn x_ar4_12_the_release_shape_job_runs_every_unit_test_without_dev() {
    let Some(_) = runs() else { return };
    let unit = lines("iso.yml", Some("unit-release"));
    let all = unit
        .iter()
        .find(|l| l.starts_with("cargo test -p azinit -p azlin-proto -p azlin-token"))
        .unwrap_or_else(|| panic!("the unit-release job runs the three crates: {unit:?}"));
    assert!(all.contains("--lib"), "{all}");
    assert!(
        !all.contains("--features") && !all.contains(" -- "),
        "no dev feature and no name filter: {all}"
    );
    // and the regular round has no release step of its own left that filters by name
    let check = lines("iso.yml", Some("check"));
    assert!(
        !check.iter().any(|l| l.contains("-- k10_")),
        "the check job has the old release-build step: {check:?}"
    );
}

/// T2-6: azctl-standalone.yml builds the azul commit iso/AZUL_CONTRACT names (no commit, no input of
/// its own) and runs the contract pin test before it builds.
#[test]
fn t2_6_azctl_standalone_builds_the_azul_the_contract_names() {
    let text = read(".github/workflows/azctl-standalone.yml");
    assert!(
        !text.contains("azul_ref"),
        "the workflow has an azul input of its own"
    );
    let l = lines("azctl-standalone.yml", Some("build"));
    if l.is_empty() {
        return;
    }
    assert!(
        l.iter().any(|x| x.contains("azul-apps/iso/AZUL_CONTRACT")),
        "the commit is read from the contract file: {l:?}"
    );
    let pin = l
        .iter()
        .position(|x| x.contains("cargo test -p azlin-proto rf12_pin_azul_contract"))
        .expect("the job runs the contract pin test");
    let build = l
        .iter()
        .position(|x| x.contains("cargo build -r -p azul-dll"))
        .expect("the job builds libazul");
    assert!(pin < build, "the pin test runs before the long builds");
}

// --- the fuzz crate (T2-2, T2-TS8, X-AR4-35) ---

fn requirement(v: &toml::Value) -> Option<String> {
    match v {
        toml::Value::String(s) => Some(s.clone()),
        toml::Value::Table(t) => t.get("version").and_then(|v| v.as_str()).map(String::from),
        _ => None,
    }
}

/// T2-2: the fuzz manifest names no exact version of a crate the workspace pins. `=1.53.2` beside the
/// workspace's `=1.53.3` made the whole manifest unresolvable and none of the 28 targets built; azinit,
/// which the fuzz crate depends on by path, takes the exact pin from the workspace, and a second
/// exact pin is a second owner.
#[test]
fn t2_2_the_fuzz_manifest_pins_nothing_the_workspace_pins_differently() {
    let ws: toml::Table = read("iso/Cargo.toml").parse().unwrap();
    let fuzz: toml::Table = read("iso/fuzz/Cargo.toml").parse().unwrap();
    let ws_deps = ws["workspace"]["dependencies"].as_table().unwrap();
    let mut seen = 0;
    for (name, v) in fuzz["dependencies"].as_table().unwrap() {
        let (Some(mine), Some(theirs)) = (requirement(v), ws_deps.get(name).and_then(requirement))
        else {
            continue;
        };
        seen += 1;
        assert!(
            !mine.starts_with('='),
            "the fuzz manifest pins {name} {mine} beside the workspace's {theirs}: name a compatible range, azinit's pin decides"
        );
    }
    assert!(
        seen >= 2,
        "the comparison read {seen} shared crates (tokio, s3s, ...)"
    );
    // and the lock the images use decides: one tokio in the fuzz lock, the workspace's
    let tokio_ws = ws_deps["tokio"]["version"]
        .as_str()
        .unwrap()
        .trim_start_matches('=');
    let lock = read("iso/fuzz/Cargo.lock");
    let mut versions = Vec::new();
    let mut lines = lock.lines();
    while let Some(l) = lines.next() {
        if l == "name = \"tokio\"" {
            versions.push(
                lines
                    .next()
                    .unwrap_or("")
                    .trim_start_matches("version = \"")
                    .trim_end_matches('"')
                    .to_string(),
            );
        }
    }
    assert_eq!(
        versions,
        vec![tokio_ws.to_string()],
        "iso/fuzz/Cargo.lock holds the tokio the images use"
    );
}

/// The files that the fuzz targets include by `#[path]` and that are known to use `crate::` or
/// `super::` still, each with its owner: the fuzz crate has no `crate::s3d`, so such a file does not
/// compile there (E0432). The list only goes down; a row whose file is clean fails, so it is deleted.
/// Empty since init::parse lost its `crate::s3d` re-export (REVIEW28 T2-N1).
const CRATE_PATHS_PENDING: &[(&str, &str)] = &[];

/// Whether the code of `src` names a `crate::` or `super::` path, which a module of another crate (the
/// fuzz crate includes the file by `#[path]`) cannot have. Read through the shared source gate
/// ([`azlin_proto::pins::gate::code`], then its tokens): the file's tests (its own crate's) and its
/// comments are left out wherever they stand, a string is no path, and the code that follows a test
/// item is read. The reading this replaced cut the file at its first `#[cfg(test)]` as text: in
/// `init/parse.rs` that is a block of a function at line 217 of 1,559, so lines 217-708 of production
/// code were never looked at (X-DELTA-OPS-CMD-10).
fn names_a_crate_path(src: &str) -> bool {
    let code = azlin_proto::pins::gate::code(src);
    azlin_proto::pins::source::lex(&code).windows(3).any(|w| {
        (w[0].is_ident("crate") || w[0].is_ident("super"))
            && w[1].is_punct(':')
            && w[2].is_punct(':')
    })
}

/// T2-2: a file a fuzz target includes by `#[path]` is a module of the fuzz crate, where `crate::` is
/// the fuzz crate: it uses std and no `crate::` or `super::` path (parse.rs's header says so, and a
/// re-export added later broke it).
#[test]
fn t2_2_files_the_fuzz_crate_includes_by_path_use_no_crate_paths() {
    let dir = repo().join("iso/fuzz/fuzz_targets");
    let root = std::fs::canonicalize(repo()).unwrap();
    let mut offenders = std::collections::BTreeMap::new();
    let mut included = 0;
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let text = std::fs::read_to_string(e.path()).unwrap();
        for part in text.split("#[path = \"").skip(1) {
            let rel = part.split('"').next().unwrap();
            let file = std::fs::canonicalize(dir.join(rel))
                .unwrap_or_else(|err| panic!("{}: includes {rel}: {err}", e.path().display()));
            included += 1;
            if names_a_crate_path(&std::fs::read_to_string(&file).unwrap()) {
                let rel = file
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                offenders.insert(rel, e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    assert!(
        included >= 2,
        "the scan found {included} included files (init_parse, init_scrub)"
    );
    for (file, target) in &offenders {
        assert!(
            CRATE_PATHS_PENDING.iter().any(|(f, _)| *f == file.as_str()),
            "{target} includes {file} by #[path], and it uses crate:: or super:: outside its tests: the fuzz crate cannot compile it"
        );
    }
    for (f, why) in CRATE_PATHS_PENDING {
        assert!(
            offenders.contains_key(*f),
            "CRATE_PATHS_PENDING names {f}, which is clean now: delete the row ({why})"
        );
    }
}

/// X-DELTA-OPS-CMD-10: the reader of the files the fuzz crate includes reads what follows a test item and
/// what stands between two, takes a crate attribute that names `test` for no test module, and leaves out a
/// test module's own paths, a comment and a string. The cut it replaced read nothing after the first
/// `#[cfg(test)]` as text, so a `crate::` path after one (the planted violations below) passed.
#[test]
fn x_delta_ops_cmd_10_the_included_files_reader_reads_past_a_test_item() {
    for (what, src, names_a_path) in [
        (
            "a path after a declared test module",
            "#[cfg(test)]\nmod tests;\nfn f() { let _ = crate::s3d::x(); }\n",
            true,
        ),
        (
            "a path after an inline test module",
            "#[cfg(test)]\nmod tests {\n    use super::*;\n}\nfn f() { super::g(); }\n",
            true,
        ),
        (
            "a path between two test modules",
            "#[cfg(test)]\nmod a {}\nfn f() { crate::x(); }\n#[cfg(test)]\nmod b {}\n",
            true,
        ),
        (
            "a path after a crate attribute that names test",
            "#![cfg_attr(test, allow(dead_code))]\nfn f() { crate::x(); }\n",
            true,
        ),
        (
            "a path in the block that is not the test's",
            "fn f() {\n    #[cfg(test)]\n    { 1 }\n    #[cfg(not(test))]\n    { crate::x() }\n}\n",
            true,
        ),
        (
            "a path inside a test module only",
            "fn f() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn t() { crate::x(); }\n}\n",
            false,
        ),
        (
            "a comment and a string that say it",
            "// crate::x\nconst S: &str = \"super::y\";\nfn f() {}\n",
            false,
        ),
    ] {
        assert_eq!(names_a_crate_path(src), names_a_path, "{what}");
    }
    // the real file whose first test item is the block at line 217: the production code below it is read
    let parse = read("iso/crates/azinit/src/init/parse.rs");
    let at = |needle: &str| parse.lines().position(|l| l.contains(needle)).unwrap();
    assert!(
        at("pub const MAX_RUNNING_STEP") > at("fn local_floor"),
        "an item below the function whose block is the file's first test item"
    );
    assert!(
        azlin_proto::pins::gate::code(&parse).contains("pub const MAX_RUNNING_STEP"),
        "the code below the first test item is read"
    );
    assert!(!names_a_crate_path(&parse));
}

/// T2-2: the nightly's fuzz matrix is what its `fuzz-targets` job derives from the manifest's `[[bin]]`
/// names, and those are the files of fuzz_targets/ both ways (a hand list was nine targets short;
/// an orphan file is a target nobody builds or runs). The job's own script is run here.
#[cfg(unix)]
#[test]
fn t2_2_the_nightly_fuzz_matrix_lists_every_target_of_the_fuzz_manifest() {
    let fuzz: toml::Table = read("iso/fuzz/Cargo.toml").parse().unwrap();
    let mut bins: Vec<String> = fuzz["bin"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["name"].as_str().unwrap().to_string())
        .collect();
    bins.sort();
    // each [[bin]] is the file fuzz_targets/<name>.rs, and no file lacks its [[bin]]
    for b in fuzz["bin"].as_array().unwrap() {
        let name = b["name"].as_str().unwrap();
        assert_eq!(
            b["path"].as_str(),
            Some(format!("fuzz_targets/{name}.rs").as_str())
        );
    }
    let mut files: Vec<String> = std::fs::read_dir(repo().join("iso/fuzz/fuzz_targets"))
        .unwrap()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".rs")
                .map(String::from)
        })
        .collect();
    files.sort();
    assert_eq!(bins, files, "[[bin]] names and fuzz_targets/*.rs differ");
    assert!(bins.len() >= 28, "{} targets", bins.len());
    let Some(all_runs) = runs() else { return };
    let step = all_runs
        .iter()
        .find(|r| {
            r.file.ends_with("workflows/iso-nightly.yml")
                && r.job.as_deref() == Some("fuzz-targets")
        })
        .expect("the nightly has a fuzz-targets job");
    // the job's script writes `targets=[...]` to $GITHUB_OUTPUT: run it where it would run
    let out = tempfile::NamedTempFile::new().unwrap();
    let ran = Command::new("bash")
        .arg("-c")
        .arg(&step.script)
        .current_dir(repo())
        .env("GITHUB_OUTPUT", out.path())
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let written = std::fs::read_to_string(out.path()).unwrap();
    let list = written
        .lines()
        .find_map(|l| l.strip_prefix("targets="))
        .expect("targets=");
    let derived: Vec<String> = serde_json::from_str(list).unwrap();
    assert_eq!(derived, bins, "the job derives the manifest's targets");
    let fuzz_job: Vec<&Run> = all_runs
        .iter()
        .filter(|r| {
            r.file.ends_with("workflows/iso-nightly.yml") && r.job.as_deref() == Some("fuzz")
        })
        .collect();
    assert!(
        fuzz_job.iter().any(|r| r
            .lines
            .iter()
            .any(|l| l.starts_with("cargo fuzz run \"$TARGET\""))),
        "the fuzz job runs the matrix's target"
    );
    assert!(
        read(".github/workflows/iso-nightly.yml")
            .contains("fromJSON(needs.fuzz-targets.outputs.targets)"),
        "the fuzz job's matrix is the derived list"
    );
}

/// T2-2: iso.yml's check job builds every target of the fuzz crate against the lock the images use.
#[test]
fn t2_2_the_check_job_builds_the_fuzz_crate() {
    let check = lines("iso.yml", Some("check"));
    if check.is_empty() {
        return;
    }
    assert!(
        check
            .iter()
            .any(|l| l == "cargo check --manifest-path fuzz/Cargo.toml --bins --locked"),
        "{check:?}"
    );
}

/// T2-TS8: the token_webhooks target asserts that a body sent without its signature is refused (a
/// fuzzer cannot make an HMAC); the sibling creds.rs asserts the same of tokens. The target itself is
/// the test - `cargo fuzz run token_webhooks` - and this pins that its assertion is still there.
#[test]
fn t2_ts8_the_token_webhooks_target_asserts_that_an_unsigned_body_is_refused() {
    let src = read("iso/fuzz/fuzz_targets/token_webhooks.rs");
    let at = src
        .find("if !signed {")
        .expect("the target branches on `signed`");
    let after: String = src[at..].split_whitespace().collect();
    assert!(
        after.contains("assert!(verdict.is_err(),"),
        "an unsigned body that verified must fail the target"
    );
    assert!(
        !src.contains("let _ = p.adapter.verify_webhook"),
        "the verdict is not thrown away"
    );
}

// --- ARCH27-GATE: the gate before a commit is one script (G9, G13) ---

/// ARCH27-GATE, X-AR6 G9: iso/scripts/ci-local.sh runs the line CI runs. CI's clippy is
/// `--workspace --all-targets --features azctl/dev` (azctl/dev switches azinit's `dev` on too), the
/// script's is that per changed crate with the crate's own `dev`; the lint, the manifests and the fuzz
/// build of the `check` job are in it, and it parses.
#[cfg(unix)]
#[test]
fn arch27_gate_ci_local_runs_what_the_check_job_runs() {
    let sh = read("iso/scripts/ci-local.sh");
    let syntax = Command::new("bash")
        .arg("-n")
        .arg(repo().join("iso/scripts/ci-local.sh"))
        .output()
        .unwrap();
    assert!(
        syntax.status.success(),
        "{}",
        String::from_utf8_lossy(&syntax.stderr)
    );
    let Some(_) = runs() else { return };
    let check = lines("iso.yml", Some("check"));
    let clippy = check
        .iter()
        .find(|l| l.starts_with("cargo clippy"))
        .expect("the check job runs clippy");
    assert_eq!(
        clippy, "cargo clippy --workspace --all-targets --features azctl/dev -- -D warnings",
        "CI's clippy line (and the line ci-local.sh runs per crate)"
    );
    for needle in [
        "clippy -p \"$c\" --all-targets",
        "-D warnings",
        "azctl|azinit) echo dev",
        "scripts/workflow_lint.py",
        "scripts/manifests_built.py",
        "--manifest-path fuzz/Cargo.toml --bins --locked",
        "zigbuild check --target x86_64-unknown-linux-gnu -p azinit --features dev",
        "rustfmt --edition 2021 --check",
    ] {
        assert!(sh.contains(needle), "ci-local.sh lacks `{needle}`");
    }
    // what the check job runs of the gates is what the script runs
    for step in [
        "python3 scripts/workflow_lint.py",
        "python3 scripts/manifests_built.py",
        "cargo check --manifest-path fuzz/Cargo.toml --bins --locked",
    ] {
        assert!(
            check.iter().any(|l| l == step),
            "the check job lacks `{step}`"
        );
    }
}

// --- G10: every #[ignore] is a row (lane rule 6) ---

/// The `#[ignore]` attributes of Rust source `src`, as (the test's name, the reason if it has one). A
/// comment or a string that mentions one is no attribute (the lexer leaves comments out and makes
/// strings one token).
fn ignored_in(src: &str) -> Vec<(String, Option<String>)> {
    use azlin_proto::pins::source::{lex, Tok};
    let t = lex(src);
    let mut out = Vec::new();
    for i in 0..t.len().saturating_sub(3) {
        if !(t[i].is_punct('#') && t[i + 1].is_punct('[') && t[i + 2].is_ident("ignore")) {
            continue;
        }
        let reason = match (t.get(i + 3), t.get(i + 4)) {
            (Some(eq), Some(Tok::Str(s))) if eq.is_punct('=') => Some(s.clone()),
            _ => None,
        };
        let name = (i + 3..t.len())
            .find(|&j| t[j].is_ident("fn"))
            .and_then(|j| t.get(j + 1))
            .and_then(|n| n.ident())
            .unwrap_or("?")
            .to_string();
        out.push((name, reason));
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_files(&p, out);
            }
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

/// The rows of the ignore ledger as (file, test), each one checked: five columns, a kind the legend
/// knows, a reason; a runner for `env`, `helper` and `slow`; for `open` (a known bug) and `planned`
/// (a placeholder for code the plan has not built) no runner and a register row, named first in the
/// reason, that is still open - once it is closed the ignore has to go (`register` is ISSUES.tsv).
fn ledger_rows(ledger: &str, register: &str) -> std::collections::BTreeSet<(String, String)> {
    let mut rows = std::collections::BTreeSet::new();
    for line in ledger
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let c: Vec<&str> = line.split('\t').collect();
        assert_eq!(
            c.len(),
            5,
            "a row is file, test, kind, run by, why: {line:?}"
        );
        if c[0] == "file" {
            continue;
        }
        assert!(
            ["env", "helper", "slow", "open", "planned"].contains(&c[2]),
            "kind of {line:?}"
        );
        assert!(!c[4].trim().is_empty(), "a row says why: {line:?}");
        if c[2] == "open" || c[2] == "planned" {
            assert!(
                c[3].is_empty(),
                "a row of kind {} has no runner: {line:?}",
                c[2]
            );
            let id = c[4].split_whitespace().next().unwrap();
            let open = register.lines().any(|r| {
                r.split('\t').next() == Some(id)
                    && r.split('\t')
                        .nth(10)
                        .is_some_and(|s| s == "OPEN" || s.starts_with("PARTIAL"))
            });
            assert!(
                open,
                "{line:?} names {id}, which is not an open row of the register"
            );
        } else {
            assert!(!c[3].trim().is_empty(), "a row says what runs it: {line:?}");
        }
        assert!(
            rows.insert((c[0].to_string(), c[1].to_string())),
            "{line:?} twice"
        );
    }
    rows
}

/// G10, lane rule 6: an `#[ignore]`d test is a row of iso/scripts/ignored-tests.tsv - what it needs,
/// what runs it, why - and a row whose test is not ignored any more goes. An ignore that turns a
/// red green is an `open` row naming a register row that is open; a placeholder for code the plan has
/// not built is a `planned` row naming the row of that code (X-DELTA-INTEGRITY3-15). A new ignore is a
/// row in the same commit.
#[test]
fn g10_every_ignored_test_has_a_row() {
    use std::collections::BTreeSet;
    // the scanner, on planted source
    let planted = "#[test]\n#[ignore = \"needs sqld\"]\nfn a() {}\n// #[ignore] fn comment() {}\nconst S: &str = \"#[ignore] fn string()\";\n#[cfg(test)]\nmod t {\n    #[tokio::test]\n    #[ignore]\n    async fn b() {}\n    #[test]\n    fn not_ignored() {}\n}\n";
    assert_eq!(
        ignored_in(planted),
        vec![
            ("a".to_string(), Some("needs sqld".to_string())),
            ("b".to_string(), None)
        ]
    );
    let root = std::fs::canonicalize(repo()).unwrap();
    let mut files = Vec::new();
    for d in ["iso/crates", "iso/fuzz", "apps/azctl"] {
        rust_files(&root.join(d), &mut files);
    }
    assert!(files.len() > 300, "the scan read {} files", files.len());
    let mut found: BTreeSet<(String, String)> = BTreeSet::new();
    for f in &files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (name, _) in ignored_in(&std::fs::read_to_string(f).unwrap()) {
            found.insert((rel.clone(), name));
        }
    }
    let ledger = read("iso/scripts/ignored-tests.tsv");
    let register = std::fs::read_to_string(repo().join("notes/audits/closeout-2026-11/ISSUES.tsv"))
        .unwrap_or_default();
    let rows = ledger_rows(&ledger, &register);
    let missing: Vec<_> = found.difference(&rows).collect();
    assert!(
        missing.is_empty(),
        "ignored tests without a row in iso/scripts/ignored-tests.tsv (add the row in the same commit): {missing:?}"
    );
    let stale: Vec<_> = rows.difference(&found).collect();
    assert!(
        stale.is_empty(),
        "rows of tests that are not ignored any more: {stale:?}"
    );
}

/// A register row as ISSUES.tsv has it (14 columns, the status the 11th), for the planted ledgers.
fn planted_register_row(id: &str, status: &str) -> String {
    format!("{id}\tazul-apps\tsource\tarea\tfile:1\tK29\tMINOR\tMINOR\tunverified\ttitle\t{status}\t-\t\tref\n")
}

const PLANNED_LEDGER: &str =
    "file\ttest\tkind\trun by\twhy\nf.rs\tt1\tplanned\t\tX-PLAN-1 the sweep has no code\n";

/// X-DELTA-INTEGRITY3-15: a `planned` row - the placeholder test of code the plan has not built - is
/// tied to an OPEN register row like an `open` one, and the ledger kind says what the test is (T28
/// stood as `env`, "needs something the unit run has not", for a test of code that does not exist,
/// and nothing tied it to a row). The row stands while the register row is open or partial.
#[test]
fn g10_a_planned_row_stands_while_its_register_row_is_open() {
    for status in ["OPEN", "PARTIAL:abc123"] {
        let rows = ledger_rows(PLANNED_LEDGER, &planted_register_row("X-PLAN-1", status));
        assert_eq!(
            rows.into_iter().collect::<Vec<_>>(),
            vec![("f.rs".to_string(), "t1".to_string())],
            "{status}"
        );
    }
}

/// The negative control of the test above: once the register row of the missing code is closed the
/// ignore has to go - the test is filled in and un-ignored with the code, never ignored for good.
#[test]
#[should_panic(expected = "which is not an open row of the register")]
fn g10_a_planned_row_fails_once_its_register_row_is_closed() {
    ledger_rows(
        PLANNED_LEDGER,
        &planted_register_row("X-PLAN-1", "FIXED:abc123"),
    );
}

/// A `planned` row naming a row the register does not have fails the same way.
#[test]
#[should_panic(expected = "which is not an open row of the register")]
fn g10_a_planned_row_naming_no_register_row_fails() {
    ledger_rows(PLANNED_LEDGER, &planted_register_row("X-OTHER-1", "OPEN"));
}

/// A placeholder is run by nothing: a `planned` row that names a runner is a row of another kind.
#[test]
#[should_panic(expected = "a row of kind planned has no runner")]
fn g10_a_planned_row_has_no_runner() {
    ledger_rows(
        "f.rs\tt1\tplanned\tcargo test\tX-PLAN-1 the sweep has no code\n",
        &planted_register_row("X-PLAN-1", "OPEN"),
    );
}

// --- G7: a pin, a golden or a fixture that moves says why (lane rule 13) ---

/// The day the rule starts: commits before it are not asked (`git log --since`). Pin-Change is a trailer
/// of the commit message: `Pin-Change: <why nothing else moved>`.
const PIN_CHANGE_FROM: &str = "2026-11-05T01:50:00+01:00";

/// Whether `path` is a pin, a golden or a fixture: a file a test recomputes or a person blesses.
fn is_pin_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path == "iso/AZUL_CONTRACT"
        || (name.contains("golden") && name.ends_with(".txt"))
        || (path.starts_with("iso/azworker/") && name == "deny.toml")
        || path.starts_with("iso/fixtures/")
        || path == "iso/tests/s3tests-subset.txt"
        || matches!(
            path,
            "iso/scripts/supply-chain/env-exceptions.txt"
                | "iso/scripts/supply-chain/cooldown-exempt.txt"
                | "iso/scripts/supply-chain/build-script-policy.toml"
                | "iso/scripts/tool-pins.toml"
                | "iso/scripts/ci-requirements.txt"
        )
}

/// The commits of a `git log --format=%x1e%H%x1f%B%x1f --name-only` that touch a pin file and carry
/// no `Pin-Change: <reason>` line: "<hash>: <file>".
fn pins_moved_without_a_reason(log: &str) -> Vec<String> {
    let mut out = Vec::new();
    for commit in log.split('\u{1e}').filter(|c| !c.trim().is_empty()) {
        let mut parts = commit.splitn(3, '\u{1f}');
        let (hash, body, files) = (
            parts.next().unwrap_or("").trim(),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        );
        let says_why = body.lines().any(|l| {
            l.strip_prefix("Pin-Change:")
                .is_some_and(|r| !r.trim().is_empty())
        });
        if says_why {
            continue;
        }
        for f in files.lines().map(str::trim).filter(|f| is_pin_file(f)) {
            out.push(format!("{}: {f}", &hash[..hash.len().min(10)]));
        }
    }
    out
}

/// Commits that moved a recorded answer without the trailer (X-DELTA-TESTFIX-13). Two were made on the
/// day the rule began (2026-11-05). The coordinator's re-pins of iso/AZUL_CONTRACT of 2026-11-11 and
/// 2026-11-13 came six and eight days after it, and the second one found the rule only when this gate
/// went red. Two more came in December: a hand re-pin and the 3-D Secure commit of azlin-token. History
/// is not amended (they are pushed), so each is named here by its first ten digits with why nothing
/// else moved. A commit made after the last row carries the trailer.
const PIN_CHANGE_EXEMPT: &[(&str, &str)] = &[
    (
        "285a27631a",
        "REVIEW28 C2-5, the pager: the Cloud servers' recorded answer was renamed to the file name of the paged request (`servers_per_page=50`) and carries the whole `meta.pagination` the pager reads; no golden, digest or contract moved (X-DELTA-TESTFIX-13)",
    ),
    (
        "0e7d89c11b",
        "REVIEW28 C2-2, C2-TS3: Cloudflare's recorded pool list gained the `description` stamp the new `lb sync` writes and reads; no golden, digest or contract moved (X-DELTA-TESTFIX-13)",
    ),
    (
        "07738ff748",
        "X-DELTA-AZDRIVE-MONEY-12, the coordinator's re-pin of iso/AZUL_CONTRACT to the pushed azul 0.0.17 tip (32dd4011b), written by rf12_pin_azul_contract under UPDATE_PINS=1 before the coordinator had read this rule; the commit message names the contract version, the digest and the pushed commit; nothing else moved (X-DELTA-TESTFIX-13)",
    ),
    (
        "f4e73d3b93",
        "X-COORD-PIN-1, the coordinator's re-pin of iso/AZUL_CONTRACT to the pushed azul PR-branch commit 5286760c2 (2026-11-13), written by rf12_pin_azul_contract under UPDATE_PINS=1 and committed without the trailer; the commit message names the pushed commit and the contract (version 3, fixtures digest aa27efdfaa8c9d78); nothing else moved; every later re-pin carries `Pin-Change:` (D-PIN-1113)",
    ),
    (
        "6740511fc4",
        "X-DELTA-OFFSITE8B-4, ARCH31-4R unit U2, the schema batch of the restore latch: SCHEMA_SHA256 moved from 3bae3ca6 to version 4's hash (restore_outcomes, the two report columns of restore_requests, two indexes) and the version-3 fixture control-v3.sql was added, both written by the schema tests under UPDATE_PINS=1; nothing else moved; made before the lane had read this rule, every later commit of the lane that moves a pin carries `Pin-Change:`",
    ),
    (
        "2ace349c61",
        "X-DELTA-TESTFIX-13, the re-pin of iso/AZUL_CONTRACT of 2026-12-08 to azul 8865a45cc9 (libazul builds there), made by hand without the trailer; its message names the commit, the contract number and the fixtures digest, which both stay; nothing else moved; pushed, so not amended",
    ),
    (
        "55c65d8ae7",
        "X-DELTA-TESTFIX-13, azlin-token's 3-D Secure commit moved iso/AZUL_CONTRACT to the azul commit that holds azlin-contract's sca module without the trailer; its message names the move, the contract version and the fixtures digest, which both stay; nothing else moved; pushed, so not amended",
    ),
];

/// `bad` (the "<hash>: <file>" lines of [`pins_moved_without_a_reason`]) without the commits of
/// `exempt`.
fn not_exempt(bad: Vec<String>, exempt: &[(&str, &str)]) -> Vec<String> {
    bad.into_iter()
        .filter(|line| {
            !exempt
                .iter()
                .any(|(hash, _)| line.starts_with(&format!("{hash}: ")))
        })
        .collect()
}

fn git_out(args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(args)
        .current_dir(repo())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// G7: the check, on planted logs.
#[test]
fn g7_the_pin_change_check_finds_a_pin_moved_without_a_reason() {
    let log = |hash: &str, body: &str, files: &[&str]| {
        format!("\u{1e}{hash}\u{1f}{body}\u{1f}\n\n{}\n", files.join("\n"))
    };
    let planted = [
        log(
            "a111111111111",
            "fix: x\n\nbody\n",
            &["iso/AZUL_CONTRACT", "src/a.rs"],
        ),
        log(
            "b222222222222",
            "fix: y\n\nPin-Change: only the contract moved; the fixtures digest is the same\n",
            &["iso/AZUL_CONTRACT"],
        ),
        log(
            "c333333333333",
            "fix: z\n\nPin-Change:\n",
            &["iso/crates/azlin-proto/src/tests/raft_golden.txt"],
        ),
        log(
            "d444444444444",
            "fix: w\n",
            &["iso/crates/azctl/src/ctl/mod.rs", "iso/docs/COMMANDS.md"],
        ),
        log(
            "e555555555555",
            "fix: v\n",
            &[
                "iso/azworker/token/deny.toml",
                "iso/fixtures/rsa/notify-message.txt",
            ],
        ),
    ]
    .concat();
    assert_eq!(
        pins_moved_without_a_reason(&planted),
        vec![
            "a111111111: iso/AZUL_CONTRACT".to_string(),
            "c333333333: iso/crates/azlin-proto/src/tests/raft_golden.txt".to_string(),
            "e555555555: iso/azworker/token/deny.toml".to_string(),
            "e555555555: iso/fixtures/rsa/notify-message.txt".to_string(),
        ],
        "a reason, a reason that is empty, a pin among other files, no pin at all"
    );
}

/// G7: the exemptions excuse the commits they name and no other, each says why, and a commit that
/// is named by its hash and a file of a path that merely starts alike is not excused.
#[test]
fn g7_an_exempt_commit_is_excused_and_no_other_is() {
    let bad = vec![
        "285a27631a: iso/fixtures/a-type/GET servers_per_page=50.json".to_string(),
        "285a27631b: iso/fixtures/a-type/GET servers.json".to_string(),
        "0e7d89c11b: iso/fixtures/cloudflare/GET pools.json".to_string(),
        "ffffffffff: iso/AZUL_CONTRACT".to_string(),
    ];
    assert_eq!(
        not_exempt(bad, PIN_CHANGE_EXEMPT),
        vec![
            "285a27631b: iso/fixtures/a-type/GET servers.json".to_string(),
            "ffffffffff: iso/AZUL_CONTRACT".to_string(),
        ],
        "an exempt commit is excused, a commit of another hash is not"
    );
    for (hash, why) in PIN_CHANGE_EXEMPT {
        assert_eq!(hash.len(), 10, "{hash}: the first ten digits");
        assert!(
            hash.chars().all(|c| c.is_ascii_hexdigit()),
            "{hash} is no hash"
        );
        assert!(why.len() > 40, "{hash} says no reason: {why:?}");
    }
}

/// X-DELTA-TESTFIX-9 (ARCH29 C3): an exception is a reason AND a register id. Every row of this
/// file's two exemption tables (the ALL lists the rf12 scan cannot check, the commits that moved a
/// pin before the rule was read) names one, so a new exemption with no id fails here and not in a
/// review; the check itself (a word of the reason that matches the register's id grammar, the
/// annotation kit's) is held against ids it must take and words that only look like one.
#[test]
fn x_delta_testfix_9_every_exemption_of_the_ci_gates_names_its_register_id() {
    use azlin_proto::pins::gate::kit::annotation::id_is_valid;
    let names_an_id = |reason: &str| {
        reason
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .any(id_is_valid)
    };
    for (file, ty, why) in ALL_UNCHECKED {
        assert!(
            names_an_id(why),
            "ALL_UNCHECKED {file} {ty}: the reason names no register id: {why:?}"
        );
    }
    for (commit, why) in PIN_CHANGE_EXEMPT {
        assert!(
            names_an_id(why),
            "PIN_CHANGE_EXEMPT {commit}: the reason names no register id: {why:?}"
        );
    }
    for with in [
        "a bit set, no enum (X-DELTA-TESTFIX-10)",
        "REVIEW28 C2-5, the pager",
        "closed by X-DELTA-AZDRIVE-MONEY-12, the re-pin",
    ] {
        assert!(names_an_id(with), "{with:?} names an id");
    }
    for without in [
        "a list of names",
        "REVIEW28 alone",
        "complete by construction (a macro writes it)",
        "Verb::ALL = READ | ADD | UPDATE | DELETE",
        "the re-pin of 32dd4011b",
        "the sha-256 of the CSR",
    ] {
        assert!(!names_an_id(without), "{without:?} names no id");
    }
}

/// G7: since PIN_CHANGE_FROM no commit of this checkout moved a pin, golden or fixture without a
/// `Pin-Change:` trailer, nor changed the schema's pinned hash (`SCHEMA_SHA256`) without one
/// ([`PIN_CHANGE_EXEMPT`] excepted in both halves). (In a shallow clone the log is what the clone has; where there is
/// no git it says SKIP.)
#[test]
fn g7_no_commit_moved_a_pin_without_a_reason() {
    let since = format!("--since={PIN_CHANGE_FROM}");
    let Some(log) = git_out(&[
        "log",
        "--no-merges",
        &since,
        "--format=%x1e%H%x1f%B%x1f",
        "--name-only",
    ]) else {
        eprintln!("SKIP: no git history to read");
        return;
    };
    let bad = not_exempt(pins_moved_without_a_reason(&log), PIN_CHANGE_EXEMPT);
    assert!(
        bad.is_empty(),
        "commits that moved a pin, golden or fixture without a `Pin-Change: <why nothing else moved>` trailer: {bad:#?}"
    );
    // the schema's hash is a constant in schema.rs: found by what the diff changes, not by the path
    let schema = git_out(&[
        "log",
        "--no-merges",
        &since,
        "-G",
        "const SCHEMA_SHA256",
        "--format=%x1e%H%x1f%B%x1f",
        "--",
        "iso/crates/azctl/src/ctl/schema.rs",
    ])
    .unwrap_or_default();
    let moved: Vec<String> = schema
        .split('\u{1e}')
        .filter(|c| !c.trim().is_empty())
        .filter(|c| {
            !c.lines().any(|l| {
                l.strip_prefix("Pin-Change:")
                    .is_some_and(|r| !r.trim().is_empty())
            })
        })
        .map(|c| c.split('\u{1f}').next().unwrap_or("").trim().to_string())
        .collect();
    // the same table excuses the commits that forgot the trailer before the rule was read, by their first ten digits, as in the first half
    let moved = not_exempt(
        moved
            .iter()
            .map(|h| {
                format!(
                    "{}: iso/crates/azctl/src/ctl/schema.rs",
                    &h[..h.len().min(10)]
                )
            })
            .collect(),
        PIN_CHANGE_EXEMPT,
    );
    assert!(
        moved.is_empty(),
        "commits that changed SCHEMA_SHA256 without a `Pin-Change:` trailer: {moved:?}"
    );
}

// --- the kernel leaves out the interfaces the node never calls ---

/// The system interfaces the kernel's fragments leave out, named in `source`'s code: its comments and
/// its test items are not calls (a doc that says why the DHCP client is no AF_PACKET one is no raw
/// socket).
fn calls_of_an_unused_interface(source: &str) -> Vec<&'static str> {
    let code = azlin_proto::pins::gate::code(source);
    [
        "AF_PACKET",
        "io_submit",
        "io_uring_setup",
        "open_by_handle_at",
        "inotify_init",
        "signalfd(",
        "timerfd_create",
    ]
    .into_iter()
    .filter(|call| code.contains(call))
    .collect()
}

/// `file: [calls]` for every file of azinit's code that calls one of those interfaces (none today).
/// Read as a source gate reads, through `pins::gate`: the first reader walked the files and read
/// their text, and failed on the sentence of a doc.
pub(super) fn the_node_s_calls_of_unused_interfaces() -> Vec<String> {
    azlin_proto::pins::gate::files(&[azlin_proto::pins::gate::Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }])
    .iter()
    .filter_map(|f| {
        let calls = calls_of_an_unused_interface(&f.source);
        (!calls.is_empty()).then(|| format!("{} calls {calls:?}", f.rel))
    })
    .collect()
}

/// The reader finds a call and not a mention: the doc of `SYSCTLS_AFTER_NETWORK` says "an AF_PACKET
/// client would not see the check" and the gate failed on that sentence.
#[test]
fn the_unused_interface_gate_finds_a_call_and_not_a_comment_or_a_test() {
    let call = "fn open() { let s = unsafe { libc::socket(libc::AF_PACKET, 3, 0) }; }";
    assert_eq!(calls_of_an_unused_interface(call), ["AF_PACKET"]);
    let said = "/// init's client receives on a plain UDP socket (an AF_PACKET client would not see it)\n// io_uring_setup is not called either\nfn open() {}\n";
    assert!(calls_of_an_unused_interface(said).is_empty());
    let test = "#[cfg(test)]\nmod tests { fn t() { let _ = libc::AF_PACKET; } }\nfn open() {}\n";
    assert!(calls_of_an_unused_interface(test).is_empty());
}

// --- X-DELTA-MONEY-APPS-10: what the docs of the two hash chains may claim ---

/// The first block of `//!` lines of a source file, as one line of text.
fn module_docs(source: &str) -> String {
    source
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .map(|l| l.trim_start_matches("//!").trim())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a journal's module docs claim that `verify` cannot prove, and the limits they must name: it
/// finds an entry changed, removed, inserted or reordered in the middle of the chain; a cut tail
/// and a rewrite with every hash after it recomputed pass (T2-15).
fn chain_doc_faults(file: &str, source: &str) -> Vec<String> {
    let docs = module_docs(source);
    let mut out = Vec::new();
    for claim in ["proves no entry was changed", "can change unseen"] {
        if docs.contains(claim) {
            out.push(format!("{file} claims {claim:?}"));
        }
    }
    for said in ["tail", "T2-15"] {
        if !docs.contains(said) {
            out.push(format!(
                "{file} says nothing of {said:?}, the limit of the chain"
            ));
        }
    }
    out
}

/// The reader of the docs finds what they claimed (the text they had) and what they leave out.
#[test]
fn x_delta_money_apps_10_the_reader_of_the_chain_docs_finds_a_claim_and_a_missing_limit() {
    let old = "//! The journal. verify proves no entry was changed, removed, inserted or reordered, so no field can change unseen.\nuse x;\n";
    assert_eq!(
        chain_doc_faults("journal.rs", old),
        vec![
            "journal.rs claims \"proves no entry was changed\"".to_string(),
            "journal.rs claims \"can change unseen\"".to_string(),
            "journal.rs says nothing of \"tail\", the limit of the chain".to_string(),
            "journal.rs says nothing of \"T2-15\", the limit of the chain".to_string(),
        ]
    );
    let new = "//! The journal. verify finds a change in the middle of the chain;\n//! a cut tail passes it (T2-15).\nuse x;\n";
    assert!(chain_doc_faults("journal.rs", new).is_empty());
    // the docs are the first block only: a claim further down is a comment on code
    let below = "//! A tail passes (T2-15).\nuse x;\n//! proves no entry was changed\n";
    assert!(chain_doc_faults("journal.rs", below).is_empty());
}

/// X-DELTA-MONEY-APPS-10: the docs of the sales journal and of the books journal do not claim less
/// than azlin-tax's journal tests show (T2-15 reworded the plan only). Fails on the text they had:
/// "proves no entry was changed, removed, inserted or reordered" and "no field can change unseen".
/// A doc is words and no behaviour to call, so it is read as a source gate reads, through
/// `pins::gate` (azlin-tax is pure and holds no gate kit: its test used to `include_str!` them).
#[test]
fn x_delta_money_apps_10_the_docs_of_the_two_chains_do_not_claim_what_verify_cannot_prove() {
    let files = azlin_proto::pins::gate::files(&[azlin_proto::pins::gate::Root {
        dir: "iso/crates/azlin-tax/src",
        min_files: 10,
    }]);
    let mut faults = Vec::new();
    for name in ["journal.rs", "books.rs"] {
        let rel = format!("iso/crates/azlin-tax/src/{name}");
        let file = files
            .iter()
            .find(|f| f.rel == rel)
            .unwrap_or_else(|| panic!("{rel} is not among the files the gate reads"));
        faults.extend(chain_doc_faults(name, &file.source));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

// --- the security regressions' oracles (T2-7, T2-8, T2-TS3..5) ---

/// T2-7: the oracles of local/security tell a cut handshake from a dead port, an HTTP 404 and a
/// timeout, a refusal from a server error, and they count a failure that was printed at the end of a
/// pipeline (local/security/test_oracles.sh plants each, against a stand-in for curl).
#[cfg(unix)]
#[test]
fn t2_7_the_security_oracles_tell_a_cut_handshake_from_a_dead_port() {
    let out = Command::new("bash")
        .arg(repo().join("local/security/test_oracles.sh"))
        .output()
        .expect("bash");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("oracles: ") && text.contains(" cases"),
        "{text}"
    );
}

/// The scripts of local/security: path and text.
fn security_scripts() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![repo().join("local/security")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "sh") {
                let rel = p
                    .strip_prefix(repo().join("local/security"))
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.push((rel, std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// T2-7: a script that expects refusals first shows that the thing answers (`expect_open`): a refusal
/// measured against a service that is down proves nothing, and `r-cluster-01` passed against a dead port.
#[test]
fn t2_7_every_script_that_expects_a_refusal_first_shows_the_thing_answers() {
    // the command a line runs: its first word (a comment, a variable or a function name is another word)
    let calls = |text: &str, cmd: &str| {
        text.lines()
            .any(|l| l.split_whitespace().next() == Some(cmd))
    };
    let mut checked = 0;
    for (rel, text) in security_scripts() {
        if !rel.contains("/r-") {
            continue;
        }
        let refuses = [
            "expect_refused",
            "expect_handshake_fails",
            "expect_no_http_answer",
        ]
        .iter()
        .any(|f| calls(&text, f));
        if refuses {
            checked += 1;
            assert!(
                calls(&text, "expect_open"),
                "{rel} expects refusals and never runs an expect_open control"
            );
        }
    }
    assert!(checked >= 4, "{checked} scripts expect refusals");
}

/// T2-8: no script carries the old `# after: <unit>` marker (it had no end and named units nothing
/// defined: two properties that were built stayed XFAIL-only) and none carries `# xfail:` without a
/// date; oracles.sh's marker logic is tested in test_oracles.sh.
#[test]
fn t2_8_no_security_script_is_excused_by_an_open_ended_marker() {
    for (rel, text) in security_scripts() {
        if !rel.contains("/r-") {
            continue;
        }
        assert!(
            !text.lines().any(|l| l.starts_with("# after:")),
            "{rel} carries the retired `# after: <unit>` marker"
        );
        for l in text.lines().filter(|l| l.starts_with("# xfail:")) {
            assert!(
                l.contains(" until 20") && l.matches(' ').count() >= 4,
                "{rel}: `{l}` is not `# xfail: <register id> until <YYYY-MM-DD>`"
            );
        }
    }
    let run = read("local/security/run.sh");
    assert!(
        run.contains("xfail_marker"),
        "run.sh reads the marker through oracles.sh"
    );
    assert!(
        run.contains("! grep -q '^FAIL ' \"$logf\""),
        "run.sh fails a script that printed FAIL and exited 0"
    );
}

/// T2-TS3: the webhook script puts "each event id counts once" to a checkout that EXISTS: for an
/// unknown one the first answer is a 404 that notes nothing, so the replay was the same 404 and a
/// webhook that applied every replay passed. (RED not run: the script needs the dev stack, RUN list.)
#[test]
fn t2_ts3_the_webhook_replay_is_put_to_a_known_checkout() {
    let text = read("local/security/token/r-token-01-webhook.sh");
    let at = text.find("each event id counts once").expect("the section");
    let section = &text[at..];
    assert!(
        section.contains("insert into checkouts"),
        "a checkout row is made"
    );
    assert!(
        section.contains("duplicate"),
        "the replay is answered as a duplicate"
    );
    assert!(
        section.contains("from payment_events where checkout_id"),
        "the effect is counted"
    );
    assert!(
        section.contains("from webhook_events where event_id"),
        "the id is counted"
    );
    assert!(
        !section.contains("ck_does_not_exist"),
        "no unknown checkout in the replay"
    );
}

/// T2-TS4: the privacy script shows the node shipped events after the probe before it reads them,
/// and a dump that cannot be read is a failure (not an empty string every "no match" passed on).
#[test]
fn t2_ts4_the_privacy_script_proves_the_events_path_was_exercised() {
    let text = read("local/security/privacy/r-privacy-01-nothing-of-the-customer.sh");
    assert!(
        text.contains("max(id)"),
        "node_events is compared by its newest id before and after the probe"
    );
    assert!(text.contains("expect_read_no_match \"no customer object key in node_events.message\""));
    assert!(
        text.contains("fail \"the control database did not answer"),
        "a dump that failed is a failure"
    );
    let dump = text
        .split("dump() {")
        .nth(1)
        .and_then(|d| d.split("\n}\n").next())
        .expect("the script has its dump function");
    assert!(
        !dump.contains("except"),
        "the dump no longer swallows its errors: {dump}"
    );
}

/// T2-TS5: r-s3-03 counts a refusal as a 4xx, never "not 200" (a 500 or a dead node is no refusal),
/// and shows that each drive reads its own object before and after.
#[test]
fn t2_ts5_the_scope_script_counts_only_a_4xx_as_a_refusal() {
    let text = read("local/security/s3/r-s3-03-scope.sh");
    assert!(
        !text.contains("[ \"$st\" != 200 ]") && !text.contains("[ \"$st\" != 500 ]"),
        "a status other than 200 or 500 is not a refusal"
    );
    assert!(text.contains("expect_code") && text.contains("4xx"));
    assert!(
        text.matches("reads its own object").count() >= 2,
        "the controls before the refusals"
    );
    assert!(text.contains("is unchanged"), "and after them");
}

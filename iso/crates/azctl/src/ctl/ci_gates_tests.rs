//! ARCH27 RF12, the CI half (K9-14, C34, n11): the workflows run every supply-chain gate and
//! excuse none, the Workers' deny.toml are iso's, cargo audit takes deny.toml's ignores, the
//! nightly's witness test is one that exists, and docs/COMMANDS.md is checked against the built
//! azctl.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn read(rel: &str) -> String {
    let p = repo().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The lines of `text` that run something (`run:` lines and the lines of a `run: |` block).
fn run_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut block: Option<usize> = None;
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        if let Some(b) = block {
            if line.trim().is_empty() || indent > b {
                out.push(line.trim().to_string());
                continue;
            }
            block = None;
        }
        let t = line.trim_start();
        let Some(cmd) = t.strip_prefix("run:").or_else(|| t.strip_prefix("- run:")) else {
            continue;
        };
        match cmd.trim() {
            "|" | ">" => block = Some(indent),
            one => out.push(one.to_string()),
        }
    }
    out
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
/// with the cooldown floor too, and no workflow excuses a gate's failure with `|| true`.
#[test]
fn k9_14_ci_runs_every_supply_chain_gate_and_excuses_none() {
    let iso = read(".github/workflows/iso.yml");
    let weekly = read(".github/workflows/iso-weekly.yml");
    let audit_job = iso
        .split("\n  audit:\n")
        .nth(1)
        .and_then(|j| j.split("\n  # ").next())
        .expect("iso.yml has its audit job");
    let runs = run_lines(audit_job);
    assert!(
        runs.iter()
            .any(|l| l == "AZ_SC_REQUIRE=1 scripts/supply-chain/run_all.sh"),
        "the audit job runs every gate with the tools required: {runs:?}"
    );
    assert!(
        runs.iter()
            .any(|l| l.contains("cargo install") && l.contains("cargo-vet")),
        "cargo-vet is installed: {runs:?}"
    );
    assert!(
        run_lines(&weekly)
            .iter()
            .any(|l| l.contains("AZ_SC_REQUIRE=1 scripts/supply-chain/run_all.sh --with-cooldown")),
        "the weekly run has the cooldown floor"
    );
    let gates = ["cargo deny", "cargo audit", "cargo vet", "run_all.sh"];
    let mut workflows = 0;
    for wf in std::fs::read_dir(repo().join(".github/workflows")).unwrap() {
        // a workflow the walk cannot read fails, it is never skipped
        let wf = wf.unwrap();
        let text = std::fs::read_to_string(wf.path())
            .unwrap_or_else(|e| panic!("{}: {e}", wf.path().display()));
        workflows += 1;
        for l in run_lines(&text) {
            if gates.iter().any(|g| l.contains(g)) {
                assert!(
                    !l.contains("|| true") && !l.contains("continue-on-error"),
                    "{}: a gate excused: {l}",
                    wf.path().display()
                );
            }
        }
    }
    assert!(workflows >= 5, "{workflows} workflows read");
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
    let nightly = read(".github/workflows/iso-nightly.yml");
    let runs = run_lines(&nightly);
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
    let iso = read(".github/workflows/iso.yml");
    let runs = run_lines(&iso);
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

/// The line reader of these tests: `run:` lines and `run: |` blocks, nothing else.
#[test]
fn run_lines_reads_one_liners_and_blocks() {
    let wf = "steps:\n  - name: a\n    run: echo one\n  - name: b\n    run: |\n      first\n      second\n  - name: c\n    with:\n      x: run: no\n";
    assert_eq!(run_lines(wf), vec!["echo one", "first", "second"]);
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
            .any(|l| l.starts_with("CHECKS=\"") || l.starts_with("APPS_CHECKS=\"")),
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
/// job checks their formatting.
#[test]
fn c29_the_workers_formatting_is_checked() {
    let iso = read(".github/workflows/iso.yml");
    let workers = iso
        .split("\n  workers:\n")
        .nth(1)
        .and_then(|j| j.split("\n  # ").next())
        .expect("iso.yml has its workers job");
    assert!(
        workers.contains("working-directory: iso/azworker/${{ matrix.worker }}"),
        "the job runs in each Worker"
    );
    assert!(
        run_lines(workers)
            .iter()
            .any(|l| l == "cargo fmt -- --check"),
        "{workers}"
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

/// Each `const ALL: [Type; N] = [...]` (or `static`) of `t`: its first token, its type and the
/// `Type::Variant` names it lists.
fn all_lists(t: &[azlin_proto::pins::source::Tok]) -> Vec<(usize, String, Vec<String>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 6 < t.len() {
        let head = (t[i].is_ident("const") || t[i].is_ident("static"))
            && t[i + 1].is_ident("ALL")
            && t[i + 2].is_punct(':')
            && t[i + 3].is_punct('[')
            && t[i + 5].is_punct(';');
        let Some(ty) = t[i + 4].ident().filter(|_| head) else {
            i += 1;
            continue;
        };
        let end = azlin_proto::pins::source::item_end(t, i);
        let body = &t[i..end];
        let listed = body
            .windows(4)
            .filter(|w| w[0].is_ident(ty) && w[1].is_punct(':') && w[2].is_punct(':'))
            .filter_map(|w| w[3].ident().map(str::to_string))
            .collect();
        out.push((i, ty.to_string(), listed));
        i = end;
    }
    out
}

/// The lines of `code` (a file's `gate::code`) where an `ALL` leaves out a variant of that file's
/// enum of its type: the scan's needle, read within one file.
fn all_gaps(code: &str) -> Vec<usize> {
    let (spanned, _) = azlin_proto::pins::source::lex_spans(code);
    let t: Vec<azlin_proto::pins::source::Tok> = spanned.iter().map(|(t, _)| t.clone()).collect();
    let enums = enum_variants(&t);
    all_lists(&t)
        .into_iter()
        .filter(|(_, ty, listed)| {
            enums.iter().any(|(n, v)| {
                n == ty
                    && !v.is_empty()
                    && !listed.is_empty()
                    && v.iter().any(|x| !listed.contains(x))
            })
        })
        .map(|(i, _, _)| code[..spanned[i].1.start].matches('\n').count() + 1)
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
    for (p, t) in &files {
        for (_, ty, listed) in all_lists(t) {
            // the enum of this file, else the one of that name anywhere
            let found = enums
                .iter()
                .filter(|(_, n, v)| *n == ty && !v.is_empty())
                .min_by_key(|(ep, _, _)| ep != p);
            let Some((_, _, variants)) = found else {
                continue;
            };
            if listed.is_empty() {
                continue;
            }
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
    // `[E<u8>; 2]` is no plain `[Type; N]`: only the second list is read
    assert_eq!(
        all_lists(&t)
            .into_iter()
            .map(|(_, ty, listed)| (ty, listed))
            .collect::<Vec<_>>(),
        vec![(
            "E".to_string(),
            vec!["A".to_string(), "C".into(), "D".into()]
        )]
    );
    // the needle names the line of the ALL that leaves a variant out, after a test module too
    let code = azlin_proto::pins::gate::code(
        "enum E { A, B }\n#[cfg(test)]\nmod t { const ALL: [E; 1] = [E::A]; }\nconst ALL: [E; 1] = [E::B];\n",
    );
    assert_eq!(all_gaps(&code), vec![4]);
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

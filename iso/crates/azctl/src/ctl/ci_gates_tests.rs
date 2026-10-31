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
    for wf in std::fs::read_dir(repo().join(".github/workflows"))
        .unwrap()
        .flatten()
    {
        let text = std::fs::read_to_string(wf.path()).unwrap();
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

// Headless, JSON-driven end-to-end test harness for `azul-layout`.
//
// THIN LOADER: this used to be a ~1000-line hand-written interpreter that
// re-implemented every op against `LayoutWindow`. It now deserializes each
// scenario into the debug server's OWN `E2eTest` schema and runs it through the
// REAL op-dispatch (`azul_layout::e2e::process_debug_event` + the scenario
// runner `resume_e2e_continuation`) via the headless driver
// `azul_layout::e2e::run_e2e_test`. No parallel interpreter, no HTTP.
//
// WHICH SCENARIOS. The canonical corpus is the repo-root `e2e/` directory —
// the exact same files `azul-doc e2e e2e` and CI's `e2e_headless` gate run.
// This test points AT that directory rather than at a private copy.
//
// It used to run an "adapted" copy of nine of those scenarios under
// `tests/e2e_fixtures/`. Those adaptations were made to work around a runner
// bug (efee23b4f: a `key_down`+`key_up` pair with no `wait` between them landed
// in ONE continuation slice, so only the key-RELEASED state survived), and they
// were strictly weaker than the originals AND blind to the very bug that was
// fixed: `tab-focus.json` inserted a `wait` between `key_down` and `key_up`, so
// reverting the runner fix left it GREEN while `e2e/op-tab-focus-next.json`
// correctly went red. The other eight had dropped `resize`,
// `reset_frame_counters`, `snapshot_frame`, `get_frame_report`,
// `capture_damage_png`, the `wait_frame`+`wait` pairs that separate an op from
// the assertion about its effect, and two trailing `assert_work_bounded`
// checks. They are gone; `e2e/` is the single source of truth.
//
// `tests/e2e_fixtures/` is KEPT for the four scenarios that exercise assertion
// ops the `e2e/` corpus has no scenario for — `assert_state_machines_idle`,
// `assert_manager_invariants`, `assert_composition` and `assert_damage_sound`.
// Add new scenarios to `e2e/`; only put one here if it covers an op `e2e/`
// genuinely does not.
//
// VERDICTS come from `azul_layout::e2e::render_report`, the same function the
// CLI and the CI gate use, so `expect: "fail"` is honoured identically
// everywhere: FAIL and XPASS are red, XFAIL is green. Comparing
// `result.status == "pass"` (what this file did before) turns a scenario
// legitimately marked as a known failure into a red test, and would report an
// XPASS as green — the two cases the marker exists to distinguish.
//
// Requires the `e2e-json` feature, which enables `e2e-server` (see the `[[test]]` entry in Cargo.toml).
// Fixtures are stripped from the published crate by `exclude = ["tests", …]` in
// `layout/Cargo.toml`; `e2e/` sits outside the crate directory entirely and is
// therefore not packaged either.

use std::path::{Path, PathBuf};

use azul_layout::e2e::{
    load_e2e_tests, render_report, run_e2e_test_with_settings, E2eTest, E2eTestResult,
    ProcessRssScenarioGate,
};

/// The workspace root — `layout/`'s parent.
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("layout/ always has a parent")
        .to_path_buf()
}

fn load_dir(dir: &Path) -> Vec<E2eTest> {
    let tests = load_e2e_tests(dir)
        .unwrap_or_else(|e| panic!("cannot load e2e scenarios from {}: {e}", dir.display()));
    assert!(
        !tests.is_empty(),
        "no *.json scenarios found under {} — an empty selection is a broken path, not a green run",
        dir.display()
    );
    tests
}

/// `<k>/<n>` with 1 <= k <= n: the slice `k` of `n` (see `AZ_E2E_SHARD` below).
fn parse_shard(value: &str) -> (usize, usize) {
    let parsed = value
        .split_once('/')
        .and_then(|(k, n)| Some((k.trim().parse::<usize>().ok()?, n.trim().parse::<usize>().ok()?)));
    match parsed {
        Some((k, n)) if n >= 1 && (1..=n).contains(&k) => (k, n),
        _ => panic!("AZ_E2E_SHARD={value:?} is not <k>/<n> with 1 <= k <= n"),
    }
}

#[test]
fn run_all_e2e_scenarios() {
    let root = repo_root();

    // Scenario files use REPO-ROOT-relative paths — `capture_damage_png` writes
    // `target/e2e/<name>.png` — exactly as the DLL host does when CI runs them
    // from the root. `cargo test` starts the binary in the PACKAGE directory
    // (`layout/`), which would silently write into `layout/target/` or fail with
    // ENOENT, so chdir first. Safe here: this is the only test in the binary.
    std::env::set_current_dir(&root)
        .unwrap_or_else(|e| panic!("cannot enter repo root {}: {e}", root.display()));

    let mut tests = load_dir(&root.join("e2e"));
    tests.extend(load_dir(&root.join("layout/tests/e2e_fixtures")));

    // `AZ_E2E_ONLY=<substring>` narrows the run to the scenarios whose name
    // contains it — for iterating on ONE scenario without paying for the
    // other ~60 every time. Unset (CI, `scripts/check.sh`) runs everything;
    // a filter that matches nothing is a typo, not a green run.
    if let Ok(only) = std::env::var("AZ_E2E_ONLY") {
        tests.retain(|t| t.name.contains(&only));
        assert!(
            !tests.is_empty(),
            "AZ_E2E_ONLY={only:?} matched no scenario — check the name"
        );
    }

    // `render_report` pairs a result to its `expect` marker BY NAME, so a
    // duplicate name would silently apply the wrong marker to one of them.
    let mut names: Vec<&str> = tests.iter().map(|t| t.name.as_str()).collect();
    names.sort_unstable();
    let dupes: Vec<&str> = names
        .windows(2)
        .filter(|w| w[0] == w[1])
        .map(|w| w[0])
        .collect();
    assert!(
        dupes.is_empty(),
        "duplicate e2e scenario name(s): {dupes:?}"
    );

    // Sort up front so BOTH the report order and the pairing in `render_report`
    // are independent of directory-iteration order.
    tests.sort_by(|a, b| a.name.cmp(&b.name));

    // `AZ_E2E_SHARD=<k>/<n>` runs one slice of the sorted list: scenario number i (from 0) belongs to slice
    // i % n + 1, so every slice holds every kind of scenario and the slices cost about the same. CI runs the
    // n slices in n jobs (rust.yml, test_lib_e2e); the gate job adds the summaries up and fails unless the
    // slices together are the whole list. Unset runs everything. A shard that holds no scenario is a typo.
    let total = tests.len();
    let shard = std::env::var("AZ_E2E_SHARD").ok().map(|value| parse_shard(&value));
    if let Some((k, n)) = shard {
        let mut index = 0usize;
        tests.retain(|_| {
            let keep = index % n == k - 1;
            index += 1;
            keep
        });
        assert!(!tests.is_empty(), "shard {k}/{n} holds no scenario of the {total}");
    }

    // Ordinary scenarios run on all cores, like the CLI runner runs them: each owns its `LayoutWindow`, its
    // `E2eSession` and, since the test clock became thread-scoped, its own clock. A scenario that measures
    // process RSS instead takes the exclusive side of the gate for its whole run: allocations made by a
    // concurrent scenario must not be charged to its budget. Indexed result slots keep the report sorted, and
    // a scenario that panics fails the test as it did when the run was serial.
    //
    // The switches of the process (AZ_E2E_RECORD, AZ_PATCH_VERIFY, the traces, ...) are read HERE,
    // once, by the harness - azul-layout reads no environment - and every scenario's window runs
    // under them.
    let settings = azul_layout::settings::LayoutSettings::from_lookup(&|name: &str| {
        std::env::var(name).ok()
    })
    .for_own_scenarios();
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, 16);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<E2eTestResult>>> =
        tests.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let gate = ProcessRssScenarioGate::default();
    std::thread::scope(|scope| {
        for n in 0..workers {
            std::thread::Builder::new()
                .name(format!("e2e-json-{n}"))
                // A debug build has big frames: the stack of a test thread (2 MiB) is not what a worker gets.
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, || loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(test) = tests.get(i) else {
                        break;
                    };
                    let result = gate.run(test, || run_e2e_test_with_settings(test, &settings));
                    if let Ok(mut slot) = slots[i].lock() {
                        *slot = Some(result);
                    }
                })
                .expect("a worker thread can be spawned");
        }
    });
    let results: Vec<E2eTestResult> = slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .ok()
                .flatten()
                .expect("every scenario of the list ran")
        })
        .collect();

    let (report, verdict) = render_report(&tests, &results);
    eprint!("{report}");

    // `AZ_E2E_SUMMARY_FILE=<path>`: one line with the tally of this run, for the job that adds the slices up. It is
    // written before the verdict is asserted, so a red slice leaves its numbers too.
    if let Ok(path) = std::env::var("AZ_E2E_SUMMARY_FILE") {
        let (k, n) = shard.unwrap_or((1, 1));
        let line = format!(
            "shard={k}/{n} total={total} ran={} passed={} failed={} xfailed={} xpassed={} skipped={} pending={}\n",
            tests.len(),
            verdict.passed,
            verdict.failed,
            verdict.xfail,
            verdict.xpass,
            verdict.skipped,
            verdict.pending,
        );
        if let Some(dir) = Path::new(&path).parent() {
            std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
        }
        std::fs::write(&path, line).unwrap_or_else(|e| panic!("cannot write {path}: {e}"));
    }

    assert!(
        !verdict.gate_failed(),
        "e2e gate is red: {} failed, {} unexpectedly passed ({} passed, {} xfailed)",
        verdict.failed,
        verdict.xpass,
        verdict.passed,
        verdict.xfail,
    );
}

use std::path::Path;

use super::*;
use crate::{
    apt,
    catalogue::Catalogue,
    check::{check, Report},
    workflow::{self, Options},
};

fn sample() -> Catalogue {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample");
    Catalogue::from_manifest(&std::fs::read_to_string(file).unwrap(), "tools.json").unwrap()
}

fn judged_with(text: &str, catalogue: &Catalogue) -> (Workflow, Report, Verdicts) {
    let workflow = workflow::read(text, "t.yml", &Options::default()).unwrap();
    let report = check(&workflow, catalogue, None);
    let verdicts = judge(&workflow, &report, &apt::Resolver::new(&apt::Table::builtin(), catalogue, None));
    (workflow, report, verdicts)
}

fn judged(text: &str) -> Verdicts {
    judged_with(text, &sample()).2
}

fn job<'a>(verdicts: &'a Verdicts, key: &str) -> &'a JobVerdict {
    verdicts.jobs.iter().find(|j| j.job == key).unwrap_or_else(|| panic!("no job {key}"))
}

#[test]
fn a_cell_of_a_matrix_is_judged_by_what_it_asks_itself() {
    let verdicts = judged("jobs:\n  all:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        ruby: ['4.0', '3.3', '2.7']\n    steps:\n      - uses: ruby/setup-ruby@v1\n        with:\n          ruby-version: ${{ matrix.ruby }}\n      - run: ls\n");
    let all = job(&verdicts, "all");
    // the job as a whole has both reasons
    assert_eq!((all.lane, all.blockers.len(), all.cells.len()), (Lane::Tool, 2, 3), "{all:?}");
    let of = |word: &str| all.of_cell(all.cells.keys().find(|id| id.contains(word)).unwrap());
    assert_eq!((of("4.0").lane, of("4.0").blockers.len()), (Lane::Wasm, 0));
    for word in ["3.3", "2.7"] {
        assert!(of(word).lane == Lane::Tool && matches!(of(word).blockers.as_slice(), [one] if one.why.contains(word)), "{all:?}");
    }
    // a reason that every cell has stands once, and holds for each
    let verdicts = judged("jobs:\n  all:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        ruby: ['4.0', '4']\n    steps:\n      - run: gh pr list\n");
    let all = job(&verdicts, "all");
    assert!(!all.blockers.is_empty() && all.blockers.iter().enumerate().all(|(at, one)| !all.blockers[..at].contains(one)), "{all:?}");
    assert!(all.cells.values().all(|cell| cell.lane == all.lane && cell.blockers == all.blockers), "{all:?}");
    // the id of a job without a matrix finds the job
    assert_eq!(all.of_cell("other"), all);
}

const MANY: &str = "jobs:
  ready:
    runs-on: ubuntu-22.04
    steps:
      - run: echo ok && ls
  native_apt:
    runs-on: ubuntu-22.04
    steps:
      - run: ls
      - run: sudo apt-get update
      - name: Install
        run: |
          sudo apt-get install -y \\
            libx11-dev libgtk-3-dev
  tool_apt:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get install -y curl jq fonts-noto-core mystery-package-9
  made_up:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get install -y $PACKAGES
  update_only:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get update
  mac:
    runs-on: macos-14
    steps:
      - run: codesign -s - x
  missing_program:
    runs-on: ubuntu-22.04
    steps:
      - run: gh pr list
      - uses: actions/setup-dotnet@v4
  unsure:
    runs-on: ubuntu-22.04
    steps:
      - run: $TOOL_NAME
  secret:
    runs-on: ubuntu-22.04
    steps:
      - run: echo done
      - run: echo ${{ secrets.DEPLOY_TOKEN }}
  context:
    runs-on: ubuntu-22.04
    steps:
      - run: echo $GITHUB_RUN_NUMBER
  network:
    runs-on: ubuntu-22.04
    steps:
      - run: curl https://example.test/file
";

#[test]
fn a_job_that_is_blocked_has_a_step_a_command_a_reason_and_a_fix_for_every_blocker() {
    let verdicts = judged(MANY);
    assert_eq!(unnamed(&verdicts), Vec::<String>::new());
    for job in &verdicts.jobs {
        if job.lane == Lane::Wasm {
            assert!(job.blockers.is_empty(), "{}: ready with a blocker", job.job);
            continue;
        }
        assert!(!job.blockers.is_empty(), "{}: {} and no blocker", job.job, job.lane.phrase());
        for blocker in &job.blockers {
            for (name, text) in [("what", &blocker.what), ("why", &blocker.why), ("fix", &blocker.fix)] {
                assert!(!text.trim().is_empty(), "{}: empty {name}: {blocker:?}", job.job);
                assert!(!text.contains("something else"), "{}: {name} is generic: {text}", job.job);
            }
            assert!(blocker.lane != Lane::Wasm, "{}: {blocker:?}", job.job);
        }
        // the text and the json carry the same blockers
        let text = verdicts.text("t.yml");
        for blocker in &job.blockers {
            assert!(text.contains(&blocker.what) && text.contains(&blocker.fix), "{text}");
        }
    }
}

#[test]
fn the_check_fails_a_blocked_job_with_a_blocker_that_has_no_reason() {
    let mut verdicts = judged(MANY);
    assert!(unnamed(&verdicts).is_empty());
    // a blocked job with no blocker, and a blocker with a missing reason, are both found
    let ready = verdicts.jobs.iter_mut().find(|j| j.job == "ready").unwrap();
    ready.lane = Lane::Native;
    assert_eq!(unnamed(&verdicts).len(), 1, "{:?}", unnamed(&verdicts));
    let mac = verdicts.jobs.iter_mut().find(|j| j.job == "mac").unwrap();
    mac.blockers[0].why = String::new();
    assert_eq!(unnamed(&verdicts).len(), 2, "{:?}", unnamed(&verdicts));
    verdicts.jobs.iter_mut().find(|j| j.job == "ready").unwrap().lane = Lane::Wasm;
    verdicts.jobs.iter_mut().find(|j| j.job == "mac").unwrap().blockers[0].why = "something else blocks it too".to_string();
    assert_eq!(unnamed(&verdicts).len(), 1);
}

#[test]
fn each_job_has_one_verdict_by_what_blocks_it() {
    let verdicts = judged(MANY);
    let lane = |key: &str| (job(&verdicts, key).lane, job(&verdicts, key).blockers.clone());
    for (key, want) in [
        ("ready", Lane::Wasm),
        ("native_apt", Lane::Native),
        ("tool_apt", Lane::Native),
        ("made_up", Lane::Tool),
        ("update_only", Lane::Tool),
        ("mac", Lane::Native),
        // the store lacks gh (a tool blocker) and gh needs the network (a native blocker): the worse lane, both named
        ("missing_program", Lane::Native),
        ("unsure", Lane::Tool),
        ("secret", Lane::GitHubOnly),
        ("context", Lane::GitHubOnly),
        ("network", Lane::Native),
    ] {
        let (got, blockers) = lane(key);
        assert_eq!(got, want, "{key}: {blockers:#?}");
    }
    assert_eq!(verdicts.count(Lane::Wasm), 1);
    assert_eq!(Lane::Wasm.phrase(), "ready for the WASM lane");
    assert_eq!(Lane::Tool.phrase(), "needs a store tool");
    assert_eq!(Lane::Native.phrase(), "needs a native node");
    assert_eq!(Lane::GitHubOnly.phrase(), "GitHub-only");
}

#[test]
fn an_apt_step_names_its_line_and_what_replaces_it() {
    let verdicts = judged(MANY);
    // the native packages: the step, the exact (joined) command, and the list the node needs once
    let native = job(&verdicts, "native_apt");
    assert_eq!(native.blockers.len(), 2, "{:?}", native.blockers);
    let install = native.blockers.iter().find(|b| b.step == Some(2) && b.lane == Lane::Native).unwrap();
    assert_eq!(install.what, "sudo apt-get install -y libx11-dev libgtk-3-dev");
    assert!(install.why.starts_with("libgtk-3-dev, libx11-dev: it brings files"), "{}", install.why);
    assert_eq!(install.fix, "run the job on a native node that has libgtk-3-dev, libx11-dev");
    assert_eq!(verdicts.native_packages.iter().cloned().collect::<Vec<_>>(), ["fonts-noto-core", "libgtk-3-dev", "libx11-dev"]);
    // `apt-get update` alone
    let update = native.blockers.iter().find(|b| b.lane == Lane::Tool).unwrap();
    assert_eq!((update.step, update.what.as_str()), (Some(1), "sudo apt-get update"));
    // what the job gets, what it does not get and what nobody knows each have a line of their own, with the fix
    let tool = job(&verdicts, "tool_apt");
    assert_eq!(tool.blockers.len(), 3, "{:?}", tool.blockers);
    let of = |part: &str| tool.blockers.iter().find(|b| b.why.contains(part)).unwrap_or_else(|| panic!("{part}: {:?}", tool.blockers));
    let got = of("a job in WASM has no apt-get yet");
    assert_eq!(got.cause, Cause::Packages(vec!["curl".to_string(), "jq".to_string()]));
    assert!(got.why.contains("curl: from the tool store: curl") && got.fix.contains("the job has what they bring without it"), "{got:?}");
    assert_eq!((of("fonts-noto-core").lane, of("mystery-package-9").lane), (Lane::Native, Lane::Tool));
    assert!(of("mystery-package-9").fix.contains("apt-packages.toml"));
    assert!(job(&verdicts, "made_up").blockers[0].fix.contains("write the package names in the step"));
    // the node list is printed once, with the command
    let text = verdicts.text("t.yml");
    assert_eq!(text.matches("apt-get install -y fonts-noto-core libgtk-3-dev libx11-dev").count(), 1, "{text}");
}

#[test]
fn a_package_blocks_the_cells_that_install_it() {
    let verdicts = judged("jobs:\n  all:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        package: [xvfb, zzz-program]\n    steps:\n      - run: sudo apt-get install -y ${{ matrix.package }}\n");
    let all = job(&verdicts, "all");
    let causes = |of: &JobVerdict| of.blockers.iter().map(|b| (b.lane, b.cause.clone())).collect::<Vec<_>>();
    let named = |name: &str| Cause::Packages(vec![name.to_string()]);
    assert_eq!(causes(all), [(Lane::Native, named("xvfb")), (Lane::Tool, named("zzz-program"))]);
    let each: Vec<_> = all.cells.values().map(causes).collect();
    assert_eq!(each.len(), 2);
    assert!(each.contains(&vec![(Lane::Native, named("xvfb"))]) && each.contains(&vec![(Lane::Tool, named("zzz-program"))]), "{each:?}");
}

#[test]
fn an_action_a_secret_and_a_context_are_named_as_written() {
    let verdicts = judged(MANY);
    let missing = job(&verdicts, "missing_program");
    assert!(missing.blockers.iter().any(|b| b.what == "gh pr list" && b.step == Some(0)), "{:?}", missing.blockers);
    assert!(missing.blockers.iter().any(|b| b.what == "gh pr list" && b.lane == Lane::Tool && b.fix.contains("add a WASM build of `gh`")), "{:?}", missing.blockers);
    assert!(missing.blockers.iter().any(|b| b.what == "uses: actions/setup-dotnet@v4" && b.step == Some(1) && b.why.contains(".NET")), "{:?}", missing.blockers);
    let secret = &job(&verdicts, "secret").blockers[0];
    assert_eq!((secret.step, secret.what.as_str()), (Some(1), "echo ${{ secrets.DEPLOY_TOKEN }}"));
    assert!(secret.why.contains("DEPLOY_TOKEN") && secret.fix.contains("--secret DEPLOY_TOKEN"), "{secret:?}");
    let context = &job(&verdicts, "context").blockers[0];
    assert!(context.what.contains("GITHUB_RUN_NUMBER") && context.why.contains("GITHUB_RUN_NUMBER"), "{context:?}");
    let mac = &job(&verdicts, "mac").blockers.iter().find(|b| b.what.contains("codesign")).unwrap().clone();
    assert!(mac.why.contains("reason: os-sdk") || mac.why.contains("Mac"), "{mac:?}");
}

#[test]
fn the_text_and_the_json_say_the_same() {
    let verdicts = judged(MANY);
    let json = verdicts.json();
    assert_eq!(json["jobs"].as_array().unwrap().len(), verdicts.jobs.len());
    assert_eq!(json["totals"]["wasm"], 1);
    let mac = json["jobs"].as_array().unwrap().iter().find(|j| j["job"] == "mac").unwrap();
    assert_eq!(mac["verdict"], "native");
    assert_eq!(mac["says"], "needs a native node");
    let codesign = mac["blockers"].as_array().unwrap().iter().find(|b| b["what"].as_str().unwrap().contains("codesign")).unwrap();
    assert_eq!(codesign["step"], 1);
    let text = verdicts.text("t.yml: header");
    assert!(text.starts_with("t.yml: header\n1 ready for the WASM lane, "), "{text}");
    assert!(text.contains("\n  ready\n"), "{text}");
    assert!(!text.contains("something else"), "{text}");
}

/// Every workflow of the repository, and every one of the regress cases, gets a reason for each blocker.
#[test]
fn every_workflow_of_the_repository_has_a_reason_for_each_blocked_job() {
    let catalogue = sample();
    let mut files = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    files.extend(workflow::find(&root));
    for case in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("regress/cases")).unwrap().flatten() {
        let flow = case.path().join("flow.yml");
        if flow.is_file() {
            files.push(flow);
        }
    }
    assert!(files.len() > 3, "{files:?}");
    for file in files {
        let options = workflow::options_with(&file, None);
        let Ok(workflow) = workflow::read_file(&file, &options) else { continue };
        let report = check(&workflow, &catalogue, options.root.as_deref());
        let verdicts = judge(&workflow, &report, &apt::Resolver::new(&apt::Table::builtin(), &catalogue, None));
        assert_eq!(unnamed(&verdicts), Vec::<String>::new(), "{}", file.display());
        // a job the reading found missing, native or unsure is never "ready"
        for (key, verdict) in &report.jobs {
            if *verdict >= Verdict::Unsure {
                assert_ne!(job(&verdicts, key).lane, Lane::Wasm, "{}: {key}", file.display());
            }
        }
    }
}

#[test]
fn a_linux_step_needs_a_native_node_and_the_fix_is_the_line_that_lists_its_program() {
    let verdicts = judged("jobs:\n  vm:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: '@linux qemu-system-x86_64 -m 64'\n");
    let vm = job(&verdicts, "vm");
    let blocker = vm.blockers.iter().find(|b| b.lane == Lane::Native).unwrap_or_else(|| panic!("{:?}", vm.blockers));
    assert!(blocker.what.contains("@linux qemu-system-x86_64"), "{blocker:?}");
    assert!(blocker.why.contains("[reason: kernel]") && blocker.why.contains("azci native allow linux qemu-system-x86_64"), "{blocker:?}");
    assert!(blocker.fix.ends_with("azci native allow linux qemu-system-x86_64"), "{}", blocker.fix);
    assert_eq!(Lane::Native.phrase(), "needs a native node");
}

#[test]
fn a_linux_step_that_starts_an_iso_names_the_device_next_to_the_list() {
    let verdicts = judged("jobs:\n  vm:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: '@linux --timeout 600 qemu-system-x86_64 -cdrom azci.iso -boot d'\n");
    let vm = job(&verdicts, "vm");
    let blocker = vm.blockers.iter().find(|b| b.lane == Lane::Native).unwrap_or_else(|| panic!("{:?}", vm.blockers));
    assert!(blocker.why.contains("needs /dev/kvm") && blocker.why.contains("[reason: kernel]"), "{blocker:?}");
    assert!(blocker.fix.starts_with("a Linux node with /dev/kvm (azci kvm test) runs it"), "{}", blocker.fix);
    assert!(blocker.fix.ends_with("azci native allow linux qemu-system-x86_64"), "{}", blocker.fix);
}

#[test]
fn a_command_whose_host_is_not_said_is_not_told_that_there_is_no_network() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ssh deploy@$HOST true\n";
    let why = |reach: crate::door_reach::Reach| {
        let workflow = workflow::read(text, "t.yml", &Options::default()).unwrap();
        let report = crate::check::check_reaching(&workflow, &sample(), None, reach);
        let verdicts = judge(&workflow, &report, &apt::Resolver::new(&apt::Table::builtin(), &sample(), None));
        verdicts.jobs[0].blockers.iter().map(|one| one.why.clone()).collect::<Vec<_>>().join("; ")
    };
    let with = why(crate::door_reach::Reach::new(crate::azci_json::Rules::default()));
    assert!(with.contains("is not known before it runs") && !with.contains("no network"), "{with}");
    let without = why(crate::door_reach::Reach::none());
    assert!(without.contains("the engine of this machine gives a job no network"), "{without}");
}

#[test]
fn a_program_of_an_earlier_job_is_named_with_the_job_that_makes_it() {
    let text = |needs: &str| format!("jobs:
  build:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/upload-artifact@v4
        with:
          name: doc-bin-${{{{ runner.os }}}}
          path: |
            target/release/doc-tool
            target/release/doc-tool.exe
  use:
    runs-on: ubuntu-22.04
{needs}    steps:
      - uses: actions/download-artifact@v4
        with:
          name: doc-bin-${{{{ runner.os }}}}
          path: .bin
      - run: doc-tool check
      - run: other-tool check
");
    let of = |needs: &str| job(&judged(&text(needs)), "use").blockers.iter().map(|one| (one.cause.clone(), one.lane, one.why.clone())).collect::<Vec<_>>();
    let found = of("    needs: build\n");
    let from = Cause::FromJob { program: "doc-tool".to_string(), maker: "build".to_string() };
    assert!(found.iter().any(|(cause, lane, why)| *cause == from && *lane == Lane::Native && why.contains("the job build builds it")), "{found:?}");
    // a program that is in no artifact, and one of a job that this one does not wait for, have no maker
    assert!(found.iter().any(|(cause, ..)| *cause == Cause::NoTool("other-tool".to_string())), "{found:?}");
    assert!(of("").iter().any(|(cause, ..)| *cause == Cause::NoTool("doc-tool".to_string())));
}

#[test]
fn a_check_of_linux_code_goes_to_a_native_node_and_a_test_says_what_it_ran_as() {
    let text = "jobs:
  check:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo clippy --all-targets
  wasm:
    runs-on: ubuntu-22.04
    env:
      CARGO_BUILD_TARGET: wasm32-wasip1
    steps:
      - run: cargo check
  test:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo test
";
    let verdicts = judged(text);
    let linux = "x86_64-unknown-linux-gnu".to_string();
    let check = job(&verdicts, "check");
    assert!(check.lane == Lane::Native && check.blockers.iter().any(|one| one.cause == Cause::Target(linux.clone())), "{check:?}");
    assert_eq!(job(&verdicts, "wasm").targets, [Checked::AsAsked("wasm32-wasip1".to_string())]);
    assert!(job(&verdicts, "wasm").blockers.iter().all(|one| !matches!(one.cause, Cause::Target(_))));
    assert_eq!(job(&verdicts, "test").targets, [Checked::Instead { asked: linux, got: "wasm32-wasip1" }]);
    let jobs = &verdicts.json()["jobs"];
    let row = jobs.as_array().unwrap().iter().find(|row| row["job"] == "test").unwrap();
    assert_eq!(row["rust_targets"], serde_json::json!([{"asked": "x86_64-unknown-linux-gnu", "checked": "wasm32-wasip1"}]));
}

#[test]
fn a_cargo_command_whose_lock_file_names_a_git_repository_goes_to_a_native_node() {
    let root = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-verdict-git-{}", std::process::id())));
    std::fs::create_dir_all(root.join("alone")).unwrap();
    let package = |source: &str| format!("version = 4\n[[package]]\nname = \"sheets\"\nversion = \"0.1.0\"\nsource = \"{source}\"\n");
    std::fs::write(root.join("Cargo.lock"), package("git+https://example.org/team/office?rev=0a1b#0a1b2c3d")).unwrap();
    std::fs::write(root.join("alone/Cargo.lock"), package("registry+https://github.com/rust-lang/crates.io-index")).unwrap();
    let step = |name: &str, run: &str| format!("  {name}:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: {run}\n");
    std::fs::create_dir_all(root.join("broken")).unwrap();
    std::fs::write(root.join("broken/Cargo.lock"), "not a lock file [").unwrap();
    let steps = [step("whole", "cargo test -p own"), step("alone", "cd alone && cargo test"), step("style", "cargo fmt --check"), step("broken", "cd broken && cargo test")];
    let text = format!("jobs:\n{}", steps.concat());
    let options = Options { root: Some(root.to_path_buf()), ..Options::default() };
    let workflow = workflow::read(&text, "t.yml", &options).unwrap();
    let catalogue = sample();
    let report = check(&workflow, &catalogue, Some(&root));
    let verdicts = judge(&workflow, &report, &apt::Resolver::new(&apt::Table::builtin(), &catalogue, None));
    let of_git = Cause::GitPackage { package: "sheets".to_string(), repository: "https://example.org/team/office".to_string() };
    let named = |key: &str| job(&verdicts, key).blockers.iter().any(|one| one.cause == of_git && one.lane == Lane::Native);
    assert_eq!((named("whole"), named("alone"), named("style")), (true, false, false), "{:?}", report.findings);
    // a lock file that cannot be read is no lock file without git
    let unsure: Vec<(&str, crate::check::Verdict)> = report.findings.iter().filter(|one| one.note.contains("broken/Cargo.lock: it cannot be read")).map(|one| (one.job.as_str(), one.verdict)).collect();
    assert_eq!(unsure, [("broken", crate::check::Verdict::Unsure)], "{:?}", report.findings);
}

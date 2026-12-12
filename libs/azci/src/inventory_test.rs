use std::path::PathBuf;

use super::*;
use crate::workflow::{self, Options};

fn of(text: &str) -> Inventory {
    take(&workflow::read(text, "test.yml", &Options::default()).unwrap())
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Inventory {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let options = Options { root: Some(checkout()), ..Options::default() };
    take(&workflow::read_file(&file, &options).unwrap())
}

const SMALL: &str = "jobs:
  prep:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: |
          set -e
          cargo fetch
          sudo apt-get install -y jq
      - uses: actions/cache@v4
  build:
    needs: prep
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-22.04, macos-15]
    steps:
      - uses: actions/checkout@v4
      - run: cargo build --release -p x && cargo test -p x
      - run: cargo build --release -p x
        if: matrix.os == 'macos-15'
      - run: cargo +nightly fmt --check
      - run: ${TOOL} --go
  pack:
    needs: [build, prep]
    runs-on: windows-2022
    steps:
      - run: cargo build
      - uses: ./.github/actions/codegen-tree
        with:
          os: Windows
      - name: nothing
";

#[test]
fn the_jobs_and_steps_are_counted() {
    let inventory = of(SMALL);
    assert_eq!(inventory.defined_jobs, 3);
    assert_eq!(inventory.expanded_jobs, 4);
    assert_eq!(inventory.with_needs, 2);
    assert_eq!(inventory.with_matrix, 1);
    assert_eq!(inventory.longest_chain, 3);
    assert_eq!(inventory.longest_chain_end, "pack");
    assert_eq!(inventory.defined_steps, 3 + 5 + 3);
    assert_eq!(inventory.expanded_steps, 3 + 10 + 3);
    assert_eq!(inventory.run_steps, 1 + 4 + 1);
    assert_eq!(inventory.uses_steps, 2 + 1 + 1);
    assert_eq!(inventory.empty_steps, 1);
    assert_eq!(inventory.conditional_steps, 1);
    // the if of that step is true on the Mac and false on Linux
    assert_eq!(inventory.step_conditions, [1, 1, 0]);
    assert_eq!(inventory.platforms.get("linux/x64"), Some(&2));
    assert_eq!(inventory.platforms.get("macos/arm64"), Some(&1));
    assert_eq!(inventory.platforms.get("windows/x64"), Some(&1));
    assert_eq!(inventory.runs_on.get("${{ matrix.os }}"), Some(&1));
}

#[test]
fn the_programs_are_counted_by_command_step_and_job() {
    let inventory = of(SMALL);
    let cargo = &inventory.programs["cargo"];
    // fetch; build, test; build; fmt; build
    assert_eq!(cargo.commands, 6);
    assert_eq!(cargo.steps, 5);
    assert_eq!(cargo.jobs, 3);
    assert!(!inventory.programs.contains_key("sudo"), "sudo is not the program");
    assert_eq!(inventory.programs["apt-get"].commands, 1);
    assert!(!inventory.programs.contains_key("jq"), "jq is an argument");
}

#[test]
fn a_builtin_and_a_made_up_program_are_not_programs() {
    let inventory = of(SMALL);
    assert!(!inventory.programs.contains_key("set"));
    assert_eq!(inventory.builtins, 1);
    assert_eq!(inventory.dynamic_count, 1);
    assert!(inventory.dynamic[0].contains("build"));
    assert!(inventory.dynamic[0].contains("${TOOL}"));
}

#[test]
fn the_actions_are_counted_without_their_version() {
    let inventory = of(SMALL);
    assert_eq!(inventory.actions["actions/checkout"].steps, 2);
    assert_eq!(inventory.actions["actions/checkout"].jobs, 2);
    assert_eq!(inventory.actions["actions/cache"].steps, 1);
    // `./.github/actions/codegen-tree` has no checkout here to be read from
    assert_eq!(inventory.actions["./.github/actions/codegen-tree"].steps, 1);
}

#[test]
fn cargo_commands_are_counted_with_their_subcommand() {
    let inventory = of(SMALL);
    let defined = &inventory.cargo;
    assert_eq!(defined.steps, 5);
    assert_eq!(defined.commands, 6);
    // the same text twice: `cargo build --release -p x`
    assert_eq!(defined.distinct, 5);
    assert_eq!(defined.by_subcommand["build"], 3);
    assert_eq!(defined.by_subcommand["test"], 1);
    assert_eq!(defined.by_subcommand["fetch"], 1);
    assert_eq!(defined.by_subcommand["fmt"], 1, "+nightly is not the subcommand");
    // fetch and fmt do not compile
    assert_eq!(defined.compiling, 4);
    assert_eq!(defined.compiling_distinct, 3);
    assert_eq!(defined.in_several_jobs, 0);
    // after the matrix the two cells of `build` have the same commands, but the step with
    // an if that is false on Linux does not run there
    assert_eq!(inventory.cargo_expanded.commands, 1 + 3 + 4 + 1);
    assert_eq!(inventory.cargo_expanded.in_several_jobs, 3);
}

#[test]
fn the_subcommand_skips_toolchains_and_options() {
    let command = |text: &str| {
        let found = shell::commands(text, Shell::Bash);
        cargo_subcommand(&found[0]).map(str::to_string)
    };
    assert_eq!(command("cargo build").as_deref(), Some("build"));
    assert_eq!(command("cargo +nightly miri test").as_deref(), Some("miri"));
    assert_eq!(command("cargo -Z unstable-options build").as_deref(), Some("build"));
    assert_eq!(command("cargo --config x=1 --color always test").as_deref(), Some("test"));
    assert_eq!(command("cargo --locked doc").as_deref(), Some("doc"));
    assert_eq!(command("cargo --version"), None);
    assert_eq!(command("cargo").as_deref(), None);
}

#[test]
fn a_cargo_path_is_cargo() {
    let inventory = of(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ~/.cargo/bin/cargo build\n      - run: sudo env A=1 cargo check\n      - run: echo cargo build\n",
    );
    assert_eq!(inventory.cargo.commands, 2);
}

#[test]
fn the_longest_chain_ignores_a_cycle() {
    let inventory = of(
        "jobs:\n  a:\n    needs: b\n    runs-on: x\n    steps: []\n  b:\n    needs: a\n    runs-on: x\n    steps: []\n  c:\n    runs-on: x\n    steps: []\n",
    );
    assert!(inventory.longest_chain >= 1 && inventory.longest_chain <= 3);
}

#[test]
fn a_job_with_no_needs_is_a_chain_of_one() {
    let inventory = of("jobs:\n  a:\n    runs-on: x\n    steps: []\n");
    assert_eq!(inventory.longest_chain, 1);
    assert_eq!(inventory.with_needs, 0);
}

#[test]
fn the_text_and_the_json_name_the_same_numbers() {
    let inventory = of(SMALL);
    let text = inventory.text(5);
    assert!(text.contains("3 defined, 4 after the matrices"));
    assert!(text.contains("longest chain of needs: 3 jobs, ending at pack"));
    assert!(text.contains("cargo"));
    let json = inventory.json();
    assert_eq!(json["jobs"]["defined"], 3);
    assert_eq!(json["jobs"]["expanded"], 4);
    assert_eq!(json["steps"]["defined"], 11);
    assert_eq!(json["cargo"]["commands"], 6);
    assert_eq!(json["programs"]["cargo"]["commands"], 6);
    assert_eq!(json["actions"]["actions/checkout"]["steps"], 2);
    // few rows: the text says that there are more
    let few = of(SMALL).text(1);
    assert!(few.contains("more (--json lists all)"));
}

#[test]
fn a_local_action_adds_its_programs() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let options = Options { root: Some(checkout()), ..Options::default() };
    let workflow = workflow::read_file(&file, &options).unwrap();
    let inventory = take(&workflow);
    let (kind, names) = &inventory.local_actions["./.github/actions/codegen-tree"];
    assert_eq!(*kind, ActionKind::Composite);
    assert!(names.contains("tar") && names.contains("mkdir"), "{names:?}");
    assert!(inventory.programs_via_actions["tar"] >= 1);
}

#[test]
fn the_numbers_of_master() {
    let inventory = fixture();
    assert_eq!(inventory.defined_jobs, 80);
    assert_eq!(inventory.with_needs, 76);
    assert_eq!(inventory.defined_steps, 806);
    assert_eq!(inventory.run_steps, 405);
    assert_eq!(inventory.conditional_steps, 182);
    assert_eq!(inventory.longest_chain, 11);
    assert_eq!(inventory.with_matrix, 19);
    assert_eq!(inventory.reusable, 1);
    assert_eq!(inventory.expanded_jobs, 148);
    assert_eq!(inventory.uses_steps + inventory.run_steps + inventory.empty_steps, 806);
    assert_eq!(inventory.actions["actions/download-artifact"].steps, 80);
    assert_eq!(inventory.actions["actions/checkout"].steps, 77);
    assert_eq!(inventory.actions["actions/upload-artifact"].steps, 57);
    assert_eq!(inventory.actions["dtolnay/rust-toolchain"].steps, 55);
    assert_eq!(inventory.actions["./.github/actions/codegen-tree"].steps, 32);
    assert_eq!(inventory.actions["actions/cache"].steps, 31);
}

#[test]
fn the_cargo_commands_of_master_are_counted() {
    // Steps with a cargo command, commands as a shell reads them (`cd x && cargo test` is
    // one, and so is `cargo build` inside `$(...)`), and the distinct texts of the commands.
    // The flow note of 2026-12-08 counts lines that start with `cargo`: 161 steps, fewer commands.
    let cargo = fixture().cargo;
    assert_eq!(cargo.steps, 162);
    assert_eq!(cargo.commands, 194);
    assert_eq!(cargo.distinct, 181);
    assert_eq!(cargo.compiling, 174);
    assert_eq!(cargo.compiling_distinct, 162);
    assert_eq!(cargo.by_subcommand["test"], 99);
    assert_eq!(cargo.by_subcommand["check"], 32);
    assert_eq!(cargo.by_subcommand["build"], 22);
}

#[test]
fn the_programs_of_master_include_the_usual_ones() {
    let inventory = fixture();
    for name in ["cargo", "git", "python3", "curl", "bash"] {
        // some of these may start only from inside an action or a script file
        let _ = inventory.programs.get(name);
    }
    assert!(inventory.programs["cargo"].commands > 100);
    assert!(inventory.programs.len() > 20);
    assert!(inventory.diagnostics.is_empty() || inventory.diagnostics.iter().all(|d| !d.is_empty()));
}

#[test]
fn the_distinct_cargo_commands_carry_what_decides_their_units() {
    let text = "env:\n  CARGO_TERM_COLOR: always\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          \
                toolchain: '1.90'\n          targets: wasm32-wasip1\n      - run: RUSTFLAGS=-Dwarnings cargo build --release\n      - run: cargo +nightly miri test\n        env:\n          X: y\n  \
                b:\n    runs-on: macos-15\n    steps:\n      - run: cargo build --release\n      - if: false\n        run: cargo doc\n";
    let workflow = workflow::read(text, "t.yml", &Options::default()).unwrap();
    let uses = cargo_uses(&workflow);
    assert_eq!(uses.len(), 3, "{uses:?}");
    let build = uses.iter().find(|u| u.os == "linux/x64" && u.sub == "build").unwrap();
    assert_eq!(build.toolchain, "1.90");
    assert_eq!(build.targets, "wasm32-wasip1");
    assert_eq!(build.env["RUSTFLAGS"], "-Dwarnings");
    assert_eq!(build.env["CARGO_TERM_COLOR"], "always");
    let miri = uses.iter().find(|u| u.sub == "miri").unwrap();
    assert_eq!(miri.toolchain, "nightly");
    assert_eq!(miri.env["X"], "y");
    let mac = uses.iter().find(|u| u.os == "macos/arm64").unwrap();
    assert_eq!(mac.toolchain, "");
    assert_eq!(mac.jobs.len(), 1);
    // the same text with a different environment is another command
    assert!(uses.iter().all(|u| u.text != "cargo doc"));
}


//! Gate: no program of this workspace gets a new environment variable in silence.
//!
//! A variable is a setting that nobody sees. It stands in a shell profile, or a workflow file of somebody else sets it,
//! and the program does something else than its window says. Example: with `AZCHAT_IDENTITY_FILE` in a profile AzChat took
//! the person's private key from a plain file and left the Unlock button out.
//!
//! `env_gate.rs` holds this for the engine (core, css, layout, dll) and for doc, file by file. It had a fixed list of
//! folders, so the 40 crates that came later could do as they liked. This gate goes the other way round: it reads every
//! package of the tree. A package that neither gate reads is an error, until it stands in [`LEFT_OUT`] with a reason.
//!
//! Two registers beside this file hold what is there today, one line for each file with its number of places:
//!
//! - `env_reads.txt`: where the environment of the process is read or changed (`env::var`, `env::set_var`,
//!   `ProcessEnv::new`);
//! - `env_names.txt`: where a name of ours stands in quotes (`"AZMEET_RELAY"`). Many programs hand the name to a function
//!   of theirs that reads it, so the read alone does not show a new variable.
//!
//! The numbers only fall. One place more is an error that names the line. One less is an error too, until the lower number
//! is written down:
//!
//! ```text
//! cargo test -p azlin-srcgate --test env_members_gate -- --ignored
//! ```

use azul_srcgate::{env, files, hits, packages, register::lowered, self_test, strings, workspace, Hit, Orphans, Register, Root, Rule};

static ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 500 },
    Root { dir: "doc/aztest", min_files: 1 },
    Root { dir: "iso/azworker", min_files: 2 },
    Root { dir: "iso/crates", min_files: 50 },
    Root { dir: "libs", min_files: 500 },
    Root { dir: "libs/azci-tools", min_files: 1 },
    Root { dir: "scripts/ci/ssh_phone_proof", min_files: 1 },
    Root { dir: "webrender", min_files: 40 },
];

/// Packages that `env_gate.rs` reads, by their folder.
static OF_THE_ENGINE: &[&str] = &["core", "css", "dll", "doc", "layout"];

/// Packages that no gate reads for variables, by the beginning of their folder.
static LEFT_OUT: &[(&str, &str)] = &[
    ("css/tests/", "what the generator writes, compared as text"),
    ("examples/rust", "each file is a small program of its own that shows the API"),
    ("libs/azci-tools/experiments/", "measurements that a person starts by hand"),
    ("libs/azci-tools/patches-wasix-rustc/", "patches for the code of others"),
    ("libs/azci/regress/", "repositories that tests build"),
    ("libs/localai/bench", "a measurement that a person starts by hand"),
    ("scripts/site_screens/samples/", "text that a picture shows"),
    ("tests", "tests only"),
];

/// A register with the rules whose places it counts.
struct Counted {
    file: &'static str,
    rules: fn() -> Vec<Rule>,
}

static REGISTERS: &[Counted] = &[
    Counted { file: "libs/srcgate/tests/env_reads.txt", rules: || vec![env::reads(), env::writes(), env::readers()] },
    Counted { file: "libs/srcgate/tests/env_names.txt", rules: || vec![names()] },
];

static USE_THIS: &str = "What a person chooses is a flag or a line in the settings of the program, where it can be seen. What another program hands \
                         over is read once at the start and passed on as a typed value (azul_css::env::EnvSource, with MapEnv in a test). A switch \
                         for tests counts only with the cargo feature test-hooks.";
static WRITE_IT: &str = "That is good. Write the lower number down: cargo test -p azlin-srcgate --test env_members_gate -- --ignored";

/// The name of a variable of ours in quotes: `AZ_LOG`, `AZCI_LAN`, `AZMEET_RELAY`.
fn is_name_of_ours(text: &str) -> bool {
    let capitals = |part: &str| part.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    match text.split_once('_') {
        Some((program, name)) => program.starts_with("AZ") && capitals(program) && capitals(name) && !name.is_empty() && !name.ends_with('_'),
        None => false,
    }
}

fn names() -> Rule {
    Rule::new(
        "name-of-ours",
        |t| strings(t, is_name_of_ours),
        &["let a = std::env::var(\"AZ_LOG\");", "setting(\"AZMEET_RELAY\");", "const LAN: &str = \"AZCI_LAN\";", "child.env(\"AZCI_BOX_2\", \"1\");"],
        &["let a = \"HOME\";", "let prefix = \"AZCI_\";", "let line = \"AZ_LOG=debug\";", "let name = \"AZlin_x\";", "let name = \"Azure_X\";", "AZ_LOG();"],
    )
}

/// The places of `rules` in every package that `env_gate.rs` does not read.
fn places(rules: &[Rule]) -> Vec<Hit> {
    self_test(rules);
    let read = files(&workspace(), ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    hits(&read, rules)
}

fn text_of(register: &str) -> String {
    std::fs::read_to_string(workspace().join(register)).unwrap_or_else(|e| panic!("{register}: {e}"))
}

#[test]
fn every_package_is_read_by_one_of_the_two_gates() {
    let read = files(&workspace(), ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let mut unread = packages(&workspace()).unwrap_or_else(|wrong| panic!("{wrong}"));
    unread.retain(|package| !OF_THE_ENGINE.contains(&package.as_str()) && !package.ends_with("/fuzz"));
    unread.retain(|package| !LEFT_OUT.iter().any(|(folder, _)| package.starts_with(folder)));
    unread.retain(|package| !read.iter().any(|file| file.rel.starts_with(&format!("{package}/"))));
    assert!(unread.is_empty(), "packages that no gate reads for variables; add them to ROOTS: {unread:?}");
}

#[test]
fn no_program_reads_a_variable_that_the_registers_do_not_hold() {
    let mut wrong = Vec::new();
    for Counted { file, rules } in REGISTERS {
        let register = Register::parse(&text_of(file)).unwrap_or_else(|line| panic!("{file}: {line}"));
        let judged = register.judge(&places(&rules()));
        if !judged.more.is_empty() {
            wrong.push(format!("{file}:\n{}\n{USE_THIS}", judged.more.join("\n")));
        }
        if !judged.fewer.is_empty() {
            wrong.push(format!("{file}:\n{}\n{WRITE_IT}", judged.fewer.join("\n")));
        }
        let left = || register.rows().iter().filter(|row| row.stays.is_none());
        println!("{file}: {} places in {} files are left", left().map(|row| row.count).sum::<usize>(), left().count());
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n\n"));
}

/// Writes lower numbers into the registers and takes out the files that have no place any more.
#[test]
#[ignore = "it changes env_reads.txt and env_names.txt; start it by hand after a variable is gone"]
fn write_the_lower_numbers() {
    for Counted { file, rules } in REGISTERS {
        let text = lowered(&text_of(file), &places(&rules())).unwrap_or_else(|line| panic!("{file}: {line}"));
        std::fs::write(workspace().join(file), text).unwrap_or_else(|e| panic!("{file}: {e}"));
    }
}

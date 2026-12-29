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

use azul_srcgate::{env, files, hits, packages, self_test, strings, workspace, Hit, Kept, Orphans, Rule, PROGRAMS};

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
    ("webrender/swgl", "no package uses it, and it does not compile: its list of shaders names files that are not in the tree"),
];

static INSTEAD: &str = "What a person chooses is a flag or a line in the settings of the program, where it can be seen. What another program hands \
                        over is read once at the start and passed on as a typed value (azul_css::env::EnvSource, with MapEnv in a test). A switch \
                        for tests counts only with the cargo feature test-hooks.";

static REGISTERS: &[Kept] = &[
    Kept { file: "libs/srcgate/tests/env_reads.txt", places: || places(&[env::reads(), env::writes(), env::readers()]), instead: INSTEAD },
    Kept { file: "libs/srcgate/tests/env_names.txt", places: || places(&[names()]), instead: INSTEAD },
];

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
    let read = files(&workspace(), PROGRAMS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    hits(&read, rules)
}

#[test]
fn every_package_is_read_by_one_of_the_two_gates() {
    let read = files(&workspace(), PROGRAMS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let mut unread = packages(&workspace()).unwrap_or_else(|wrong| panic!("{wrong}"));
    unread.retain(|package| !OF_THE_ENGINE.contains(&package.as_str()) && !package.ends_with("/fuzz"));
    unread.retain(|package| !LEFT_OUT.iter().any(|(folder, _)| package.starts_with(folder)));
    unread.retain(|package| !read.iter().any(|file| file.rel.starts_with(&format!("{package}/"))));
    assert!(unread.is_empty(), "packages that no gate reads for variables; add them to PROGRAMS in libs/srcgate/src/read.rs: {unread:?}");
}

#[test]
fn no_program_reads_a_variable_that_the_registers_do_not_hold() {
    let wrong: Vec<String> = REGISTERS.iter().filter_map(|kept| kept.check().err()).collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n\n"));
}

#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it changes env_reads.txt and env_names.txt; start it by hand after a variable is gone")]
fn write_the_lower_numbers() {
    REGISTERS.iter().for_each(Kept::write_the_lower_numbers);
}

//! Gate: a damaged file in a shared drive is an error of that file and not the end of the program
//! (ledger F-01, F-02).
//!
//! The decoders of others (Lepton, the preflate port, brotli) run behind the wall of azlin-contain.
//! It stands in the panic hook, so two things in other files can take it down without a word:
//!
//! - `panic-hook`: a program that sets its own panic hook AFTER the wall's replaces it, and one that
//!   sets it after a contained panic waits for ever (std holds the hook's lock while a hook runs). Every
//!   call of `set_hook` and `take_hook` outside tests is in the list below, with the reason why it comes first.
//! - A program that opens encrypted drives names the folder of the poison pill
//!   (`set_analysis_marker_dir`): it counts the ends no wall inside a process holds, such as the system
//!   killing the program for its memory. azdrive, the program for servers, did not (F-02).

use std::path::Path;

use azul_srcgate::{calls, code, workspace, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root {
        dir: "apps",
        min_files: 150,
    },
    Root {
        dir: "libs",
        min_files: 250,
    },
];

const HOOK: &str = "panic-hook";

fn hooks(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for path in [
        "set_hook",
        "take_hook",
        "panic::set_hook",
        "panic::take_hook",
        "std::panic::set_hook",
        "std::panic::take_hook",
    ] {
        found.extend(calls(t, path));
    }
    found.sort_unstable();
    found.dedup();
    found
}

const ALLOWED: &[Allow] = &[
    Allow::rule(
        "libs/contain/src/lib.rs",
        HOOK,
        "the wall itself: set once, above the hook that was there",
    ),
    Allow::rule(
        "libs/azci/src/engine_embedded.rs",
        HOOK,
        "the process that runs Wasmer and nothing else sets it first of all and never decodes a drive's file",
    ),
];

#[test]
fn a_panic_hook_is_set_only_where_the_list_says() {
    Gate {
        name: "nobody takes down the wall around the decoders of a stranger's file",
        roots: ROOTS,
        rules: vec![Rule::new(
            HOOK,
            hooks,
            &[
                "std::panic::set_hook(Box::new(|_| {}));",
                "let before = panic::take_hook();",
                "set_hook(Box::new(report));",
            ],
            &[
                "fn set_hook(&self) {}",
                "window.set_hook(1);",
                "let text = \"std::panic::set_hook(x)\";",
            ],
        )],
        budget: Budget(ALLOWED),
        orphans: Orphans::Ignore,
    }
    .run();
}

/// The engine is built by macros and features that the reader of the gates does not follow, so its files are read one by one.
///
/// It sets its hooks in one function, and calls that where an app is made and where the Sync SDK opens a drive: a
/// program without a window reads the files of strangers too (ledger N181).
#[test]
fn the_engine_sets_its_panic_hooks_in_one_place() {
    let mut found = Vec::new();
    let mut setters = Vec::new();
    let mut callers = Vec::new();
    let mut folders = vec!["dll/src", "layout/src", "core/src", "css/src"]
        .into_iter()
        .map(|dir| workspace().join(dir))
        .collect::<Vec<_>>();
    let mut read = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)
            .expect("a folder of the engine")
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                read += 1;
                let text = code(&std::fs::read_to_string(&path).unwrap_or_default());
                let name = path
                    .strip_prefix(workspace())
                    .expect("below the workspace")
                    .to_string_lossy()
                    .replace('\\', "/");
                if text.contains("panic::set_hook(") {
                    found.push(name.clone());
                }
                for setter in ["logging::set_up_panic_hooks()", "telemetry::install_panic_hook()"] {
                    if text.contains(setter) {
                        setters.push(name.clone());
                    }
                }
                if text.contains("panic_hooks::stand()") {
                    callers.push(name);
                }
            }
        }
    }
    found.sort();
    callers.sort();
    assert!(read > 500, "the engine has more files than {read}");
    assert_eq!(
        found,
        ["dll/src/desktop/logging.rs", "layout/src/telemetry/mod.rs"]
    );
    // Both run in `panic_hooks::stand`, before `azlin_contain::engine_hooks_are_set`.
    assert_eq!(setters, ["dll/src/desktop/panic_hooks.rs"; 2]);
    assert_eq!(
        callers,
        ["dll/src/desktop/app.rs", "dll/src/unified/storage.rs"]
    );
}

/// What a program calls that reads the files of an encrypted drive.
const OPENS: &[&str] = &[
    "MetaIndexProvider::new(",
    "AutoEncrypted::new(",
    "mail_drive::",
];
const NAMES_THE_FOLDER: &str = "set_analysis_marker_dir(";

fn shipped_code(dir: &Path, out: &mut String) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && name != "e2e" {
                shipped_code(&path, out);
            }
        } else if name.ends_with(".rs")
            && !name.ends_with("_test.rs")
            && !name.ends_with("_tests.rs")
        {
            out.push_str(&code(&std::fs::read_to_string(&path).unwrap_or_default()));
        }
    }
}

/// The programs below `apps` that open encrypted drives, and whether each names the folder.
fn programs(apps: &Path) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(apps)
        .expect("the folder of the apps")
        .flatten()
    {
        let mut text = String::new();
        shipped_code(&entry.path().join("src"), &mut text);
        if OPENS.iter().any(|call| text.contains(call)) {
            let name = entry.file_name().to_string_lossy().into_owned();
            found.push((name, text.contains(NAMES_THE_FOLDER)));
        }
    }
    found.sort();
    found
}

#[test]
fn every_program_that_opens_encrypted_drives_names_the_folder_of_the_pill() {
    let programs = programs(&workspace().join("apps"));
    for known in ["bridge", "drive", "drive-cli", "mail", "workspace"] {
        assert!(
            programs.iter().any(|(name, _)| name == known),
            "{known} opens encrypted drives, and this gate no longer sees it: {programs:?}"
        );
    }
    let without: Vec<_> = programs.iter().filter(|(_, names)| !names).collect();
    assert!(
        without.is_empty(),
        "these programs open encrypted drives and never call {NAMES_THE_FOLDER}..): {without:?}"
    );
}

//! Gate: a normal start of an Azlin app asks the OS keyring for nothing, and a keyring is built in
//! the places the list names (owner's requirement of 2026-12-12).
//!
//! The keychain of the system asks the person (a prompt on macOS, a dialog on Linux) the first
//! time a program reads an entry. A start of AzDrive did that before the person did anything. The
//! rule now: every keyring of an app stands behind a `KeyringGate` (azul-storage `keyring.rs`),
//! which is closed at the start and opens when the person acts; the factory
//! (`azul-storage-azul/src/azul_keyring.rs`) is the only code that reaches the system's keyring,
//! and an `AzulKeyring` cannot be made outside it (`footprint_gate.rs`). Three rules keep it so:
//!
//! - `keyring-built-by-an-app`: `azlin_keyring(`, `azlin_keyring_of(` and the constructors of
//!   `AppKeyrings` (`closed`, `closed_in`, `opened_for`) are called in the files of the list only,
//!   each file with the reason its keyrings are made there and why that is not the start. A new
//!   call is a finding: the person who adds it says where its gate closes and what opens it.
//! - `keyring-asked-by-hand`: `Keyring::get_blocking`, `store_blocking`, `delete_blocking` (and the
//!   `_in` forms) and the window calls `info.keyring_get`, `keyring_store`, `keyring_delete` (and
//!   the `_in` and `_protected` forms) are written in the files of the list only. A file of the
//!   list asks for the keyring behind a gate (`gate.admit`, `ui_namespace`) or only from a click of
//!   the person.
//! - `gate-opened-at-construction`: `KeyringGate::opened_for(` makes a gate that is open from the
//!   start. It is the factory's (`AppKeyrings::opened_for`, for a command line program) and the
//!   sample run's (it holds no OS keyring). Anywhere else it would undo the rule.
//!
//! The counts are not exact: a file that stops using a rule has to leave the list, so the list
//! only shrinks. Comments and test items are not read.

use std::path::{Path, PathBuf};

use azul_srcgate::{calls, method_calls, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root {
    dir: "examples",
    min_files: 500,
}];

const BUILT: &str = "keyring-built-by-an-app";
const ASKED: &str = "keyring-asked-by-hand";
const OPEN: &str = "gate-opened-at-construction";

/// The functions that make an app's keyrings, as paths: bare, and behind the module that holds them.
const BUILDERS: &[&str] = &[
    "azlin_keyring",
    "azul_keyring::azlin_keyring",
    "azlin_keyring_of",
    "azul_keyring::azlin_keyring_of",
    "AppKeyrings::closed",
    "AppKeyrings::closed_in",
    "AppKeyrings::opened_for",
];

/// The calls of azul's blocking keyring, as paths.
const BLOCKING: &[&str] = &[
    "Keyring::get_blocking",
    "Keyring::store_blocking",
    "Keyring::delete_blocking",
    "Keyring::get_blocking_in",
    "Keyring::store_blocking_in",
    "Keyring::delete_blocking_in",
];

/// The window's keyring calls (`CallbackInfo`), as method names.
const WINDOW_CALLS: &[&str] = &[
    "keyring_get",
    "keyring_store",
    "keyring_delete",
    "keyring_get_in",
    "keyring_store_in",
    "keyring_delete_in",
    "keyring_store_protected",
];

fn built(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = BUILDERS.iter().flat_map(|path| calls(t, path)).collect();
    lines.sort_unstable();
    lines
}

fn asked(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = BLOCKING.iter().flat_map(|path| calls(t, path)).collect();
    lines.extend(WINDOW_CALLS.iter().flat_map(|name| method_calls(t, name)));
    lines.sort_unstable();
    lines
}

fn opened(t: &[Located]) -> Vec<usize> {
    calls(t, "KeyringGate::opened_for")
}

const ALLOWED: &[Allow] = &[
    // ---- keyrings built: the app's root makes them, behind a gate that is closed ----
    Allow::rule(
        "examples/azul-drive/src/keyrings.rs",
        BUILT,
        "Keyrings::new: AzDrive's two keyrings (the person's, which opens the gate, and the background \
         one, which never does) over the gate of DriveState; nothing is asked until a job or a click \
         opens it (`lifecycle.rs`)",
    ),
    Allow::rule(
        "examples/azul-workspace/src/ws.rs",
        BUILT,
        "Services::real: the person's keyring (opens the gate), the timers' keyring (never does) and the \
         secrets library's keyring, over one closed gate; the page says the saved keys are not read yet \
         until the person reads them or acts",
    ),
    Allow::rule(
        "examples/azul-mail/src/lib.rs",
        BUILT,
        "MailApp::new: `AppKeyrings::closed`; the first Send / Receive of the person opens the gate, the \
         status bar says the passwords are not fetched until then",
    ),
    Allow::rule(
        "examples/azul-meet/src/lib.rs",
        BUILT,
        "MeetState::new: `AppKeyrings::closed`; the device's key is read when the person presses Unlock or \
         starts a meeting, joins one or opens a link",
    ),
    Allow::rule(
        "examples/azul-erp/src/ui/mod.rs",
        BUILT,
        "Erp::new: `AppKeyrings::closed`, built once at the start and never asked; the person's click on \"keep me \
         signed in on this device\" (not built yet) is what opens the gate",
    ),
    Allow::rule(
        "examples/azul-bridge/src/secrets.rs",
        BUILT,
        "the bridge is a command line program and a service: every run of it is one command the person \
         typed or started, so its gate is open from the start (`AppKeyrings::opened_for`). The tray starts \
         idle and runs no such command until \"Start serving\"",
    ),
    Allow::rule(
        "examples/azul-code/src/repo.rs",
        BUILT,
        "make_env: the repository page's grants, made when that page runs a command of the person (never at \
         the start of the editor)",
    ),
    Allow::rule(
        "examples/azul-forge/src/bin/git-credential-azlin.rs",
        BUILT,
        "git's credential helper: git starts it for one request, so its gate is open (`AppKeyrings::opened_for`)",
    ),
    // ---- keyrings asked by hand: behind a gate, or from a click of the person ----
    Allow::rule(
        "examples/azul-storage-azul/src/azul_keyring.rs",
        ASKED,
        "AzulKeyring: the factory's own keyring over azul's blocking calls; every handle of it stands behind a \
         GatedKeyring (the gate refuses before this code runs)",
    ),
    Allow::rule(
        "examples/azul-drive/src/lib.rs",
        ASKED,
        "issue: the window's keyring call, made only after `ui_namespace` handed a namespace (the gate was open \
         or the call opened it)",
    ),
    Allow::rule(
        "examples/azul-mail/src/lib.rs",
        ASKED,
        "keyring_next: the window's keyring call, made only after `AppKeyrings::ui_namespace_for` handed a namespace",
    ),
    Allow::rule(
        "examples/azul-meet/src/device_identity.rs",
        ASKED,
        "the device's key: asked only after `gate.admit` (the person's Unlock or a step that needs the key opened the gate)",
    ),
    Allow::rule(
        "examples/azul-chat/src/identity.rs",
        ASKED,
        "the device's key and the history key: asked only after `gate.admit` (the person's Unlock opened the gate)",
    ),
    Allow::rule(
        "examples/azul-chat/src/actions.rs",
        ASKED,
        "keeping the history key: after `gate.admit`, from the person's choice on the storage screen",
    ),
    Allow::rule(
        "examples/azul-password-manager/src/jobs.rs",
        ASKED,
        "a device key of a vault: read, kept or removed only from the person's click (Unlock with the device, \
         Turn on / off device unlock, the unlock that follows a typed master password); the start asks nothing",
    ),
    Allow::rule(
        "examples/azul-pdf/src/lib.rs",
        ASKED,
        "the saved signature drawing: read when the person opens the signature pad, kept when they keep it",
    ),
    Allow::rule(
        "examples/azul-review/src/agent_azul.rs",
        ASKED,
        "AzulKeychain: an agent run names a key reference; the worker thread of that run reads it. No run, no read",
    ),
    Allow::rule(
        "examples/azul-selftest/src/probes/security.rs",
        ASKED,
        "the self-test's keyring probe: runs only when the person starts the self-test",
    ),
    // ---- gates open at construction ----
    Allow::rule(
        "examples/azul-storage-azul/src/azul_keyring.rs",
        OPEN,
        "AppKeyrings::opened_for: the constructor for a command line program (the bridge, git's helper) that the \
         person's command started",
    ),
    Allow::rule(
        "examples/azul-workspace/src/ws.rs",
        OPEN,
        "Services::sample: a sample run holds a map in memory, no OS keyring",
    ),
];

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            BUILT,
            built,
            &[
                "let k = azlin_keyring(&gate, Asking::User);",
                "let k = azul_storage_azul::azul_keyring::azlin_keyring_of(&gate, \"io.example\", Asking::Never);",
                "let a = AppKeyrings::closed(\"an action\");",
                "let a = azul_appkit::ai_page::AppKeyrings::opened_for(\"a command\");",
            ],
            &[
                "pub fn azlin_keyring(gate: &KeyringGate, asking: Asking) -> GatedKeyring<AzulKeyring> { x }",
                "let k = my_azlin_keyring(&gate);",
                "let k = holder.azlin_keyring(&gate);",
                "let a = keyrings.user();",
                "let a = AppKeyrings::clone(&other);",
            ],
        ),
        Rule::new(
            ASKED,
            asked,
            &[
                "let r = Keyring::get_blocking(AzString::from(name));",
                "azul::keyring::Keyring::delete_blocking_in(ns, key);",
                "info.keyring_get(KEY);",
                "info.keyring_store_in(ns, key, secret);",
                "info.keyring_store_protected(name, secret, protection);",
            ],
            &[
                "let r = Other::get_blocking(x);",
                "let n = keyring.get(\"entry\");",
                "fn keyring_get(&self) {}",
                "let r = keyring_get(name);",
            ],
        ),
        Rule::new(
            OPEN,
            opened,
            &[
                "let gate = KeyringGate::opened_for(\"a start\");",
                "let gate = azul_storage::keyring::KeyringGate::opened_for(\"a start\");",
            ],
            &[
                "let gate = KeyringGate::closed();",
                "let g = AppKeyrings::opened_for(\"a command\").gate();",
                "pub fn opened_for(why: &'static str) -> KeyringGate { x }",
            ],
        ),
    ]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "a start asks the keyring for nothing, and keyrings are built where the list says",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn an_app_builds_and_asks_a_keyring_only_where_the_list_says() {
    gate(ROOTS, ALLOWED).run();
}

/// A tree on disk below a fresh base: (path below the base, text).
fn base_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "azul-srcgate-keyring-lazy-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    for (path, text) in files {
        let full = base.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    base
}

const SMALL: &[Root] = &[Root {
    dir: "examples/azul-newapp/src",
    min_files: 1,
}];

const LISTED: &[Allow] = &[Allow::rule(
    "examples/azul-newapp/src/lib.rs",
    BUILT,
    "the planted app",
)];

fn check(base: &Path, allowed: &'static [Allow]) -> Result<usize, Vec<String>> {
    gate(SMALL, allowed).check(base).map(|hits| hits.len())
}

#[test]
fn a_planted_keyring_in_a_new_app_is_caught_with_its_line_and_a_listed_one_passes() {
    let planted = "pub fn start() {\n    let gate = KeyringGate::opened_for(\"the start\");\n    let k = azlin_keyring(&gate, Asking::User);\n    let secret = k.get(\"entry\");\n}\npub fn click(info: &mut CallbackInfo) {\n    info.keyring_get(KEY);\n}\n";
    let base = base_with(
        "planted",
        &[("examples/azul-newapp/src/lib.rs", planted)],
    );
    let wrong = check(&base, &[]).expect_err("an unlisted app is a finding");
    assert_eq!(wrong.len(), 3, "{wrong:?}");
    assert!(
        wrong.iter().any(|w| w.contains("lib.rs:2") && w.contains(OPEN)),
        "{wrong:?}"
    );
    assert!(
        wrong.iter().any(|w| w.contains("lib.rs:3") && w.contains(BUILT)),
        "{wrong:?}"
    );
    assert!(
        wrong.iter().any(|w| w.contains("lib.rs:7") && w.contains(ASKED)),
        "{wrong:?}"
    );
    // the list takes one rule of the file; the other two stay findings.
    let wrong = check(&base, LISTED).expect_err("only the listed rule passes");
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(wrong.iter().all(|w| !w.contains(BUILT)), "{wrong:?}");
    // a listed file that stops using the rule leaves a stale allowance: the list shrinks with the code.
    std::fs::write(
        base.join("examples/azul-newapp/src/lib.rs"),
        "pub fn start() {}\n",
    )
    .unwrap();
    let wrong = check(&base, LISTED).expect_err("a stale allowance");
    assert!(!wrong.is_empty(), "{wrong:?}");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_keyring_named_in_a_comment_a_message_or_a_test_is_no_finding() {
    let base = base_with(
        "quiet",
        &[(
            "examples/azul-newapp/src/lib.rs",
            "// azlin_keyring(&gate, Asking::User)\n/// `info.keyring_get(KEY)` asks the keyring\npub fn a() {\n    println!(\"azlin_keyring( and Keyring::get_blocking( are said here\");\n}\n#[cfg(test)]\nmod tests {\n    fn t() {\n        let k = azlin_keyring(&KeyringGate::opened_for(\"a test\"), Asking::User);\n        Keyring::get_blocking(name);\n    }\n}\n",
        )],
    );
    assert_eq!(check(&base, &[]), Ok(0));
    let _ = std::fs::remove_dir_all(base);
}

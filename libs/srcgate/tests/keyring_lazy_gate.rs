//! Gate: a normal start of an Azlin app asks the OS keyring for nothing, and a keyring is built in
//! the places the list names (owner's requirement of 2026-12-12).
//!
//! The keychain of the system asks the person (a prompt on macOS, a dialog on Linux) the first
//! time a program reads an entry. A start of AzDrive did that before the person did anything. The
//! rule now: every keyring of an app stands behind a `KeyringGate` (azlin-storage `keyring.rs`),
//! which is closed at the start and opens when the person acts; the factory
//! (`azul-storage-azul/src/azul_keyring.rs`) is the only code that reaches the system's keyring,
//! and an `AzulKeyring` cannot be made outside it (`footprint_gate.rs`). Three rules keep it so:
//!
//! - `keyring-built-by-an-app`: `azlin_keyring(`, `azlin_keyring_of(` and the constructors of
//!   `AppKeyrings` (`closed`, `closed_in`, `opened_for`, `opened_in`) are called in the files of the list only,
//!   each file with the reason its keyrings are made there and why that is not the start. A new
//!   call is a finding: the person who adds it says where its gate closes and what opens it.
//! - `keyring-asked-by-hand`: `Keyring::get_blocking`, `store_blocking`, `delete_blocking` (and the
//!   `_in` forms) and the window calls `info.keyring_get`, `keyring_store`, `keyring_delete` (and
//!   the `_in` and `_protected` forms) are written in the files of the list only. A file of the
//!   list asks for the keyring behind a gate (`gate.admit`) or only from a click of the person. A window
//!   of an app with an `AppKeyrings` asks through it on a thread (`keyring_call.rs`).
//! - `gate-opened-at-construction`: `KeyringGate::opened_for(` makes a gate that is open from the
//!   start. It is the factory's (`AppKeyrings::opened_for`, for a command line program) and the
//!   sample run's (it holds no OS keyring). Anywhere else it would undo the rule.
//!
//! The counts are not exact: a file that stops using a rule has to leave the list, so the list
//! only shrinks. Comments and test items are not read.

use std::path::{Path, PathBuf};

use azul_srcgate::{
    calls, code, method_calls, workspace, Allow, Budget, Gate, Located, Orphans, Root, Rule,
};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
];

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
    "AppKeyrings::opened_in",
];

/// The calls of azul's blocking keyring, as paths.
const BLOCKING: &[&str] = &[
    "Keyring::get_blocking",
    "Keyring::store_blocking",
    "Keyring::delete_blocking",
    "Keyring::get_blocking_in",
    "Keyring::store_blocking_in",
    "Keyring::delete_blocking_in",
    "Keyring::store_protected_blocking_in",
    "Keyring::unlock_blocking_in",
    "Keyring::get_quietly_in",
    "Keyring::store_quietly_in",
    "Keyring::store_named_quietly_in",
    "Keyring::delete_quietly_in",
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
        "apps/drive/src/keyrings.rs",
        BUILT,
        "Keyrings::new: AzDrive's two keyrings (the person's, which opens the gate, and the background \
         one, which never does) over the gate of DriveState; nothing is asked until a job or a click \
         opens it (`lifecycle.rs`). A third, `azlin_keyring_of` for the service io.azlin.azproxy, holds \
         the owner's key of the pages: only Package as website and /deploy use it, and their job opens the gate \
         first (`KeyringUse::Person`)",
    ),
    Allow::rule(
        "apps/workspace/src/ws.rs",
        BUILT,
        "Services::real: the person's keyring, the timers' keyring, the \
         secrets library's keyring and the keyring of the owner key of azproxy (io.azlin.azproxy, asked by a Connect job only), \
         over one closed gate. None of them opens it: a press of \"Log in\" lets only the keyrings of that question through \
         (`KeyringGate::open_for_proof`), and the gate opens when somebody signed in",
    ),
    Allow::rule(
        "apps/workspace/src/ws_secrets.rs",
        BUILT,
        "answer_azci: `AzWorkspace ci-secrets`, a run without a window that AzCI starts for a job of the person's own \
         `azci run --secret`: its gate is open and the keyring never shows a dialog (`background`). The window does not come here",
    ),
    Allow::rule(
        "apps/mail/src/lib.rs",
        BUILT,
        "MailApp::new: `AppKeyrings::closed`; the first Send / Receive of the person opens the gate, the \
         status bar says the passwords are not fetched until then",
    ),
    Allow::rule(
        "libs/dav-ui/src/jobs.rs",
        BUILT,
        "DavUi::new: `AppKeyrings::closed`; AzContacts and AzCalendar ask it on a worker thread, for the first time when \
         the person adds an account, presses Sync now or saves a change into a server's address book or calendar",
    ),
    Allow::rule(
        "apps/meet/src/lib.rs",
        BUILT,
        "MeetState::new: `AppKeyrings::closed`; the device's key is read when the person presses Unlock or \
         starts a meeting, joins one or opens a link",
    ),
    Allow::rule(
        "apps/erp/src/ui/mod.rs",
        BUILT,
        "Erp::new: `AppKeyrings::closed`, built once at the start and never asked; the person's click on \"keep me \
         signed in on this device\" (not built yet) is what opens the gate",
    ),
    Allow::rule(
        "libs/together-ui/src/program.rs",
        BUILT,
        "begin: the person opens a document to others or follows a link to one, or a document that was open to others is shown again. The \
         last case can be the start of the app, so only the `background` keyring is used here: it reads the key of the document when the \
         system gives it at once, and never shows a dialog",
    ),
    Allow::rule(
        "apps/bridge/src/secrets.rs",
        BUILT,
        "the bridge is a command line program and a service: every run of it is one command the person \
         typed or started, so its gate is open from the start (`AppKeyrings::opened_for`). The tray starts \
         idle and runs no such command until \"Start serving\"",
    ),
    Allow::rule(
        "apps/code/src/repo.rs",
        BUILT,
        "make_env: the repository page's grants, made when that page runs a command of the person (never at \
         the start of the editor)",
    ),
    Allow::rule(
        "libs/forge/src/bin/git-credential-azlin.rs",
        BUILT,
        "git's credential helper: git starts it for one request, so its gate is open (`AppKeyrings::opened_for`)",
    ),
    Allow::rule(
        "libs/azci/src/keychain.rs",
        BUILT,
        "Keyrings::for_command makes the keyrings of a command the person typed with `AppKeyrings::opened_in`: \
         the gate is open from the start, because the whole run is one explicit action. Keyrings::closed makes \
         the window's with `AppKeyrings::closed_in`: the gate stays closed until the person acts, and no window \
         action reaches for a secret yet",
    ),
    Allow::rule(
        "libs/azproxy/src/keychain.rs",
        BUILT,
        "Keychain::for_command makes the keyring of the owner's keys with `AppKeyrings::opened_in`: the command \
         the person typed (package, connect) is one explicit action, so its gate is open from the start. \
         Keychain::closed makes it with `AppKeyrings::closed_in` for every other command: its gate stays \
         closed and a call it should not make is turned away before the system is asked. Both are behind the \
         cargo features `keyring` and `keyring-static` (the release build `desktop`), which the build for a server never has; nothing is asked of the keyring at \
         the start of the program, only when a command reaches for the owner's keys",
    ),
    // ---- keyrings asked by hand: behind a gate, or from a click of the person ----
    Allow::rule(
        "libs/storage-azul/src/azul_keyring.rs",
        ASKED,
        "AzulKeyring: the factory's own keyring over azul's blocking calls; every handle of it stands behind a \
         GatedKeyring (the gate refuses before this code runs)",
    ),
    Allow::rule(
        "apps/meet/src/device_identity.rs",
        ASKED,
        "the device's key: asked only after `gate.admit` (the person's Unlock or a step that needs the key opened the gate)",
    ),
    Allow::rule(
        "apps/chat/src/identity.rs",
        ASKED,
        "the device's key and the history key: asked only after `gate.admit` (the person's Unlock opened the gate)",
    ),
    Allow::rule(
        "apps/chat/src/actions.rs",
        ASKED,
        "keeping the history key: after `gate.admit`, from the person's choice on the storage screen",
    ),
    Allow::rule(
        "apps/password-manager/src/jobs.rs",
        ASKED,
        "a device key of a vault: read, kept or removed only from the person's click (Unlock with the device, \
         Turn on / off device unlock, the unlock that follows a typed master password); the start asks nothing",
    ),
    Allow::rule(
        "apps/pdf/src/lib.rs",
        ASKED,
        "the saved signature drawing: read when the person opens the signature pad, kept when they keep it",
    ),
    Allow::rule(
        "apps/review/src/agent_azul.rs",
        ASKED,
        "AzulKeychain: an agent run names a key reference; the worker thread of that run reads it. No run, no read",
    ),
    Allow::rule(
        "apps/selftest/src/probes/security.rs",
        ASKED,
        "the self-test's keyring probe: runs only when the person starts the self-test",
    ),
    // ---- gates open at construction ----
    Allow::rule(
        "libs/storage-azul/src/azul_keyring.rs",
        OPEN,
        "AppKeyrings::opened_for and AppKeyrings::opened_in: the constructors for a command line program (the \
         bridge, git's helper, a program with a service of its own) that the person's command started",
    ),
    Allow::rule(
        "apps/workspace/src/ws.rs",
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
                "let a = AppKeyrings::opened_in(\"io.example\", \"a command\");",
            ],
            &[
                "pub fn azlin_keyring(gate: &KeyringGate, asking: Asking) -> GatedKeyring<AzulKeyring> { x }",
                "let k = my_azlin_keyring(&gate);",
                "let k = holder.azlin_keyring(&gate);",
                "let a = keyrings.user();",
                "let a = AppKeyrings::clone(&other);",
                "pub fn opened_in(service: &str, why: &'static str) -> AppKeyrings { x }",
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

/// The factory: the one file that holds `AppKeyrings`.
const FACTORY: &str = "libs/storage-azul/src/azul_keyring.rs";

/// The public functions of `impl AppKeyrings` that make an `AppKeyrings`: no receiver, and the type
/// itself as the result. Comments and test items are not read.
fn constructors_of(src: &str) -> Vec<String> {
    let text = code(src);
    let Some(start) = text.find("impl AppKeyrings {") else {
        return Vec::new();
    };
    let body = &text[start..];
    let mut depth = 0_i32;
    let mut end = body.len();
    for (at, c) in body.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = at;
                    break;
                }
            }
            _ => {}
        }
    }
    let mut rest = &body[..end];
    let mut found = Vec::new();
    while let Some(at) = rest.find("pub fn ") {
        rest = &rest[at + "pub fn ".len()..];
        let Some(open) = rest.find('{') else {
            break;
        };
        let header = &rest[..open];
        let name: String = header
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let params = header.split_once('(').map_or("", |(_, tail)| tail);
        let receiver = params
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == "self");
        let result = header.rsplit_once("->").map_or("", |(_, r)| r.trim());
        if !receiver && (result == "AppKeyrings" || result == "Self") {
            found.push(name);
        }
    }
    found
}

#[test]
fn the_constructor_finder_reads_a_planted_impl() {
    let planted = "impl AppKeyrings {\n    /// pub fn in_a_comment() -> AppKeyrings {\n    pub fn made(why: &'static str) -> AppKeyrings {\n        x\n    }\n    pub fn made_in(service: &str, why: &'static str) -> Self {\n        x\n    }\n    fn private_one() -> AppKeyrings {\n        x\n    }\n    pub fn user(&self) -> std::sync::Arc<dyn KeyringStore> {\n        x\n    }\n    pub fn copy(&self) -> AppKeyrings {\n        x\n    }\n    pub fn gate(&self) -> &KeyringGate {\n        x\n    }\n}\npub fn outside() -> AppKeyrings {\n    x\n}\n";
    assert_eq!(constructors_of(planted), ["made", "made_in"]);
    assert!(constructors_of("pub fn alone() -> AppKeyrings { x }").is_empty());
}

/// A new way to build an `AppKeyrings` that the list of builders does not know would be a keyring
/// made where no rule reads it; a builder that is no function any more is a stale line.
#[test]
fn every_public_constructor_of_app_keyrings_is_a_builder_of_the_list_and_the_list_has_no_other() {
    let path = workspace().join(FACTORY);
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let found = constructors_of(&src);
    for known in ["closed", "closed_in", "opened_for", "opened_in"] {
        assert!(
            found.iter().any(|name| name == known),
            "the finder did not find `AppKeyrings::{known}` in {FACTORY}: {found:?}"
        );
    }
    for name in &found {
        let builder = format!("AppKeyrings::{name}");
        assert!(
            BUILDERS.contains(&builder.as_str()),
            "{FACTORY} makes `{builder}` and BUILDERS does not name it: add it, so that a call of it is read by the rule {BUILT}"
        );
    }
    for builder in BUILDERS {
        if let Some(name) = builder.strip_prefix("AppKeyrings::") {
            assert!(
                found.iter().any(|f| f == name),
                "BUILDERS names `{builder}` and {FACTORY} has no such constructor: {found:?}"
            );
        }
    }
}

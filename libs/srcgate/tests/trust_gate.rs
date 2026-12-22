//! Gate: a certificate authority the person has blocked is blocked in every Azlin app, and a company's own root is taken by
//! every one (owner's requirement of 2026-12-22, after AzCalendar, AzMeet and AzTasks were found to follow the public roots
//! whatever the shared config said).
//!
//! The shared config of the apps (`trust` in `~/.azlin/config.json`) says which certificates count. An app gets that with the
//! one way a program of ours is made: `azlin_app_identity::this_app!().create_app(..)`, which puts it into the `AppConfig` last,
//! and `azlin_app_identity::with_shared_trust(..)` for a program without an `app.toml`. Two rules keep it so:
//!
//! - `app-made-by-hand`: `App::create(` is written in the files of the list only, so many times, each with the reason why
//!   azul's connections follow the shared config all the same, or why there are none. Where the reason is a function
//!   ([`SETS_IT`]), the text of the program is read for the call.
//! - `trust-set-by-hand`: `with_trust_roots(` and `set_trust_roots(` are the business of the shared way and of the kit.
//!
//! What this gate does not see: a client with roots of its own (rustls, ureq, reqwest with the Mozilla roots). azci, azctl,
//! the secret stores of AzWorkspace and some command lines have such clients, and those do not follow the shared config
//! (LEDGER, the row of 22 December). The programs under `examples/` are not read: they show azul to other people, and the one
//! that ships, azul-widgets, is made by `create_app`. Comments and test items are not read. A file that stops using a rule has
//! to leave the list.

use std::path::{Path, PathBuf};

use azul_srcgate::{calls, code, method_calls, workspace, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root { dir: "apps", min_files: 150 }, Root { dir: "libs", min_files: 250 }];

const MADE: &str = "app-made-by-hand";
const TRUST: &str = "trust-set-by-hand";

fn made(t: &[Located]) -> Vec<usize> {
    calls(t, "App::create")
}

fn trust_set(t: &[Located]) -> Vec<usize> {
    let mut lines = method_calls(t, "with_trust_roots");
    lines.extend(method_calls(t, "set_trust_roots"));
    lines.sort_unstable();
    lines
}

const ALLOWED: &[Allow] = &[
    Allow::exactly(
        "libs/app-identity/src/lib.rs",
        MADE,
        1,
        "create_app: the shared way itself, after `with_shared_trust`",
    ),
    Allow::exactly(
        "libs/app-identity/src/lib.rs",
        TRUST,
        1,
        "with_shared_trust: what the shared config says, set last",
    ),
    Allow::exactly(
        "libs/appkit/src/ui.rs",
        TRUST,
        1,
        "app_config: the same words of the shared config, for a program that is not made by `create_app`",
    ),
    Allow::exactly(
        "apps/azctl/src/lib.rs",
        MADE,
        1,
        "azctl has a workspace of its own and no app.toml; its config is the kit's `app_config`, which sets the trust (the client \
         of its library, reqwest, has roots of its own)",
    ),
    Allow::exactly(
        "apps/bridge/src/tray_main.rs",
        MADE,
        1,
        "the tray of the Bridge has no app.toml: its config goes through `with_shared_trust`",
    ),
    Allow::exactly(
        "apps/workspace/src/ws_secrets.rs",
        MADE,
        1,
        "read_test_switches: an app that never runs, so that a library built for tests reads its switches; no connection through azul",
    ),
    Allow::exactly(
        "apps/review/src/recorder_demo.rs",
        MADE,
        1,
        "a tool for the recorder's window; its config is the kit's `app_config`, which sets the trust",
    ),
    Allow::exactly(
        "apps/review/src/recorder_probe.rs",
        MADE,
        1,
        "a tool that looks whether a window is in a recording; no connection",
    ),
    Allow::exactly(
        "apps/review/src/whiteboard_demo.rs",
        MADE,
        1,
        "a tool for the whiteboard; its config is the kit's `app_config`, which sets the trust",
    ),
    Allow::exactly(
        "libs/forge-ui/src/preview.rs",
        MADE,
        1,
        "a window that shows the forge's screens; its config is the kit's `app_config`, which sets the trust",
    ),
    Allow::exactly(
        "libs/storage-azul/src/azul_iroh.rs",
        TRUST,
        1,
        "Azlin's relays: pinned to the few authorities they use, whatever the shared config says",
    ),
    Allow::exactly(
        "libs/storage-azul/src/azul_transport.rs",
        TRUST,
        2,
        "Azlin's own hosts: pinned to the few authorities they use, whatever the shared config says; a storage operator's: the public ones the shared config \
         leaves (`trust::public_among`)",
    ),
    Allow::exactly(
        "libs/azci/src/gui.rs",
        MADE,
        1,
        "azci's window: no connection through azul (azci's own client has the Mozilla roots, whatever the shared config says)",
    ),
    Allow::exactly(
        "libs/azci/src/keychain.rs",
        MADE,
        2,
        "azci's keychain: a window that asks for one entry, and an app that never runs; no connection through azul",
    ),
];

/// The programs of the list whose reason is that a function sets the trust: the file, what makes the app, and the call that
/// has to be in it.
const SETS_IT: &[(&str, &str, &str)] = &[
    ("libs/app-identity/src/lib.rs", "fn create_app(", "with_shared_trust("),
    ("apps/bridge/src/tray_main.rs", "App::create(", "with_shared_trust("),
    ("apps/azctl/src/lib.rs", "", "app_config("),
    ("apps/review/src/recorder_demo.rs", "", "app_config("),
    ("apps/review/src/whiteboard_demo.rs", "", "app_config("),
    ("libs/forge-ui/src/preview.rs", "", "app_config("),
];

/// Whether `src` has the call `sets`: in the body that begins at `begin` (to its closing brace), on the line of a call
/// `begin`, or anywhere when `begin` is empty.
fn sets_the_trust(src: &str, begin: &str, sets: &str) -> bool {
    let text = code(src);
    let Some(at) = text.find(begin) else { return false };
    let part = if begin.starts_with("fn ") {
        let end = text[at..].find("\n    }").map_or(text.len(), |end| at + end);
        &text[at..end]
    } else if begin.is_empty() {
        text.as_str()
    } else {
        text[at..].lines().next().unwrap_or_default()
    };
    part.contains(sets)
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            MADE,
            made,
            &[
                "let app = App::create(data, AppConfig::create());",
                "azul::app::App::create(RefAny::new(state), config).run(window);",
            ],
            &[
                "let app = azlin_app_identity::this_app!().create_app(data, config);",
                "let state = MailApp::create(root, kit);",
                "let config = AppConfig::create();",
                "pub fn create(data: RefAny) -> App { x }",
            ],
        ),
        Rule::new(
            TRUST,
            trust_set,
            &[
                "let config = AppConfig::create().with_trust_roots(TrustRoots::public_roots());",
                "config.set_trust_roots(roots);",
            ],
            &["let roots = config.trust_roots.clone();", "fn with_trust_roots(mut self) -> Self { self }"],
        ),
    ]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "every Azlin app trusts the certificates the shared config says",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn every_app_is_made_the_way_that_follows_the_shared_config() {
    gate(ROOTS, ALLOWED).run();
}

#[test]
fn the_programs_of_the_list_set_the_trust_where_their_reason_says_so() {
    for (file, begin, sets) in SETS_IT {
        let src = std::fs::read_to_string(workspace().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(sets_the_trust(&src, begin, sets), "{file}: `{sets}` is gone, so its connections trust the public roots");
    }
    // what was there before, and a door that lost the setting
    assert!(!sets_the_trust("fn main() {\n    let app = App::create(data, AppConfig::create());\n}\n", "App::create(", "with_shared_trust("));
    let door = "impl A {\n    pub fn create_app(&self) -> App {\n        App::create(data, config)\n    }\n    pub fn other() {\n        with_shared_trust(config);\n    }\n}\n";
    assert!(!sets_the_trust(door, "fn create_app(", "with_shared_trust("));
    assert!(!sets_the_trust("fn a() {\n    // app_config(\n}\n", "", "app_config("), "a comment sets nothing");
}

const SMALL: &[Root] = &[Root { dir: "apps/new/src", min_files: 1 }];

fn check(base: &Path) -> Result<usize, Vec<String>> {
    gate(SMALL, &[]).check(base).map(|hits| hits.len())
}

#[test]
fn a_new_app_made_by_hand_is_caught_with_its_line() {
    let base: PathBuf = std::env::temp_dir().join(format!("azul-srcgate-trust-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("apps/new/src")).unwrap();
    let file = base.join("apps/new/src/lib.rs");
    std::fs::write(&file, "pub fn start() {\n    let config = AppConfig::create().with_trust_roots(TrustRoots::public_roots());\n    App::create(data, config).run(window);\n}\n").unwrap();
    let wrong = check(&base).expect_err("both are findings");
    assert!(wrong.iter().any(|w| w.contains("lib.rs:2") && w.contains(TRUST)), "{wrong:?}");
    assert!(wrong.iter().any(|w| w.contains("lib.rs:3") && w.contains(MADE)), "{wrong:?}");
    std::fs::write(&file, "pub fn start() {\n    azlin_app_identity::this_app!().create_app(data, AppConfig::create()).run(window);\n}\n").unwrap();
    assert_eq!(check(&base), Ok(0));
    let _ = std::fs::remove_dir_all(base);
}

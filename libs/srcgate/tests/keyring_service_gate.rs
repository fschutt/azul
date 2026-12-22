//! Gate: a service of the system's keyring is named in one file, `libs/storage/src/keyring_places.rs`.
//!
//! macOS asks the person about an entry, and people saw "io.azlin.shared" whatever a program wanted. Each purpose has a
//! service of its own now, and each entry a name in plain words. Both are in one list, so that nobody invents another
//! service beside it: a name of ours ("io.azlin.") that is handed to a keyring, or kept in a constant for one, is a finding
//! anywhere else. Comments and test items are not read.
//!
//! And no text of ours leads a person to the system's own keychain program, or to its reset: that deletes every password of
//! every program, not only ours.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule, Tok};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
];

const NAMED: &str = "keyring-service-named-by-hand";

/// What takes the name of a service.
const TAKERS: &[&str] = &["named", "closed_in", "opened_in", "azlin_keyring_of", "hold_entry_of", "machine_keys", "LoginKeychain", "SecurityTool"];

fn is_ours(tok: &Tok) -> bool {
    matches!(tok, Tok::Str(text) if text.starts_with("io.azlin."))
}

fn named(t: &[Located]) -> Vec<usize> {
    let mut lines = Vec::new();
    for (i, x) in t.iter().enumerate() {
        // the service of the time before, wherever it stands
        if matches!(&x.tok, Tok::Str(text) if text == "io.azlin.shared") {
            lines.push(x.line);
            continue;
        }
        let Some(name) = x.tok.ident() else { continue };
        // `opened_in("io.azlin.x", ..)`, `LoginKeychain::new("io.azlin.x")`
        if TAKERS.contains(&name) {
            let open = (i + 1..t.len().min(i + 6)).find(|at| t[*at].tok.is_punct('('));
            if open.and_then(|at| t.get(at + 1)).is_some_and(|first| is_ours(&first.tok)) {
                lines.push(x.line);
            }
        }
        // `const X_SERVICE: &str = "io.azlin.x"`
        if name.ends_with("SERVICE") && t.get(i + 1).is_some_and(|next| next.tok.is_punct(':')) {
            let value = (i + 2..t.len().min(i + 9)).find(|at| t[*at].tok.is_punct('='));
            if value.and_then(|at| t.get(at + 1)).is_some_and(|value| is_ours(&value.tok)) {
                lines.push(x.line);
            }
        }
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

const ALLOWED: &[Allow] = &[
    Allow::rule("libs/storage/src/keyring_places.rs", NAMED, "the list"),
    Allow::rule("libs/sdt/src/custody.rs", NAMED, "the keys of azproxy: this library stands below azlin-storage, and a server's azproxy has no keyring; the list repeats the name as SERVERS"),
    Allow::rule("libs/azlin-secrets/src/keyring.rs", NAMED, "the secrets of builds: this library stands below azlin-storage; the list repeats the name as BUILDS"),
];

fn rules() -> Vec<Rule> {
    vec![Rule::new(
        NAMED,
        named,
        &[
            "let k = azlin_keyring_of(\"io.azlin.new\", Asking::User);",
            "let k = AppKeyrings::opened_in(\"io.azlin.new\", \"a command\");",
            "let n = KeyringNamespace::named(\"io.azlin.new\");",
            "let k = LoginKeychain::new(\"io.azlin.new\");",
            "pub const NEW_SERVICE: &str = \"io.azlin.new\";",
            "let old = \"io.azlin.shared\";",
        ],
        &[
            "let k = AppKeyrings::opened_in(KEYRING_SERVICE, \"a command\");",
            "let n = KeyringNamespace::named(\"org.example.editor\");",
            "let id = \"io.azlin.mail\";",
            "pub const SERVICE_UNIT: &str = \"azlin.service\";",
        ],
    )]
}

#[test]
fn a_service_of_the_keyring_is_named_in_the_list_only() {
    Gate { name: "a service of the system's keyring is named in one list", roots: ROOTS, rules: rules(), budget: Budget(ALLOWED), orphans: Orphans::Ignore }.run();
}

/// The two libraries below azlin-storage and the list say the same names.
#[test]
fn the_names_that_stand_twice_are_the_same() {
    let root = azul_srcgate::workspace();
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    let list = read("libs/storage/src/keyring_places.rs");
    for (path, name, listed) in [("libs/sdt/src/custody.rs", "OWNER_SERVICE", "SERVERS"), ("libs/azlin-secrets/src/keyring.rs", "KEYRING_SERVICE", "BUILDS")] {
        let value = |text: &str, name: &str| {
            let line = text.lines().find(|line| line.contains(&format!("const {name}: &str = "))).unwrap_or_else(|| panic!("{name} is not there"));
            line.split('"').nth(1).unwrap_or_default().to_string()
        };
        assert_eq!(value(&read(path), name), value(&list, listed), "{path}");
    }
}

/// What is wrong with a text for the person, if anything.
fn is_a_trap(line: &str) -> bool {
    let line = line.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| line.contains(word));
    has(&["keychain access", "schlüsselbundverwaltung", "keychain app", "schlüsselbund-app"])
        || (has(&["keychain", "keyring", "schlüsselbund"]) && has(&["reset", "zurücksetz", "zurückgesetz", "first aid"]))
}

#[test]
fn no_text_of_an_app_leads_to_a_reset_of_the_keychain() {
    for trap in ["It stays there until you remove it in the system's keychain app.", "macOS: unlock the login keychain in Keychain Access.", "Setzen Sie den Schlüsselbund zurück: Schlüsselbund zurücksetzen."] {
        assert!(is_a_trap(trap), "{trap}");
    }
    assert!(!is_a_trap("macOS will now ask for access to your account key. Choose “Always Allow”."));
    let apps = azul_srcgate::workspace().join("apps");
    let (mut found, mut read) = (Vec::new(), 0);
    for app in std::fs::read_dir(&apps).expect("apps").flatten() {
        for file in std::fs::read_dir(app.path().join("resources")).into_iter().flatten().flatten().filter(|file| file.path().extension().is_some_and(|end| end == "ftl")) {
            read += 1;
            let text = std::fs::read_to_string(file.path()).expect("a text file");
            found.extend(text.lines().filter(|line| is_a_trap(line)).map(|line| format!("{}: {line}", file.path().display())));
        }
    }
    assert!(read > 10, "the texts of the apps are read ({read} files)");
    assert!(found.is_empty(), "{found:#?}");
}

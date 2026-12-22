//! Gate: the OpenPGP library is named in one file, so it can be exchanged and nothing passes the look that
//! azlin-mail-crypt takes at a packet before the library sees it.
//!
//! `pgp` accepts signatures over MD5 and SHA-1, ciphertext without integrity protection and keys of any strength,
//! and hands secrets out as plain values. `libs/mail-crypt/src/rpgp.rs` is the engine that closes those doors
//! (`azmail_crypt::engine::Engine` is what everybody else calls). A second user of the crate would have to close
//! them again.
//!
//! It also writes every secret key it reads to `log::debug!`, in the clear. So AzMail installs no logger, and its
//! manifest takes the lines of that level out of a finished build and of every phone build, where the engine and its
//! logger are in the same program.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root { dir: "apps", min_files: 150 }, Root { dir: "libs", min_files: 250 }];

const NAMED: &str = "pgp-named";

const ALLOWED: &[Allow] = &[Allow::file("libs/mail-crypt/src/rpgp.rs", "the engine that wraps the library")];

/// `pgp::..`, `use pgp;`, `extern crate pgp`: not a field, a method or a string of that name.
fn named(t: &[Located]) -> Vec<usize> {
    let mut lines = Vec::new();
    for (i, x) in t.iter().enumerate() {
        if !x.tok.is_ident("pgp") {
            continue;
        }
        let path = t.get(i + 1).is_some_and(|n| n.tok.is_punct(':')) && t.get(i + 2).is_some_and(|n| n.tok.is_punct(':'));
        let before = i.checked_sub(1).and_then(|at| t.get(at)).and_then(|b| b.tok.ident());
        if path || matches!(before, Some("use" | "crate")) {
            lines.push(x.line);
        }
    }
    lines
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "the OpenPGP library is named in azlin-mail-crypt's engine only",
        roots: ROOTS,
        rules: vec![Rule::new(
            NAMED,
            named,
            &[
                "use pgp::composed::Message;",
                "let key = pgp::composed::SignedPublicKey::from_bytes(b);",
                "use pgp;",
                "extern crate pgp;",
                "let x = ::pgp::crypto::hash::HashAlgorithm::Md5;",
            ],
            &["let pgp = 1;", "let x = key.pgp;", "let name = \"pgp::x\";", "let x = rpgp::Rpgp;"],
        )],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn the_openpgp_library_is_named_in_one_file() {
    gate(ALLOWED).run();
}

#[test]
fn without_its_allowance_the_engine_is_a_finding() {
    let wrong = gate(&[]).check(&azul_srcgate::workspace()).unwrap_err();
    assert!(!wrong.is_empty() && wrong.iter().all(|w| w.starts_with("libs/mail-crypt/src/rpgp.rs:")), "{wrong:#?}");
}

const LOGGER: &str = "logger-installed";

/// Where opened keys are: the app, its logic, and the crate of the keys.
const KEY_ROOTS: &[Root] =
    &[Root { dir: "apps/mail", min_files: 60 }, Root { dir: "libs/mail-core", min_files: 20 }, Root { dir: "libs/mail-crypt", min_files: 20 }];

/// What puts a receiver behind the `log` or the `tracing` crate.
fn installs_a_logger(t: &[Located]) -> Vec<usize> {
    const NAMES: [&str; 12] = [
        "set_logger", "set_boxed_logger", "set_logger_racy", "set_global_default", "env_logger", "simplelog", "simple_logger", "fern", "flexi_logger",
        "android_logger", "oslog", "tracing_subscriber",
    ];
    t.iter().filter(|x| x.tok.ident().is_some_and(|name| NAMES.contains(&name))).map(|x| x.line).collect()
}

#[test]
fn azmail_installs_no_logger() {
    Gate {
        name: "AzMail installs no logger: the OpenPGP library writes opened secret keys to it",
        roots: KEY_ROOTS,
        rules: vec![Rule::new(
            LOGGER,
            installs_a_logger,
            &["log::set_logger(&LOUD);", "env_logger::init();", "tracing_subscriber::fmt().init();", "log::set_boxed_logger(Box::new(L));"],
            &["log::debug!(\"x\");", "let logger = 1;", "eprintln!(\"set_logger\");"],
        )],
        budget: Budget(&[]),
        orphans: Orphans::Ignore,
    }
    .run();
}

/// `(section, line)` of AzMail's manifest that keep the lines of that level out.
const CAPS: [(&str, &str); 2] = [
    ("[dependencies]", "log = { version = \"0.4\", default-features = false, features = [\"release_max_level_info\"] }"),
    (
        "[target.'cfg(any(target_os = \"android\", target_os = \"ios\"))'.dependencies]",
        "log = { version = \"0.4\", default-features = false, features = [\"max_level_info\"] }",
    ),
];

/// The caps the manifest `text` lacks, each in its own section.
fn missing_caps(text: &str) -> Vec<&'static str> {
    let has = |section: &str, line: &str| {
        text.split_once(&format!("\n{section}\n")).is_some_and(|(_, rest)| {
            rest.lines().take_while(|l| !l.starts_with('[')).any(|l| l.trim() == line)
        })
    };
    CAPS.iter().filter(|(section, line)| !has(section, line)).map(|(_, line)| *line).collect()
}

#[test]
fn the_lines_with_secret_keys_are_not_in_a_finished_azmail() {
    let text = std::fs::read_to_string(azul_srcgate::workspace().join("apps/mail/Cargo.toml")).expect("the manifest of AzMail");
    assert_eq!(missing_caps(&text), Vec::<&str>::new());
    // Turned round: a manifest without them, or with them in another place, is a finding.
    assert_eq!(missing_caps("\n[dependencies]\nserde = \"1\"\n").len(), 2);
    assert_eq!(missing_caps(&format!("\n[dev-dependencies]\n{}\n[dependencies]\n", CAPS[0].1)).len(), 2);
}

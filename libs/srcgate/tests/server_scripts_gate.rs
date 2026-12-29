//! Gate: a shell script that AzWorkspace runs on a server keeps its passwords to itself.
//!
//! The scripts are string literals. Every account of a server can read a file with the usual mode 0644, can read the arguments of a running
//! program in `/proc`, and can listen on port 8080 while the mail server is stopped. So a script begins with `umask 077`, a password is no
//! argument, and the owner of the port is asked before a sign-in.
//!
//! Not seen: a password in a variable with another name than those of [`SECRETS`], and a script that is put together from pieces in which the
//! first line is missing. The scripts themselves run in `mail_admin_test.rs` of azlin-workspace-core.

use azul_srcgate::{find::strings, Allow, Budget, Gate, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root { dir: "libs/workspace-core/src", min_files: 100 }, Root { dir: "apps/workspace/src", min_files: 100 }];

const OPEN_FILE: &str = "temporary-file-without-umask";
const OPENED: &str = "temporary-file-opened-to-others";
const ARGUMENT: &str = "password-as-an-argument";
const UNASKED: &str = "sign-in-without-a-look-at-the-port";

/// Shrinks only. Each one is a piece of a script that begins with `PRELUDE`, whose first line is `umask 077`.
const ALLOWED: &[Allow] = &[
    Allow::exactly("libs/workspace-core/src/server_files.rs", OPEN_FILE, 3, "pieces after PRELUDE"),
    Allow::exactly("libs/workspace-core/src/stalwart_doors.rs", OPEN_FILE, 1, "a piece of the step Configure, after its PRELUDE"),
    Allow::exactly("libs/workspace-core/src/stalwart_postmaster.rs", OPEN_FILE, 1, "a piece of the step Configure, after its PRELUDE"),
    Allow::exactly("libs/workspace-core/src/upgrade_run.rs", OPEN_FILE, 1, "LOCK, a piece after PRELUDE"),
];

/// The variables of the scripts that hold a password.
const SECRETS: [&str; 6] = ["PASSWORD", "SECRET", "PASS", "USERPASS", "PASS_WORD", "STALWART_PASSWORD"];
/// These run inside of the shell, so what they are given is in no list of processes. `admin_line` is a function of the scripts.
const INSIDE: [&str; 5] = ["printf", "echo", "[", "test", "admin_line"];

fn makes_a_file_before_the_umask(text: &str) -> bool {
    text.find("mktemp").is_some_and(|at| !text[..at].contains("umask 077") && !text[..at].contains("PRELUDE"))
}

/// `chmod 0755 "$TMP"`: the last digit of the mode is for everybody.
fn opens_a_temporary_file(text: &str) -> bool {
    text.lines().any(|line| {
        line.split_once("chmod ").is_some_and(|(_, rest)| {
            let mode = rest.split_whitespace().next().unwrap_or("");
            rest.contains("$TMP") && mode.bytes().all(|b| b.is_ascii_digit()) && !mode.ends_with('0')
        })
    })
}

/// The program that gets what stands at `at`: the first word of its command.
fn program(text: &str, at: usize) -> &str {
    let command = text[..at].rsplit(['\n', ';', '|', '&', '(', ')']).next().unwrap_or("");
    command.split_whitespace().find(|word| !["if", "elif", "while", "until", "then", "else", "do", "!", "{", "$SUDO"].contains(word)).unwrap_or("")
}

fn gives_a_password_to_a_program(text: &str) -> bool {
    SECRETS.iter().any(|name| {
        [format!("${name}"), format!("${{{name}")].iter().any(|used| {
            text.match_indices(used.as_str()).any(|(at, _)| {
                let ends = !text[at + used.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
                let to = program(text, at);
                // a variable that is set gets no program: `X="$PASSWORD"`
                ends && !to.is_empty() && !INSIDE.contains(&to) && !to.contains('=')
            })
        })
    })
}

fn signs_in_unasked(text: &str) -> bool {
    text.contains("curl ") && text.contains("-K \"$TMP/") && !text.contains("mail_server_listens")
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            OPEN_FILE,
            |t| strings(t, makes_a_file_before_the_umask),
            &["let s = \"set -eu\\nTMP=$(mktemp -d)\\n\";", "let s = \"TMP=$(mktemp -d)\\numask 077\\n\";"],
            &["let s = \"umask 077\\nTMP=$(mktemp -d)\\n\";", "let s = format!(\"{PRELUDE}TMP=$(mktemp -d)\\n\");", "let s = \"set -eu\\n\";"],
        ),
        Rule::new(
            OPENED,
            |t| strings(t, opens_a_temporary_file),
            &["let s = \"umask 077\\nTMP=$(mktemp -d)\\nchmod 0755 \\\"$TMP\\\"\\n\";", "let s = \"chmod 644 \\\"$TMP/plan\\\"\";"],
            &["let s = \"chmod 0700 \\\"$TMP\\\"\";", "let s = \"$SUDO chmod 0644 /etc/systemd/system/x.service\";"],
        ),
        Rule::new(
            ARGUMENT,
            |t| strings(t, gives_a_password_to_a_program),
            &[
                "let s = \"curl -s -u \\\"$USERPASS\\\" http://127.0.0.1\";",
                "let s = \"sed \\\"s/x/$PASSWORD/\\\" a > b\";",
                "let s = \"if true; then $SUDO tool --password \\\"${PASSWORD}\\\"; fi\";",
            ],
            &[
                "let s = \"printf '%s' \\\"$PASSWORD\\\" | $SUDO install -m 0600 /dev/stdin f\";",
                "let s = \"if [ -z \\\"$SECRET\\\" ]; then exit 1; fi\";",
                "let s = \"LOGIN=\\\"$NAME:$PASS\\\"\";",
                "let s = \"cp \\\"$PASSWORD_FILE\\\" x\";",
            ],
        ),
        Rule::new(
            UNASKED,
            |t| strings(t, signs_in_unasked),
            &["let s = \"curl -s -K \\\"$TMP/auth\\\" http://127.0.0.1:8080/jmap\";"],
            &["let s = \"mail_server_listens || exit 1\\ncurl -s -K \\\"$TMP/auth\\\" http://127.0.0.1:8080/jmap\";", "let s = \"curl -s http://127.0.0.1:8080/healthz/live\";"],
        ),
    ]
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate { name: "a script for a server keeps its passwords to itself", roots: ROOTS, rules: rules(), budget: Budget(allowed), orphans: Orphans::Ignore }
}

#[test]
fn the_scripts_keep_their_passwords_to_themselves() {
    gate(ALLOWED).run();
}

#[test]
fn without_the_list_its_places_are_findings() {
    let wrong = gate(&[]).check(&azul_srcgate::workspace()).unwrap_err();
    for place in ALLOWED {
        assert!(wrong.iter().any(|w| w.starts_with(place.file)), "{}: {wrong:#?}", place.file);
    }
}

//! ARCH27 RF10 (class K11): what azctl shows the operator - its progress lines, a failed run's
//! error, the error document the AzCtl GUI reads and keeps in its job log - carries no secret.
//! The rescue password (K11-2) is the command's document, never a progress line.

use super::out;
use super::providers::adapter::Rescue;
use super::test_io::Captured;

const JWT: &str = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJleHAiOjE3NjB9.c2lnbmF0dXJlLWJ5dGVz";
const PASSWORD: &str = "hunter2-rescue-pw";

fn leaks(text: &str) -> Vec<&'static str> {
    [JWT, "c2lnbmF0dXJl", PASSWORD, "s3cr3t-t0k3n", "QUJDREVGR0g"]
        .into_iter()
        .filter(|s| text.contains(s))
        .collect()
}

fn failing() -> anyhow::Error {
    anyhow::anyhow!(
        "libsql://azlin-trial.turso.io?authToken={JWT}: 401; offsite password: {PASSWORD}"
    )
    .context("sent Bearer s3cr3t-t0k3n to the token server")
}

/// The error document (`--json`, the AzCtl GUI's `Failure`) of an error that quotes a database
/// URL with its token, a password and a bearer: none of them is in it, and the rest of the text
/// is.
#[test]
fn k11_the_error_document_carries_no_secret() {
    let body = out::error_body(&failing()).error;
    assert!(leaks(&body.message).is_empty(), "{}", body.message);
    assert!(body.message.contains("<redacted>"), "{}", body.message);
    assert!(
        body.message.contains("azlin-trial.turso.io") && body.message.contains("401"),
        "the error still says what failed: {}",
        body.message
    );
    // a run that stopped halfway: its steps and its next command too
    let mut p = out::Progress::new();
    p.did(format!("stored token={JWT}"));
    p.next(format!("azctl secrets set trial/x password={PASSWORD}"));
    let body = out::error_body(&p.fail(failing())).error;
    let all = format!("{} {:?} {:?}", body.message, body.completed, body.next);
    assert_eq!(body.completed.len(), 1, "{all}");
    assert!(leaks(&all).is_empty(), "{all}");
}

/// A progress line and the text error of a failed run (stderr, what the CLI and the GUI's log
/// show) go through the scrubber: in text mode and under `--json` alike.
#[test]
fn k11_progress_lines_and_a_failed_runs_error_carry_no_secret() {
    for json in [false, true] {
        let (stdout, stderr) = (Captured::default(), Captured::default());
        let (_run, _entered) = crate::ctx::begin(crate::Io::new(stdout.clone(), stderr.clone()));
        out::set_json(json);
        out::say_line(&format!(
            "probe {JWT} answered; seed = \"base64:QUJDREVGR0g=\""
        ));
        out::say_line("node n1 at 95.216.1.2 is up");
        let code = crate::ctx::block_on(async { Err::<i32, _>(failing()) });
        assert_eq!(code, 1);
        let said = format!("{}{}", stdout.text(), stderr.text());
        assert!(leaks(&said).is_empty(), "json {json}: {said}");
        assert!(
            said.contains("95.216.1.2") && said.contains("probe <jwt> answered"),
            "json {json}: the lines are still said: {said}"
        );
        assert!(said.contains("error: "), "json {json}: {said}");
    }
}

/// The action document `node rescue` ends with, as it prints it: the result is the rescue
/// system's answer (REVIEW28 WO-6).
fn printed_rescue(ip: &str, rescue: &Rescue) {
    let mut a = out::Action::destructive(
        "node rescue",
        false,
        "Boot n3 into the provider's rescue system",
        crate::ctl::target::Targets::one(crate::ctl::target::Target::own(
            crate::ctl::target::TargetKind::Server,
            "server #2345003",
        )),
    );
    a.finish(super::fleet::rescue_doc(ip, rescue));
    out::emit(&a, |a| super::fleet::rescue_text(&a.result)).unwrap();
}

/// ARCH27 K11-2: `node rescue` handed the one-time root password over as a progress line. It is
/// the command's document: under `--json` the `result.password` field on stdout and nothing of it
/// on stderr (the GUI's job log); `Debug` of the provider's answer never shows it.
#[test]
fn k11_2_the_rescue_password_is_the_documents_never_a_progress_line() {
    let rescue = Rescue {
        password: PASSWORD.into(),
        host_keys: Vec::new(),
    };
    assert!(!format!("{rescue:?}").contains(PASSWORD), "{rescue:?}");
    let (stdout, stderr) = (Captured::default(), Captured::default());
    let (_run, _entered) = crate::ctx::begin(crate::Io::new(stdout.clone(), stderr.clone()));
    out::set_json(true);
    printed_rescue("203.0.113.12", &rescue);
    let doc: serde_json::Value = serde_json::from_str(stdout.text().trim()).unwrap();
    assert_eq!(doc["result"]["password"], PASSWORD, "{doc}");
    assert_eq!(doc["result"]["ip"], "203.0.113.12", "{doc}");
    assert!(!stderr.text().contains(PASSWORD), "{}", stderr.text());
    // the SSH key alone: no password in the document
    let stdout = Captured::default();
    let (_run, _entered) = crate::ctx::begin(crate::Io::new(stdout.clone(), std::io::sink()));
    out::set_json(true);
    printed_rescue("203.0.113.12", &Rescue::default());
    let doc: serde_json::Value = serde_json::from_str(stdout.text().trim()).unwrap();
    assert!(doc["result"]["password"].is_null(), "{doc}");
}

const NEVER: &str = "k11-never-in-a-debug";

/// ARCH27 RF10 (PATTERN alerts.rs:24-29, servers.rs:90-107, the Workers' inputs, the dev state):
/// the alert hooks, an IPMI password, the Workers' keys and a node's admin token were plain
/// fields under a derived `Debug`. None shows now; the dev state file still keeps the token.
#[test]
fn k11_structs_that_hold_secrets_show_none_in_their_debug() {
    let channels = super::alerts::Channels {
        discord: Some(format!("https://discord.com/api/webhooks/1/{NEVER}").into()),
        webhook: Some(format!("https://ntfy.example/{NEVER}").into()),
        second: None,
        ping: Some(format!("https://hc-ping.com/{NEVER}").into()),
    };
    let spec = super::servers::AddSpec {
        name: "n9".into(),
        ipmi_password: Some(NEVER.into()),
        ..Default::default()
    };
    let inputs = super::devworkers::Inputs {
        control_token: NEVER.into(),
        watcher_token: NEVER.into(),
        token_master: NEVER.into(),
        issuer_keys: NEVER.into(),
        webhook_secret: NEVER.into(),
        cash: Some((NEVER.into(), "{}".into())),
        acme: Some((NEVER.into(), NEVER.into())),
        apps_db_token: NEVER.into(),
        ..Default::default()
    };
    let node = super::dev::DevNode {
        name: "n1".into(),
        admin_token: NEVER.into(),
        admin_token_next: Some(NEVER.into()),
        ..Default::default()
    };
    let shown = format!("{channels:?} {spec:?} {inputs:?} {node:?}");
    assert!(!shown.contains(NEVER), "{shown}");
    assert!(shown.contains("n1") && shown.contains("n9"), "{shown}");
    let saved = serde_json::to_string(&node).unwrap();
    assert!(
        saved.contains(NEVER),
        "the dev state keeps the token: {saved}"
    );
    let back: super::dev::DevNode = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.admin_token.expose(), NEVER);
}

/// A secret given on the command line (`--secret-key`, `--token`, `--ipmi-password`) sat in the
/// parsed command, whose `Debug` showed it. It is a `Secret` there now.
#[test]
fn k11_a_secret_on_the_command_line_never_shows_in_the_parsed_commands_debug() {
    use clap::Parser;
    let cli = super::Cli::try_parse_from([
        "azctl",
        "block",
        "remote-set",
        "--block",
        "b2",
        "--endpoint",
        "https://s3.example.net",
        "--bucket",
        "overflow",
        "--access-key",
        "AKIDEXAMPLE",
        "--secret-key",
        NEVER,
    ])
    .unwrap();
    let shown = format!("{cli:?}");
    assert!(!shown.contains(NEVER), "{shown}");
    assert!(shown.contains("AKIDEXAMPLE"), "{shown}");
}

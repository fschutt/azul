//! From the screen to a running job: a secret is typed into the form of the page Secrets, kept by the real library with its keys in
//! the keyring, and an azci without a keyring of its own runs a job that names it. It gets the value through this program
//! (`AzWorkspace ci-secrets`). Then the secret is replaced, made anew and deleted, and the runs are read back as the Runs tab
//! reads them.
//!
//! It needs two built programs, so it runs only where `scripts/ci/workspace_ci_secrets.sh` names them.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{path::PathBuf, process::Command};

use azul_storage::testing::TempDir;
use azul_storage_azul::azul_keyring::AppKeyrings;
use azworkspace_core::{limits::Limits, runners_sample::sample_with_runners, runs::RunsBackend, secret_stores_library::KEYRING_SERVICE};

use super::*;
use crate::{ws::Services, ws_actions::Act, ws_e2e::press, ws_runs_real::AzciRuns};

/// The answer of `azci run --attach`: whether the job passed, and all it said.
fn job(azci: &str, home: &Path, options: &[&str], command: &str) -> (bool, String) {
    job_with(azci, home, options, command, "yes")
}

/// `person`: what the stand-in at the terminal does (`ws_ci_ask.rs`).
fn job_with(azci: &str, home: &Path, options: &[&str], command: &str, person: &str) -> (bool, String) {
    let checkout = home.join("checkout");
    std::fs::create_dir_all(&checkout).expect("a folder to run in");
    assert!(Command::new("git").args(["init", "-q"]).current_dir(&checkout).status().expect("git starts").success(), "azci runs in a checkout only");
    let done = Command::new(azci)
        .arg("run")
        .args(options)
        .args(["--attach", "--", command])
        .current_dir(&checkout)
        .env("HOME", home)
        .env("AZCI_HOME", home.join("azci"))
        .env("AZWORKSPACE_TEST_PERSON", person)
        .output()
        .expect("azci starts");
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

fn save(ws: &mut Ws, scope: ScopeKind, target: &str, value: &str) {
    press(ws, Act::Secrets(SecretsAct::Sheet(SecretSheet::New)));
    press(ws, Act::Secrets(SecretsAct::PickScope(scope)));
    ws.drafts.secrets.set(SecretField::Name, "DEPLOY_TOKEN");
    ws.drafts.secrets.set(SecretField::Target, target);
    ws.drafts.secrets.set(SecretField::Value, value);
    press(ws, Act::Secrets(SecretsAct::Save));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-kept-saved"), "{:?}", ws.notice);
}

#[test]
fn a_secret_typed_into_the_window_reaches_a_job_of_azci_and_goes_when_it_is_deleted() {
    let (Ok(azci), Ok(program)) = (std::env::var("AZWORKSPACE_TEST_AZCI"), std::env::var("AZWORKSPACE_TEST_PROGRAM")) else {
        leave_out(Needs::BuiltPrograms, "AZWORKSPACE_TEST_AZCI and AZWORKSPACE_TEST_PROGRAM name no programs");
        return;
    };
    let dir = TempDir::new("secrets-job");
    let home = dir.path().canonicalize().expect("a folder");
    let root = home.join("azci/node");
    read_test_switches();
    let keyring = AppKeyrings::opened_in(KEYRING_SERVICE, "a test").user();
    let mut ws = Ws::with(home.join("workspace"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.services.secrets = SecretServices::real_in(root.clone(), keyring);
    // nobody sits at the window of this test
    ws.proof.given();
    press(&mut ws, Act::Secrets(SecretsAct::Reload));
    assert_eq!(ws.secrets_ui.view.keyring, None, "the keyring of the test answers");

    let show = r#"printf 'length %s\n' "${#DEPLOY_TOKEN}"; echo "it is $DEPLOY_TOKEN""#;
    save(&mut ws, ScopeKind::Org, "", "for-everything-1");
    save(&mut ws, ScopeKind::Repo, "me/shop", "for-the-shop-only-22");
    // each change notes the program that made it, which is this test: the real one has to answer
    let program = PathBuf::from(program);
    let the_real_one_answers = || azci::keeper::note(&root, &program).expect("the note");
    the_real_one_answers();

    let (passed, said) = job_with(&azci, &home, &["--secret", "DEPLOY_TOKEN"], show, "away");
    assert!(!passed && said.contains("nobody is there") && !said.contains("length"), "nobody showed himself: {said}");
    let (passed, said) = job(&azci, &home, &["--secret", "DEPLOY_TOKEN"], show);
    assert!(passed && said.contains("length 16") && said.contains("it is ***") && !said.contains("for-everything-1"), "{said}");
    let (passed, said) = job(&azci, &home, &["--secret", "DEPLOY_TOKEN", "--repo", "me/shop"], show);
    assert!(passed && said.contains("length 20"), "the narrowest scope wins: {said}");
    let (passed, said) = job(&azci, &home, &[], show);
    assert!(passed && said.contains("length 0"), "a job that names none gets none: {said}");

    // a new random value has forty characters
    let shop = ws.secrets_ui.view.secrets.iter().find(|s| s.scope.kind == ScopeKind::Repo).cloned().expect("the secret");
    let key = SecretKey { store: ws.secrets_ui.view.active.clone(), scope: shop.scope, name: shop.name };
    press(&mut ws, Act::Secrets(SecretsAct::Rotate(key)));
    the_real_one_answers();
    let (passed, said) = job(&azci, &home, &["--secret", "DEPLOY_TOKEN", "--repo", "me/shop"], show);
    assert!(passed && said.contains("length 40"), "{said}");

    // both are deleted: the job is refused
    for info in ws.secrets_ui.view.secrets.clone() {
        let key = SecretKey { store: ws.secrets_ui.view.active.clone(), scope: info.scope, name: info.name };
        press(&mut ws, Act::Secrets(SecretsAct::AskDelete(key)));
        press(&mut ws, Act::Secrets(SecretsAct::DeleteSecret));
    }
    assert!(ws.secrets_ui.view.secrets.is_empty(), "{:?}", ws.secrets_ui.view.secrets);
    the_real_one_answers();
    let (passed, said) = job(&azci, &home, &["--secret", "DEPLOY_TOKEN"], show);
    assert!(!passed && said.contains("there is no secret DEPLOY_TOKEN"), "{said}");

    // the Runs tab lists the jobs, and no log holds a value
    let runs = AzciRuns::at(home.join("azci"));
    let listed = runs.runs(20).expect("the runs");
    assert_eq!(listed.len(), 4, "{listed:?}");
    for run in &listed {
        let log = runs.log(&run.code, 4096).expect("a log");
        assert!(log.contains("length") && !log.contains("for-everything-1") && !log.contains("for-the-shop-only-22"), "{log}");
    }
    // and nothing in the folders holds one in the clear
    let mut folders = vec![home.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder").flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if entry.metadata().is_ok_and(|m| m.is_file() && m.len() < 4 << 20) {
                let bytes = std::fs::read(&path).unwrap_or_default();
                assert!(!bytes.windows(16).any(|w| w == b"for-everything-1"), "{} holds the value", path.display());
            }
        }
    }
}

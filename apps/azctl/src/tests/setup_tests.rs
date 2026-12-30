//! The Setup page without a window: the checklist's order and words, each line's state read from
//! the setup status, the sub-pages and their screens, how a typed secret reaches azctl, the
//! typed calls' arguments.

use super::calls::{SetupBody, SetupCall};
use super::*;
use crate::l10n::{in_english, t};
use crate::pages::{Filters, Page};

fn status(f: impl FnOnce(&mut azctl::api::SetupDoc)) -> azctl::api::SetupDoc {
    let mut d = azctl::api::SetupDoc {
        env: "trial".to_string(),
        ..azctl::api::SetupDoc::default()
    };
    f(&mut d);
    d
}

#[test]
fn the_checklist_runs_in_the_order_a_new_environment_is_set_up() {
    let ids: Vec<&str> = steps().iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        vec![
            "control",
            "tables",
            "store",
            "secrets",
            "map-key",
            "release-keys",
            "hardware",
            "image",
            "boot-media",
            "first-server",
            "disk-tests",
            "map",
            "certificates",
            "cloud",
            "dns",
            "prices",
            "payments",
            "alerts",
            "backups",
            "restore-drill",
            "encryption",
            "vouchers",
        ]
    );
}

/// The owner: payments are set up before customers come, so the checklist counts them.
#[test]
fn payments_are_required_before_going_live_and_vouchers_are_not() {
    let all = steps();
    let required = |id: &str| all.iter().find(|s| s.id == id).map(|s| s.required);
    assert_eq!(required("payments"), Some(true));
    assert_eq!(required("alerts"), Some(true));
    assert_eq!(required("encryption"), Some(true));
    assert_eq!(required("vouchers"), Some(false));
}

#[test]
fn every_sub_page_is_a_screen_and_every_line_opens_one_that_exists() {
    let names: Vec<&str> = SECTIONS.iter().map(|s| s.name).collect();
    assert_eq!(names[0], "checklist");
    let screens: Vec<&str> = screens().iter().map(|s| s.id).collect();
    assert_eq!(&names[1..], screens.as_slice(), "one screen per sub-page, in order");
    for st in steps() {
        if let Opens::Screen(id) = st.opens {
            assert!(section_of(id).is_some(), "{} opens {id}, no sub-page", st.id);
        }
    }
    assert_eq!(Page::Setup.sections(), &SECTIONS[..]);
    assert_eq!(Page::named("setup"), Some(Page::Setup));
}

#[test]
fn every_line_and_every_change_has_words_and_a_tooltip() {
    let _words = in_english();
    for st in steps() {
        assert_ne!(t(st.title), st.title, "{} has no name", st.id);
        let help = t(st.help);
        assert_ne!(help, st.help, "{} has no tooltip", st.id);
        // a tooltip is a label, and a label has no full stop (apps/DESLOP.md, section 3)
        assert!(!help.ends_with('.'), "{}: {help}", st.id);
    }
    for sc in screens() {
        for a in sc.actions {
            assert!(a.label.starts_with("setup "), "{}", a.label);
            assert_ne!(crate::ui::action_words(a.label), a.label, "{} has no words", a.label);
        }
    }
}

#[test]
fn the_control_database_is_done_once_it_answers_with_a_token() {
    let _words = in_english();
    assert_eq!(control_status(None).state, StepState::Unknown);
    let none = status(|_| {});
    assert_eq!(control_status(Some(&none)).state, StepState::ToDo);
    let unreachable = status(|d| {
        d.control.url = Some("libsql://db.example.turso.io".to_string());
        d.control.token = true;
        d.control.reachable = Some(false);
        d.control.problem = Some("connection refused".to_string());
    });
    let st = control_status(Some(&unreachable));
    assert_eq!(st.state, StepState::ToDo);
    assert!(st.detail.contains("connection refused"), "{}", st.detail);
    let ok = status(|d| {
        d.control.url = Some("libsql://db.example.turso.io".to_string());
        d.control.token = true;
        d.control.reachable = Some(true);
    });
    assert_eq!(control_status(Some(&ok)).state, StepState::Done);
}

#[test]
fn the_tables_wait_for_the_database_and_are_done_when_nothing_is_missing() {
    let _words = crate::l10n::in_english();
    let none = status(|_| {});
    assert_eq!(tables_status(Some(&none)).state, StepState::Waits);
    let empty = status(|d| {
        d.control.reachable = Some(true);
        d.control.tables = Some(false);
    });
    assert_eq!(tables_status(Some(&empty)).state, StepState::ToDo);
    let ready = status(|d| {
        d.control.reachable = Some(true);
        d.control.tables = Some(true);
    });
    assert_eq!(tables_status(Some(&ready)).state, StepState::Done);
}

#[test]
fn the_secrets_store_is_done_only_with_a_key_here_and_the_recovery_key_kept() {
    let _words = crate::l10n::in_english();
    let none = status(|_| {});
    assert_eq!(store_status(Some(&none), None).state, StepState::ToDo);
    let made = status(|d| {
        d.secrets.repo = Some("/home/op/azlin-secrets".to_string());
        d.secrets.identity = true;
        d.secrets.recipients = 1;
    });
    assert_eq!(store_status(Some(&made), None).state, StepState::ToDo, "the recovery key not confirmed");
    assert_eq!(store_status(Some(&made), Some("2026-10-24")).state, StepState::Done);
    let foreign = status(|d| {
        d.secrets.repo = Some("git@example.com:secrets.git".to_string());
        d.secrets.recipients = 2;
    });
    assert_eq!(store_status(Some(&foreign), Some("2026-10-24")).state, StepState::ToDo, "no key here");
}

#[test]
fn how_many_required_steps_are_done_counts_only_the_required_ones() {
    let all = steps();
    let mut states: Vec<StepStatus> = all.iter().map(|_| StepStatus::unknown("")).collect();
    for (st, x) in all.iter().zip(states.iter_mut()) {
        if st.id == "control" || st.id == "vouchers" {
            *x = StepStatus::done("");
        }
    }
    let (done, required) = progress(&all, &states);
    assert_eq!(done, 1, "vouchers are not required");
    assert_eq!(required, all.iter().filter(|s| s.required).count());
}

#[test]
fn a_typed_secret_reaches_azctl_as_the_runs_variable_and_only_for_its_own_change() {
    let mut forms = SetupForms::default();
    forms.set("control.token", "s3cret-token");
    let with = vars_for(&forms, "setup connect");
    assert_eq!(with, vec![(azctl::api::SECRET_VAR.to_string(), "s3cret-token".to_string())]);
    assert!(vars_for(&forms, "setup schema-apply").is_empty(), "a change without a secret gets none");
    forms.clear("control.token");
    assert!(vars_for(&forms, "setup connect").is_empty(), "an empty field hands nothing over");
}

#[test]
fn the_setup_page_fetches_its_status_and_each_lines_sources_once() {
    let f = Filters::default();
    let v = fetches(&f);
    assert_eq!(v[0].key, STATUS_KEY);
    let mut keys: Vec<&str> = v.iter().map(|x| x.key.as_str()).collect();
    let n = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), n, "a slot fetched twice");
    assert!(keys.contains(&"images"), "{keys:?}");
}

#[test]
fn the_setup_status_is_a_typed_call_and_its_arguments_read_back() {
    let args = vec!["setup".to_string(), "status".to_string()];
    let call = crate::runner::Call::of_args(&args).expect("typed");
    assert_eq!(call, crate::runner::Call::Setup(SetupCall::Status));
    assert_eq!(call.args(), args);
    assert_eq!(call.command(), "setup status");
    let doc = serde_json::json!({"env": "trial", "control": {"url": "libsql://x.turso.io", "token": true}});
    match calls::read_body("setup status", doc) {
        Ok(SetupBody::Status(d)) => assert_eq!(d.control.url.as_deref(), Some("libsql://x.turso.io")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_local_test_environment_lists_only_the_steps_it_sets_up_itself() {
    assert!(sets_itself_up("dev"));
    for env in ["trial", "live", "staging"] {
        assert!(!sets_itself_up(env));
        assert_eq!(steps_of(env).len(), steps().len(), "{env}: every line");
    }
    let local: Vec<&str> = steps_of("dev").iter().map(|st| st.id).collect();
    assert_eq!(local.len(), LOCAL_STEPS.len());
    for id in LOCAL_STEPS {
        assert!(local.contains(&id), "{id}");
        assert!(steps().iter().any(|st| st.id == id), "{id} is a line of the checklist");
    }
    for real in ["hardware", "image", "boot-media", "certificates", "cloud", "dns", "release-keys"] {
        assert!(!local.contains(&real), "{real} is for real servers");
    }
}

#[test]
fn the_local_environments_store_needs_no_recovery_key_kept() {
    let _words = crate::l10n::in_english();
    // its own test identity opens it: there is nothing for a person to keep
    let local = azctl::api::SetupDoc {
        env: "dev".to_string(),
        ..status(|d| {
            d.secrets.repo = Some("/tmp/stack/secrets".to_string());
            d.secrets.identity = true;
            d.secrets.recipients = 1;
        })
    };
    assert_eq!(store_status(Some(&local), None).state, StepState::Done);
    let empty = azctl::api::SetupDoc {
        env: "dev".to_string(),
        ..status(|_| {})
    };
    assert_eq!(store_status(Some(&empty), None).state, StepState::ToDo, "before the stack made it");
}

/// A key store in memory that counts how often its owner is asked to unlock the signing keys.
#[derive(Default)]
struct CountingKeys {
    items: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    confirms: std::sync::atomic::AtomicUsize,
}

impl azctl::api::KeyStore for CountingKeys {
    fn get(&self, name: &str) -> Option<String> {
        self.items.lock().unwrap().get(name).cloned()
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.items.lock().unwrap().insert(name.to_string(), value.to_string());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.items.lock().unwrap().remove(name);
        Ok(())
    }
    fn confirm(&self, _reason: &str) -> Result<(), String> {
        self.confirms.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

/// The owner: Touch ID only when an action needs it. What the Setup page and every one of its
/// screens read (the setup status, the encryption checks, the release keys, the hardware types,
/// the silences, the images, the map, the prices) never unlocks a signing key.
#[test]
fn the_setup_pages_reads_never_unlock_a_signing_key() {
    setup_reads_unlock_nothing("http://127.0.0.1:9", "unreachable");
}

#[path = "answering_db.rs"]
mod answering_db;

/// TESTREVIEW27 setup_tests.rs:269: the same reads against a control database that answers
/// every statement: a read that unlocks a key after its query succeeded (which the unreachable
/// database never let a read reach) fails here.
#[test]
fn reads_never_unlock_against_a_live_local_db() {
    let (url, answered) = answering_db::start();
    setup_reads_unlock_nothing(&url, "answering");
    assert!(
        answered.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "no read reached the database"
    );
}

/// Runs every read of the Setup page's screens against the control database at `turso`, with
/// the signing keys locked, and fails on the first that unlocks one.
fn setup_reads_unlock_nothing(turso: &str, tag: &str) {
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("azctl-setup-reads-{tag}-{}", std::process::id()));
    let at = |p: &str| dir.join(p).display().to_string();
    let vars = [
        ("HOME", at("home")),
        ("AZLIN_CONFIG_DIR", at("config")),
        ("AZLIN_DEV_STATE", at("dev")),
        ("AZLIN_TURSO_URL", turso.to_string()),
    ];
    let store = Arc::new(CountingKeys::default());
    let keys = Arc::new(azctl::api::Keyring::new(store.clone()));
    keys.set("trial/turso-token", "a token").unwrap();
    keys.set("trial/token-master", "g1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=").unwrap();
    // the third part names the root key of the cluster; without it this is no map key, and nothing would be locked
    let map_key = format!("g0:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=:{}", "07".repeat(48));
    keys.set("trial/map-key", &map_key).unwrap();
    keys.set("trial/jwt-seed", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    keys.lock();
    let mut reads: Vec<Vec<String>> = Vec::new();
    for i in 0..SECTIONS.len() {
        let f = Filters { setup_tab: i, ..Filters::default() };
        for x in fetches(&f) {
            if !reads.contains(&x.args) {
                reads.push(x.args);
            }
        }
    }
    assert!(reads.iter().any(|a| a == &["setup", "status"]), "{reads:?}");
    for args in &reads {
        let mut io = azctl::Io::new(std::io::sink(), std::io::sink()).with_keyring(keys.clone());
        for (k, v) in &vars {
            io = io.with_var(*k, v);
        }
        match crate::runner::Call::of_args(args) {
            Some(crate::runner::Call::Setup(call)) => {
                let _ = call.run(io, Some("trial"));
            }
            _ => {
                let mut cli: Vec<String> = ["--json", "--env", "trial"].iter().map(|s| (*s).to_string()).collect();
                cli.extend(args.iter().cloned());
                azctl::run(cli, io);
            }
        }
        assert_eq!(
            store.confirms.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "{args:?} unlocked a signing key"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

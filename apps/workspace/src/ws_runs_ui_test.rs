use std::{path::PathBuf, sync::Arc};

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{limits::Limits, runners_sample::sample_with_runners, runs_fake::FakeRuns};

use super::*;
use crate::{has_id, ws::Services, ws_e2e::press, ws_nav::Section};

fn manager(runs: FakeRuns) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut services = Services::sample();
    services.backends.runs = Arc::new(runs);
    m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), services, None);
    m.ws.open_section(Section::Runners);
    m.ws.tab = 1;
    m
}

fn app() -> RefAny {
    RefAny::new(())
}

#[test]
fn a_desktop_shows_the_runs_the_jobs_and_the_log_side_by_side() {
    let _words = crate::l10n::in_english();
    let mut m = manager(FakeRuns::sample(1_800_000_000));
    crate::ws_runs::look_now(&mut m.ws);
    let dom = page(&m, &app());
    for id in ["workspace-runs-list", "workspace-run-0", "workspace-run-4", "workspace-run-jobs", "workspace-run-job-3", "workspace-run-job-why-3", "workspace-run-step-2", "workspace-run-reason", "workspace-run-log"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-run-back") && !has_id(&dom, "workspace-run-stop"), "the open run has ended");
    press(&mut m.ws, Act::Runs(RunsAct::OpenRun("84a-he6g-uqu".to_string())));
    assert!(has_id(&page(&m, &app()), "workspace-run-stop"));
    press(&mut m.ws, Act::Runs(RunsAct::OpenRun("t4b-6pme-c9w".to_string())));
    assert!(!has_id(&page(&m, &app()), "workspace-run-jobs"), "one command has no list of jobs");
}

#[test]
fn a_phone_shows_the_list_and_then_the_run_with_a_way_back() {
    let _words = crate::l10n::in_english();
    let mut m = manager(FakeRuns::sample(1_800_000_000));
    m.ws.set_phone(true);
    crate::ws_runs::look_now(&mut m.ws);
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-runs-list") && !has_id(&dom, "workspace-run-detail"));
    press(&mut m.ws, Act::Runs(RunsAct::OpenRun("k7m-q2xw-9bn".to_string())));
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-run-detail") && has_id(&dom, "workspace-run-back") && !has_id(&dom, "workspace-runs-list"));
}

#[test]
fn without_runs_the_page_says_so_and_shows_the_command_that_starts_one() {
    let _words = crate::l10n::in_english();
    let mut m = manager(FakeRuns::new());
    assert!(!has_id(&page(&m, &app()), "workspace-runs-command"), "nothing is said before the first look");
    crate::ws_runs::look_now(&mut m.ws);
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-runs-empty") && has_id(&dom, "workspace-runs-command"));
}

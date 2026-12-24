use azul_appkit::azlin_config::AzlinConfig;

use super::*;
use crate::{has_id, ws_e2e::{press, scene}};

fn manager(name: &str) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    scene(&mut m.ws, name).expect("a scene");
    m
}

fn has(m: &Manager, id: &str) -> bool {
    has_id(&page(m, &RefAny::new(())), id)
}

#[test]
fn a_desktop_shows_the_workflows_beside_the_jobs_and_the_steps_of_one() {
    let _words = crate::l10n::in_english();
    let mut m = manager("ci-jobs");
    for id in ["workspace-ci-open-repository", "workspace-ci-open-file", "workspace-ci-flow-0", "workspace-ci-flow-2", "workspace-ci-jobs", "workspace-ci-job-3"] {
        assert!(has(&m, id), "{id}");
    }
    assert!(!has(&m, "workspace-ci-steps") && !has(&m, "workspace-ci-back"));
    assert!(has(&m, "workspace-ci-run") && !has(&m, "workspace-ci-install"));
    assert!(has(&manager("ci-jobs-file"), "workspace-ci-install"), "a computer without azci is told where it comes from");
    press(&mut m.ws, Act::Ci(CiAct::Job("test".to_string())));
    assert!(has(&m, "workspace-ci-steps"));
    press(&mut m.ws, Act::Ci(CiAct::Job("test".to_string())));
    assert!(!has(&m, "workspace-ci-steps"));
}

#[test]
fn a_phone_shows_the_workflows_and_then_the_jobs_with_a_way_back() {
    let _words = crate::l10n::in_english();
    let mut m = manager("ci-jobs");
    m.ws.set_phone(true);
    assert!(has(&m, "workspace-ci-back") && !has(&m, "workspace-ci-flows"));
    press(&mut m.ws, Act::Ci(CiAct::CloseFlow));
    assert!(has(&m, "workspace-ci-flows") && !has(&m, "workspace-ci-detail"));
}

#[test]
fn a_folder_without_workflows_says_so_and_the_last_ones_are_offered() {
    let _words = crate::l10n::in_english();
    assert!(has(&manager("ci-jobs-none"), "workspace-ci-not-opened"));
    let m = manager("ci-jobs-last");
    assert!(has(&m, "workspace-ci-last-1") && !has(&m, "workspace-ci-close"));
}

#[test]
fn a_repository_on_a_server_has_the_switch_for_its_results() {
    let _words = crate::l10n::in_english();
    let mut m = manager("ci-jobs");
    let ids = ["workspace-ci-results", "workspace-ci-results-not-read"];
    assert!(!ids.iter().any(|id| has(&m, id)), "the repository of the scene is on no server");
    m.ws.ci_ui.results = Results::At { host: "github.com".to_string(), switch: azci::workflows_view::Switch::Off };
    assert!(has(&m, ids[0]));
    m.ws.ci_ui.results = Results::NotRead("no permission".to_string());
    assert!(!has(&m, ids[0]) && has(&m, ids[1]));
}

#[test]
fn every_reason_has_words() {
    let _words = crate::l10n::in_english();
    let name = || "xcodebuild".to_string();
    let causes = [
        Cause::System(Os::Unknown),
        Cause::Native(name()),
        Cause::NoTool(name()),
        Cause::MadeUp,
        Cause::LineBreak(name()),
        Cause::Container,
        Cause::Services,
        Cause::NotRead(name()),
        Cause::Packages(vec![name(), "ld".to_string()]),
        Cause::Secret(name()),
        Cause::Context(name()),
        Cause::Network(name()),
        Cause::Closed { program: name(), hosts: "example.org".to_string() },
        Cause::Artifact(name()),
        Cause::Output(name()),
    ];
    for cause in causes {
        let (_, words) = place_line(&Place::Nowhere(Why::Needs(cause.clone())));
        assert!(words.starts_with("Cannot run: ") && !words.contains("azworkspace-") && !words.contains('$'), "{cause:?}: {words}");
    }
}

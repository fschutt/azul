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

/// A repository that nobody has added, with this azci.json on its main branch.
fn proposal(azci: &str) -> Proposal {
    Proposal::first("github.com/alice/shop", Holds::Network, "main", &"a".repeat(40), Some(azci)).expect("an azci.json")
}

#[test]
fn what_the_main_branch_opens_is_on_a_card_and_allow_is_the_button_of_the_page() {
    let _words = crate::l10n::in_english();
    let mut m = manager("ci-jobs");
    let ids = ["workspace-ci-allow", "workspace-ci-allow-lines", "workspace-ci-allow-button"];
    assert!(!ids.iter().any(|id| has(&m, id)));
    m.ws.ci_ui.approving = Approving::Waits(Box::new(proposal(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": ["ziglang.org"]}}}}"#)));
    assert!(ids.iter().all(|id| has(&m, id)) && has(&m, "workspace-ci-run"), "a run goes on with the lines of before");
    m.ws.ci_ui.allowing = Allowing::Failed("the machine does not answer".to_string());
    assert!(has(&m, "workspace-ci-allow-failed") && has(&m, "workspace-ci-allow-button"));
    m.ws.ci_ui.approving = Approving::NotKnown("no way to the server".to_string());
    assert!(has(&m, "workspace-ci-allow-not-known") && !has(&m, "workspace-ci-allow"));
}

#[test]
fn the_question_names_the_one_new_host() {
    let _words = crate::l10n::in_english();
    let first = proposal(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": ["ziglang.org"]}}}}"#);
    assert_eq!(question(&first), "Allow this repository?");
    let mut later = first.clone();
    later.was = Some(azci::workflows_view::Approval::of("github.com/alice/shop", "main", &"b".repeat(40), None).expect("an approval"));
    assert_eq!(question(&later).replace(['\u{2068}', '\u{2069}'], ""), "Allow ziglang.org?");
    let mut two = later.clone();
    two.freed.insert("NPM_TOKEN".to_string());
    assert!(question(&two).contains('2'));
}

#[test]
fn every_line_that_opens_something_has_words() {
    let _words = crate::l10n::in_english();
    let text = r#"{
        "version": 1,
        "network": {
            "jobs": {"ci.yml": {"free": "any", "test": ["ziglang.org", {"host": "old.example.com", "tls": "classical"}], "lint": ["ziglang.org"]}},
            "commands": ["crates.io"],
            "redirects": {"downloads.example.com": "https://my-worker.example.com/files"},
            "github": "github"
        },
        "secrets": {
            "from": {"NPM_TOKEN": {"vault": "team", "path": "NPM_TOKEN"}},
            "may_go_to": {"NPM_TOKEN": ["registry.npmjs.org"]},
            "in_job": ["GPG_KEY"],
            "branches": ["release/*"]
        },
        "pages": {"deploy": {"site": "docs.example.com", "auth": {"secret": "AZPAGES_KEY"}, "as": "ask"}},
        "native": {"cpus": 6, "memory": 7},
        "pass_without": [{"step": "Publish to npm"}],
        "commit_status": true
    }"#;
    let proposal = proposal(text);
    assert!(proposal.new.len() >= 10, "{:?}", proposal.new);
    let lines: Vec<String> = lines_of(&proposal.new).iter().map(|line| say(line).replace(['\u{2068}', '\u{2069}'], "")).collect();
    for words in &lines {
        assert!(!words.is_empty() && !words.contains("azworkspace-") && !words.contains('$'), "{words}");
    }
    for wanted in ["Reach any public host from free (ci.yml), in jobs without a secret", "Reach ziglang.org from lint, test (ci.yml)", "Reach old.example.com from test (ci.yml), also without post-quantum encryption", "Reach crates.io from commands started by hand"] {
        assert!(lines.iter().any(|line| line.contains(wanted)), "{wanted}: {lines:?}");
    }
}

/// A host of its own for each job is a line of its own: a person sees which job gets which one.
#[test]
fn jobs_with_the_same_hosts_share_a_line_and_another_job_never_does() {
    let _words = crate::l10n::in_english();
    let proposal = proposal(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"a": ["crates.io"], "b": ["crates.io"], "c": ["crates.io", "evil.example"]}}}}"#);
    let lines: Vec<String> = lines_of(&proposal.new).iter().map(|line| say(line).replace(['\u{2068}', '\u{2069}'], "")).collect();
    assert_eq!(lines, ["Reach crates.io, evil.example from c (ci.yml)", "Reach crates.io from a, b (ci.yml)"]);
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
        Cause::Target(name()),
        Cause::GitPackage { package: name(), repository: "https://example.org/a".to_string() },
        Cause::FromJob { program: name(), maker: "build".to_string() },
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

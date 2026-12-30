use azworkspace_core::{limits::Limits, runners_sample::sample_with_runners};

use super::*;
use crate::{
    ws::Services,
    ws_e2e::{press, scene},
};

fn window() -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None)
}

fn shown(name: &str) -> Ws {
    let mut ws = window();
    scene(&mut ws, name).expect("a scene");
    ws
}

#[test]
fn a_repository_opens_with_its_push_workflow_and_the_places_of_its_jobs() {
    let ws = shown("ci-jobs");
    assert_eq!(ws.view(), View::CiJobs);
    let (row, flow) = ws.ci_ui.open().expect("a workflow is open");
    assert_eq!(row.file, "ci.yml");
    let Check::Placed(places) = &flow.check else { panic!("{:?}", flow.check) };
    assert_eq!(places.len(), 4);
    assert_eq!(places["lint"], Place::Here);
    assert_eq!(ws.running, 0);
}

#[test]
fn the_list_of_what_was_opened_last_is_read_at_the_next_start() {
    let before = shown("ci-jobs-last");
    let Last::Known(paths) = before.ci_ui.last.clone() else { panic!("a list") };
    assert_eq!(paths.len(), 2);
    assert!(paths[0].ends_with("nightly.yml") && paths[1].ends_with("web-shop"), "the newest first: {paths:?}");
    let mut next = window();
    next.dir = before.dir.clone();
    next.open_view(Section::Runners, View::Runs);
    let mut out = Vec::new();
    look_at_list(&mut next, &mut out);
    assert!(out.is_empty(), "the list is read when the tab opens");
    next.tab = next.views().iter().position(|view| *view == View::CiJobs).expect("the tab");
    press(&mut next, Act::Ci(CiAct::Close));
    assert_eq!(next.ci_ui.last, Last::Known(paths));
}

#[test]
fn an_answer_for_a_workflow_that_is_not_open_any_more_is_dropped() {
    let mut ws = shown("ci-jobs");
    let (row, _) = ws.ci_ui.open().expect("a workflow");
    let path = row.path.clone();
    let late = || run(Job::Judge { path: path.clone(), sources: Sources::Kept, stop: Stop::default() });
    // the same file, changed and opened again: the check of the older text ends last
    let old = late();
    std::fs::write(&path, "jobs: \"half").expect("the file");
    press(&mut ws, Act::Ci(CiAct::Again));
    assert_eq!(ws.ci_ui.flow.as_ref().expect("a workflow").check, Check::Broken);
    let _next = apply(&mut ws, old);
    assert_eq!(ws.ci_ui.flow.as_ref().expect("a workflow").check, Check::Broken);
    let old = late();
    press(&mut ws, Act::Ci(CiAct::Close));
    let next = apply(&mut ws, old);
    assert_eq!((&ws.ci_ui.shown, ws.ci_ui.flow.is_none(), next.jobs.len()), (&Shown::Nothing, true, 0));
}

#[test]
fn a_folder_or_a_workflow_file_that_is_dropped_is_opened() {
    assert_eq!(dropped(["/no/such/page.sdt", "/no/such/ci.yaml"]), Some(CiAct::Open(PathBuf::from("/no/such/ci.yaml"))));
    let folder = std::env::temp_dir();
    let name = folder.to_string_lossy();
    assert_eq!(dropped([&*name]), Some(CiAct::Open(folder.clone())));
    assert_eq!(dropped(["/no/such/picture.png"]), None);
    // from another page
    let mut ws = window();
    press(&mut ws, Act::Ci(CiAct::Open(PathBuf::from("/no/such/ci.yml"))));
    assert_eq!((ws.view(), ws.ci_ui.shown.clone()), (View::CiJobs, Shown::Not(PathBuf::from("/no/such/ci.yml"), NotOpened::Gone)));
}

#[test]
fn a_check_is_no_work_that_anything_waits_for_and_ends_with_its_workflow() {
    let mut ws = shown("ci-jobs-last");
    let Last::Known(paths) = ws.ci_ui.last.clone() else { panic!("a list") };
    let mut out = Vec::new();
    reduce(&mut ws, CiAct::Open(paths[0].clone()), &mut out);
    let answer = run(Job::Open { path: paths[0].clone(), list: list_of(&ws) });
    let next = crate::ws_jobs::answered(&mut ws, None, crate::ws_jobs::WsResult::Ci(Box::new(answer)));
    assert_eq!((next.jobs.len(), ws.running), (1, 0), "the check that follows is not counted either");
    let stop = ws.ci_ui.flow.as_ref().expect("a workflow").stop.clone();
    assert!(!stop.is_set());
    ws.lock();
    assert!(stop.is_set());
    assert_eq!(ws.ci_ui, CiUi::default(), "the next sign-in starts over");
}

#[test]
fn a_run_that_has_begun_is_shown_on_the_runs_tab_and_one_that_has_not_says_why() {
    let mut ws = shown("ci-jobs");
    let path = ws.ci_ui.flow.as_ref().expect("a workflow").path.clone();
    let answer = |started| Answer::Started { path: path.clone(), started };
    let _next = apply(&mut ws, answer(Started::Not("no plan".to_string())));
    assert_eq!(ws.ci_ui.flow.as_ref().expect("a workflow").run, Run::CouldNotStart(NoStart::Said("no plan".to_string())));
    assert_eq!(ws.view(), View::CiJobs);
    let _next = apply(&mut ws, answer(Started::Runs("84a-he6g-uqu".to_string())));
    assert_eq!((ws.view(), ws.runs_ui.picked.run.as_deref()), (View::Runs, Some("84a-he6g-uqu")));
    // a sample run starts nothing
    let mut ws = shown("ci-jobs");
    let mut out = Vec::new();
    reduce(&mut ws, CiAct::Run, &mut out);
    assert_eq!((out.len(), ws.ci_ui.flow.as_ref().expect("a workflow").run.clone()), (0, Run::Ready));
}

#[test]
fn the_switch_for_the_results_shows_what_was_kept_and_an_answer_for_another_repository_is_dropped() {
    let mut ws = shown("ci-jobs");
    let mut out = Vec::new();
    reduce(&mut ws, CiAct::Results(Switch::On), &mut out);
    assert!(out.is_empty(), "a scene writes nothing");
    ws.services.sample_dns = None;
    reduce(&mut ws, CiAct::Results(Switch::On), &mut out);
    assert_eq!(out.len(), 1);
    let root = ws.ci_ui.root().expect("a repository").to_path_buf();
    let at = |switch| Results::At { host: "github.com".to_string(), switch };
    let _next = apply(&mut ws, Answer::Switched { root: root.clone(), results: at(Switch::On), kept: Kept::Yes });
    assert_eq!((ws.ci_ui.results.clone(), ws.notice.is_none()), (at(Switch::On), true));
    let _next = apply(&mut ws, Answer::Switched { root: root.join("other"), results: at(Switch::Off), kept: Kept::Yes });
    assert_eq!(ws.ci_ui.results, at(Switch::On));
    // the disk did not take it: the switch stands as the file says, and the reason is shown
    let _next = apply(&mut ws, Answer::Switched { root, results: at(Switch::On), kept: Kept::No("disk full".to_string()) });
    assert!(ws.ci_ui.results == at(Switch::On) && ws.notice.is_some());
}

#[test]
fn allow_signs_what_is_shown_once_and_the_card_goes_when_it_is_signed() {
    let mut ws = shown("ci-jobs");
    let text = r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": ["ziglang.org"]}}}}"#;
    let proposal = Proposal::first("github.com/alice/shop", azci::workflows_view::Holds::Here, "main", &"a".repeat(40), Some(text)).expect("an azci.json");
    let waits = || Approving::Waits(Box::new(proposal.clone()));
    let root = ws.ci_ui.root().expect("a repository").to_path_buf();
    let mut out = Vec::new();
    // the look at another repository says nothing about this one
    let _next = apply(&mut ws, Answer::Looked { root: root.join("other"), approving: waits() });
    assert_eq!(ws.ci_ui.approving, Approving::Nothing);
    let _next = apply(&mut ws, Answer::Looked { root: root.clone(), approving: waits() });
    assert_eq!(ws.ci_ui.approving, waits());
    reduce(&mut ws, CiAct::Allow, &mut out);
    assert!(out.is_empty(), "a scene signs nothing");
    ws.services.sample_dns = None;
    reduce(&mut ws, CiAct::Allow, &mut out);
    reduce(&mut ws, CiAct::Allow, &mut out);
    assert_eq!((out.len(), ws.ci_ui.allowing.clone()), (1, Allowing::Going));
    // a look that ends meanwhile changes nothing of what is being signed
    let _next = apply(&mut ws, Answer::Looked { root: root.clone(), approving: Approving::Nothing });
    assert_eq!(ws.ci_ui.approving, waits());
    let _next = apply(&mut ws, Answer::Allowed { root: root.clone(), approved: Approved::No("the network has other settings now".to_string()) });
    assert!(matches!(ws.ci_ui.allowing, Allowing::Failed(_)) && ws.ci_ui.approving == waits(), "it is asked again");
    let next = apply(&mut ws, Answer::Allowed { root, approved: Approved::Yes { silent: vec!["build-2".to_string()] } });
    assert_eq!((ws.ci_ui.approving.clone(), ws.ci_ui.allowing.clone()), (Approving::Nothing, Allowing::Not));
    assert!(ws.notice.is_some() && next.jobs.len() == 1, "the machine that did not answer is named, and the jobs are looked at again");
}

#[test]
fn a_workflow_that_is_starting_starts_once_also_when_it_is_opened_again() {
    let mut ws = shown("ci-jobs");
    ws.services.sample_dns = None;
    let run_of = |ws: &Ws| ws.ci_ui.flow.as_ref().expect("a workflow").run.clone();
    let path = ws.ci_ui.flow.as_ref().expect("a workflow").path.clone();
    let mut out = Vec::new();
    reduce(&mut ws, CiAct::Run, &mut out);
    assert_eq!((out.len(), run_of(&ws)), (1, Run::Starting));
    reduce(&mut ws, CiAct::CloseFlow, &mut out);
    reduce(&mut ws, CiAct::OpenFlow(path.clone()), &mut out);
    reduce(&mut ws, CiAct::Run, &mut out);
    assert_eq!((out.len(), run_of(&ws)), (2, Run::Starting), "one start and one check");
    // a sheet that is open stays: it may show a password, once
    ws.sheet = crate::ws::Sheet::Team(crate::ws_team::TeamSheet::Code);
    let _next = apply(&mut ws, Answer::Started { path, started: Started::Runs("84a-he6g-uqu".to_string()) });
    assert_eq!((ws.view(), run_of(&ws)), (View::CiJobs, Run::Ready));
    assert!(crate::ws_sheet::is_open(&ws));
}

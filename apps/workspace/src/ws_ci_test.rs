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
    next.open_section(Section::Runners);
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
    let late = run(Job::Judge { path: row.path.clone(), sources: Sources::Kept });
    press(&mut ws, Act::Ci(CiAct::Close));
    let before = ws.ci_ui.clone();
    let next = apply(&mut ws, late);
    assert_eq!((ws.ci_ui.clone(), next.jobs.len()), (before, 0));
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

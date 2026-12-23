//! "Open website file" with the stand-in machines, without a window.

use std::sync::Arc;

use azworkspace_core::{fleet::FleetBackend, fleet_fake::FakeFleet, pages_backend_fake::FakePages};

use super::*;
use crate::screen::Stage;

const PATH: &str = "/home/me/sites/wordpress.sdt";

/// An owner with the network `mesh` of two servers, and the stand-in of the pages.
fn world() -> (Stage, Workspace, FileUi, Arc<FakePages>) {
    let pages = Arc::new(FakePages::new(Stage::NOW));
    let mut stage = Stage::new("account:me");
    stage.backends.pages = pages.clone();
    let mut model = Workspace::made_by("me");
    let limits = azworkspace_core::limits::Limits::default();
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    model.take_over(&c, None, &FakeFleet::new().import("/x").unwrap(), 1).unwrap();
    (stage, model, FileUi::default(), pages)
}

/// Presses a button and lets its work run. Answers the last words that were said, and the steps that were heard.
fn press(stage: &Stage, st: &mut FileUi, model: &mut Workspace, act: FileAct) -> (Option<String>, usize) {
    let (mut said, mut steps) = (None, 0);
    let mut cmds = update(st, model, &stage.facts(), act);
    while !cmds.is_empty() {
        let mut next = Vec::new();
        for cmd in cmds {
            match cmd {
                Cmd::Notice(Some(words)) => said = Some(words.key),
                Cmd::Out(Out::Job { job, .. } | Out::Quiet(job)) => {
                    let mut heard = Vec::new();
                    let answer = run(job, &mut |answer| heard.push(answer));
                    steps += heard.len();
                    for one in heard {
                        next.extend(apply(st, model, &stage.facts(), one));
                    }
                    next.extend(apply(st, model, &stage.facts(), answer));
                }
                _ => {}
            }
        }
        cmds = next;
    }
    (said, steps)
}

#[test]
fn a_file_is_shown_with_its_host_and_goes_to_both_servers_from_where_it_is() {
    let (stage, mut model, mut st, pages) = world();
    press(&stage, &mut st, &mut model, FileAct::Open(PATH.to_string()));
    let file = st.file.clone().unwrap();
    assert_eq!((file.name.as_str(), file.version, file.needs_runner, file.needs_database), ("WordPress", 7, true, true));
    assert_eq!((st.host.as_str(), st.network.is_some()), ("wp.example.org", true));
    let (said, steps) = press(&stage, &mut st, &mut model, FileAct::Push);
    assert_eq!((said.as_deref(), steps), (Some("azworkspace-file-pushed"), 4));
    assert!(st.steps.values().all(|step| *step == PushStep::Done) && st.steps.len() == 2);
    let page = model.page_of_file(PATH).unwrap();
    assert_eq!((page.address.as_str(), page.source.as_ref().unwrap().path.as_str()), ("wp.example.org", PATH));
    assert!(pages.calls().iter().any(|call| call == &format!("push {PATH} to wp.example.org on mesh")));
}

#[test]
fn a_change_on_the_disk_is_a_new_version_and_a_file_that_is_gone_is_said() {
    let (stage, mut model, mut st, pages) = world();
    press(&stage, &mut st, &mut model, FileAct::Open(PATH.to_string()));
    press(&stage, &mut st, &mut model, FileAct::Push);
    let id = model.page_of_file(PATH).unwrap().id.clone();
    assert_eq!(due(&st, &model, &stage.facts()), Some(FileAct::Stamps));
    press(&stage, &mut st, &mut model, FileAct::Stamps);
    assert_eq!(st.disk[&id], OnDisk::Same);
    pages.set_file(PATH, 8);
    press(&stage, &mut st, &mut model, FileAct::Stamps);
    assert_eq!(st.disk[&id], OnDisk::Changed);
    press(&stage, &mut st, &mut model, FileAct::Again(id.clone()));
    assert_eq!((st.file.as_ref().unwrap().version, st.host.as_str()), (8, "wp.example.org"));
    press(&stage, &mut st, &mut model, FileAct::Push);
    press(&stage, &mut st, &mut model, FileAct::Stamps);
    assert_eq!((st.disk[&id].clone(), model.pages.list.len()), (OnDisk::Same, 1));
}

#[test]
fn a_file_that_is_not_there_opens_no_sheet_and_no_servers_push_nothing() {
    let (stage, mut model, mut st, _) = world();
    let (said, _) = press(&stage, &mut st, &mut model, FileAct::Open("/x/gone.sdt".to_string()));
    assert_eq!((said.as_deref(), st.file.is_none()), (Some("azworkspace-file-missing"), true));
    let mut empty = Workspace::made_by("me");
    press(&stage, &mut st, &mut empty, FileAct::Open(PATH.to_string()));
    let (said, _) = press(&stage, &mut st, &mut empty, FileAct::Push);
    assert_eq!((said.as_deref(), empty.pages.list.len()), (Some("azworkspace-file-no-servers"), 0));
}

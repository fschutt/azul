use std::path::PathBuf;

use azworkspace_core::limits::Limits;

use super::*;
use crate::{has_id, ws::{Services, Sheet}, ws_e2e::scene};

fn window(name: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    scene(&mut ws, name).expect("a scene");
    ws
}

fn open(ws: &Ws) -> Dom {
    let Sheet::Groups(sheet) = &ws.sheet else { panic!("no sheet of the people: {:?}", ws.sheet) };
    crate::ws_group_sheets::sheet(ws, &RefAny::new(()), sheet).1
}

fn column(rows: Vec<Dom>) -> Dom {
    pieces::column("", rows)
}

#[test]
fn the_removal_waits_for_the_looks_and_a_successor() {
    let _words = crate::l10n::in_english();
    let mut ws = window("sheet-offboard");
    let app = RefAny::new(());
    assert!(has_id(&open(&ws), "workspace-access-successors") && has_id(&open(&ws), "workspace-access-foreign-0"));
    let ben = ws.groups_ui.person.clone().expect("a person");
    let text = |ws: &Ws| format!("{:?}", column(offboard(ws, &app, &ben)));
    assert!(text(&ws).contains("Choose what is removed and what stays"));
    assert!(text(&ws).contains("Pages that go live by themselves") && text(&ws).contains("Ben Example"), "what ends where names the pages");
    // the chips of one row say what they do: "Remove" removes and "Keep" keeps, whatever was pressed before
    let item = Ref::new(RefKind::AppPassword, "c/2", "");
    for stay in [false, true, true, false, false] {
        crate::ws_e2e::press(&mut ws, Act::Access(AccessAct::Choose { items: vec![item.clone()], stay }));
        assert_eq!(ws.access_ui.choice.spare.iter().any(|s| s.same(&item)), stay);
        assert_eq!(ws.access_ui.decided.len(), 1);
    }
    assert!(!text(&ws).contains("Places are still being checked"));
    ws.access_ui.looking = 1;
    assert!(text(&ws).contains("Places are still being checked"));
    ws.access_ui.looking = 0;
    ws.access_ui.successor = None;
    assert!(text(&ws).contains("Choose who takes over"));
}

#[test]
fn a_server_that_was_off_stays_on_the_people_page() {
    let _words = crate::l10n::in_english();
    let ws = window("access-open");
    let dom = column(cards(&ws, &RefAny::new(())));
    assert!(has_id(&dom, "workspace-access-open-card") && has_id(&dom, "workspace-access-kept-card") && has_id(&dom, "workspace-access-nobody-card"));
    assert!(ws.lines().iter().any(|l| l.id.starts_with("access:")), "the overview says it too");
}

#[test]
fn the_sheet_of_a_job_offers_done_only_where_a_person_has_to_do_it() {
    let _words = crate::l10n::in_english();
    let ws = window("sheet-access");
    let dom = open(&ws);
    let Sheet::Groups(GroupSheet::Access { job }) = &ws.sheet else { panic!("the job is shown") };
    let job = ws.workspace.access.job(job).expect("a job");
    for step in &job.steps {
        let by_hand = matches!(&step.work, Work::Hand(hand) if !matches!(hand, Hand::FileLinks { .. }));
        assert_eq!(has_id(&dom, &format!("workspace-access-step-{}-done", step.id)), by_hand && !step.is_done(), "{step:?}");
    }
    assert!(has_id(&dom, "workspace-access-again"));
}

#[test]
fn every_sheet_has_a_way_out_and_words() {
    let _words = crate::l10n::in_english();
    for name in ["sheet-offboard", "sheet-access", "sheet-access-owner", "sheet-access-lost", "sheet-access-change"] {
        let dom = open(&window(name));
        assert!(has_id(&dom, "workspace-sheet-cancel") || has_id(&dom, "workspace-sheet-close"), "{name}");
        assert!(!format!("{dom:?}").contains("azworkspace-access-"), "{name}: a key without words");
    }
}

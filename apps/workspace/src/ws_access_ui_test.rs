use std::path::PathBuf;

use azworkspace_core::limits::Limits;

use super::*;
use crate::{has_id, ws::{Services, Sheet}, ws_e2e::scene};

fn window(name: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    scene(&mut ws, name).expect("a scene");
    ws
}

fn open_sheet(ws: &Ws) -> Dom {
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
    assert!(has_id(&open_sheet(&ws), "workspace-access-successors") && has_id(&open_sheet(&ws), "workspace-access-foreign-0"));
    let ben = ws.groups_ui.person.clone().expect("a person");
    let text = |ws: &Ws| format!("{:?}", column(offboard(ws, &app, &ben)));
    assert!(text(&ws).contains("Choose what is removed and what stays"));
    assert!(text(&ws).contains("Automatic publishing") && text(&ws).contains("Ben Example"), "what ends where names the pages");
    // the chips of one row say what they do: "Remove" removes and "Keep" keeps, whatever was pressed before
    let item = Ref::new(RefKind::AppPassword, "c/2", "");
    for stay in [false, true, true, false, false] {
        crate::ws_e2e::press(&mut ws, Act::Access(AccessAct::Choose { items: vec![item.clone()], stay }));
        assert_eq!(ws.access_ui.choice.spare.iter().any(|s| s.same(&item)), stay);
        assert_eq!(ws.access_ui.decided.len(), 1);
    }
    assert!(!text(&ws).contains("Services are still being checked"));
    ws.access_ui.looking = 1;
    assert!(text(&ws).contains("Services are still being checked"));
    ws.access_ui.looking = 0;
    ws.access_ui.successor = None;
    assert!(text(&ws).contains("Choose who takes over"));
}

#[test]
fn the_deploy_keys_of_a_person_need_a_yes_or_a_no_before_anything_goes_on() {
    let _words = crate::l10n::in_english();
    for name in ["sheet-offboard", "sheet-access-lost"] {
        let mut ws = window(name);
        let ben = ws.groups_ui.person.clone().expect("a person");
        for id in ["workspace-access-keys-all-yes", "workspace-access-keys-all-no", "workspace-access-key-0", "workspace-access-key-1-no"] {
            assert!(has_id(&open_sheet(&ws), id), "{name}: {id}");
        }
        assert!(ws.access_ui.decided.iter().all(|item| item.kind != RefKind::DeployKey), "{name}: nothing is chosen beforehand");
        assert!(!format!("{:?}", open_sheet(&ws)).contains("Deploy keys: "), "{name}: and nothing says that they end");
        let press = crate::ws_e2e::press;
        let go_on = |ws: &mut Ws| press(ws, if name == "sheet-offboard" { act(PeopleAct::Offboard(ben.clone())) } else { go(AccessAct::Lost { person: ben.clone(), device: "Laptop".to_string() }) });
        let jobs = |ws: &Ws| ws.workspace.access.jobs.len();
        let choose = |ws: &mut Ws, item: Ref, stay: bool| press(ws, go(AccessAct::Choose { items: vec![item], stay }));
        let key = |digits: &str| Ref::new(RefKind::DeployKey, digits.repeat(32), "");
        choose(&mut ws, Ref::new(RefKind::AppPassword, "c/2", ""), false);
        let before = jobs(&ws);
        go_on(&mut ws);
        assert_eq!((jobs(&ws), ws.workspace.person(&ben).is_some()), (before, true), "{name}: without an answer nothing goes on");
        choose(&mut ws, key("3c"), true);
        go_on(&mut ws);
        assert_eq!(jobs(&ws), before, "{name}: one of two is no answer for both");
        choose(&mut ws, key("a7"), false);
        go_on(&mut ws);
        assert_eq!(jobs(&ws), before + 1, "{name}: {:?}", ws.notice);
        let steps = &ws.workspace.access.jobs.last().expect("a job").steps;
        let replaced: Vec<&str> = steps.iter().filter_map(|step| if let Work::Take { place: Place::DeployKeys { .. }, items, .. } = &step.work { Some(items) } else { None }).flatten().map(|item| item.id.as_str()).collect();
        assert_eq!(replaced, ["a7".repeat(32)], "{name}: the one with a no stays");
    }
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
fn stopped_programs_have_a_button_until_somebody_pressed_it() {
    let _words = crate::l10n::in_english();
    let mut ws = window("people");
    let shown = |ws: &Ws| column(cards(ws, &RefAny::new(())));
    assert!(!has_id(&shown(&ws), "workspace-access-stopped-card"));
    let of = |server: &str| Stopped { server: server.to_string(), account: "deploy".to_string(), programs: Names::Of(vec!["site.service".to_string()]), person: String::new(), state: StoppedState::Rests };
    // a server that is not in the workspace any more cannot be asked
    let server = ws.workspace.servers[0].id.clone();
    ws.workspace.access.stopped = vec![of("srv-gone"), of(&server)];
    let dom = shown(&ws);
    assert!(has_id(&dom, "workspace-access-stopped-0-start") && !has_id(&dom, "workspace-access-stopped-1"));
    assert!(format!("{dom:?}").contains("site.service"));
    ws.workspace.access.stopped[1].state = StoppedState::Starts;
    assert!(!has_id(&shown(&ws), "workspace-access-stopped-0-start"));
}

#[test]
fn the_sheet_of_a_job_has_a_button_for_an_answer_and_for_a_task_and_none_for_a_way_in() {
    let _words = crate::l10n::in_english();
    let ws = window("sheet-access");
    let dom = open_sheet(&ws);
    let Sheet::Groups(GroupSheet::Access { job }) = &ws.sheet else { panic!("the job is shown") };
    let job = ws.workspace.access.job(job).expect("a job");
    for step in &job.steps {
        let by_person = matches!(&step.work, Work::Hand(hand) if matches!(hand.ends(), EndsBy::Answer | EndsBy::Task));
        assert_eq!(has_id(&dom, &format!("workspace-access-step-{}-done", step.id)), by_person && !step.is_done(), "{step:?}");
    }
    assert!(has_id(&dom, "workspace-access-again") && has_id(&dom, "workspace-access-tasks"));
    let text = format!("{dom:?}");
    assert!(text.contains("Check again") && !text.contains("Mark as done"));
}

/// A server that takes passwords, a key that a program writes back, and a place that did not answer at the end: none has a button that says it is closed.
#[test]
fn nobody_can_say_by_hand_that_a_way_in_is_closed() {
    let _words = crate::l10n::in_english();
    let mut ws = window("sheet-access");
    let Sheet::Groups(GroupSheet::Access { job }) = ws.sheet.clone() else { panic!("the job is shown") };
    let place = Place::Shell { server: ws.workspace.servers[0].id.clone() };
    let Place::Shell { server } = &place else { unreachable!() };
    let found = ws.workspace.access.jobs.iter_mut().find(|one| one.id == job).expect("a job");
    let step = |id: u32, work: Work, state: StepState| Step { id, work, state, tries: 1, more: false };
    let deploy = Account { name: "deploy".to_string(), usage: AccountUse::Shared, keys: Vec::new(), stops: Stops::default() };
    let open = StepState::Open { why: azworkspace_core::words::Words::new("azworkspace-access-was-back"), also: Vec::new(), next_at: 0, back: vec![deploy] };
    found.steps = vec![
        step(1, Work::Hand(Hand::ServerPassword { server: server.clone() }), StepState::Waiting),
        step(2, Work::Take { place: place.clone(), items: vec![Ref::new(RefKind::SshKey, "SHA256:x", "deploy: Ben")], whole: true }, open),
    ];
    found.reading = Reading::Open { unread: vec![azworkspace_core::access::model::Unread { place, why: azworkspace_core::words::Words::new("azworkspace-access-read-part") }], at: 0, next_at: 0 };
    let dom = open_sheet(&ws);
    for id in ["workspace-access-step-1-done", "workspace-access-step-2-done"] {
        assert!(!has_id(&dom, id), "{id}");
    }
    for id in ["workspace-access-step-2-take", "workspace-access-unread-0", "workspace-access-again"] {
        assert!(has_id(&dom, id), "{id}");
    }
    let text = format!("{dom:?}");
    assert!(text.contains("Removing access: 3 steps left") && text.contains("Ends all programs of deploy"), "{text}");
    // the places were read, and none has anything of the person
    let found = ws.workspace.access.jobs.iter_mut().find(|one| one.id == job).expect("a job");
    found.steps.iter_mut().for_each(|step| step.state = StepState::Done { at: 0, proven: true });
    found.reading = Reading::Clean { at: 1_800_000_000 };
    let dom = open_sheet(&ws);
    assert!(!has_id(&dom, "workspace-access-again") && format!("{dom:?}").contains("No access left, checked on"));
}

#[test]
fn every_sheet_has_a_way_out_and_words() {
    let _words = crate::l10n::in_english();
    for name in ["sheet-offboard", "sheet-access", "sheet-access-owner", "sheet-access-lost", "sheet-access-change"] {
        let dom = open_sheet(&window(name));
        assert!(has_id(&dom, "workspace-sheet-cancel") || has_id(&dom, "workspace-sheet-close"), "{name}");
        assert!(!format!("{dom:?}").contains("azworkspace-access-"), "{name}: a key without words");
    }
}

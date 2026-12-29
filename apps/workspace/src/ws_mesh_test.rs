//! The mesh screen on its own: no window, only the model, the facts of a stand-in world, the answers of a worker made by hand
//! (or run in place on the stand-in mesh) and the commands the screen answers with.

use azworkspace_core::{mesh::UpdateState, networks_sample::sample_world};

use super::*;
use crate::{screen::Stage, ws_backends::Backends};

/// A machine whose id is its name, as the sample has them.
fn named(id: &str) -> crate::ws_mesh::Named {
    crate::ws_mesh::Named { id: id.to_string(), name: id.to_string() }
}

/// The sample with a network of runners, and the person who owns it.
fn world() -> (Workspace, Stage) {
    (sample_world().0, Stage::new("anna@example.org"))
}

/// A request that asked at `at` and ends five minutes after.
fn join(id: &str, name: &str, at: u64) -> JoinRequest {
    JoinRequest {
        id: id.to_string(),
        name: name.to_string(),
        code: "123 456".to_string(),
        fingerprint: "aa11 bb22".to_string(),
        from: "192.0.2.9".to_string(),
        os: "Linux".to_string(),
        arch: "x86-64".to_string(),
        can_accept: true,
        asked: false,
        asked_at: at,
        expires_at: at + 300,
    }
}

/// An answer of a worker to a look, made by hand.
fn found(requests: Vec<JoinRequest>, at: u64) -> Answer {
    Answer { what: What::Look, result: Ok(()), update: None, question: None, found: None, machines: Ok(Machines::default()), requests: Ok(requests), rules: None, at }
}

/// What a look at the stand-in mesh of the stage finds, as the answer of a worker at the time of the stage.
fn look_of(stage: &Stage) -> Answer {
    let backend = stage.backends.mesh.as_ref();
    Answer {
        what: What::Look,
        result: Ok(()),
        update: None,
        question: None,
        found: None,
        machines: backend.machines().map_err(|e| e.words()),
        requests: backend.requests(Stage::NOW).map_err(|e| e.words()),
        rules: None,
        at: Stage::NOW,
    }
}

/// The state of a screen that has looked at the stand-in mesh of the stage once (three machines, one request), and what it said.
fn after_a_look(model: &Workspace, stage: &Stage) -> (MeshUi, Vec<Cmd>) {
    let mut st = MeshUi::default();
    let cmds = apply(&mut st, model, &stage.facts(), None, look_of(stage));
    (st, cmds)
}

/// What the commands are, in the order they came.
fn shape(cmds: &[Cmd]) -> Vec<&'static str> {
    cmds.iter()
        .map(|cmd| match cmd {
            Cmd::Open(_) => "open",
            Cmd::Close => "close",
            Cmd::Notice(None) => "quiet",
            Cmd::Notice(Some(_)) => "notice",
            Cmd::Save => "save",
            Cmd::Copy(_) | Cmd::CopySecret(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::Job { .. }) => "job",
        })
        .collect()
}

fn said(cmds: &[Cmd]) -> Option<&Words> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words),
        _ => None,
    })
}

fn told(cmds: &[Cmd]) -> Vec<&Outgoing> {
    cmds.iter()
        .filter_map(|cmd| match cmd {
            Cmd::Notify(notice) => Some(notice),
            _ => None,
        })
        .collect()
}

/// The call that goes to a worker, with the key of the words shown while it runs.
fn job_of(cmds: Vec<Cmd>) -> Option<(&'static str, Job)> {
    cmds.into_iter().find_map(|cmd| match cmd {
        Cmd::Out(Out::Job { busy, job }) => Some((busy, job)),
        _ => None,
    })
}

fn press(st: &mut MeshUi, model: &mut Workspace, stage: &Stage, act: MeshAct) -> Vec<Cmd> {
    update(st, model, &stage.facts(), act)
}

// ---- the look ----

#[test]
fn a_look_asks_for_a_job_and_remembers_when_it_was_asked() {
    let (mut model, stage) = world();
    let mut st = MeshUi::default();
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Look);
    assert_eq!(shape(&cmds), ["job"]);
    assert_eq!(st.looked_at, Stage::NOW);
    let (busy, job) = job_of(cmds).expect("a job");
    assert_eq!(busy, "azworkspace-busy-mesh-look");
    let answer = run(job);
    assert_eq!(answer.what, What::Look);
    assert!(answer.result.is_ok());
    assert_eq!(answer.machines.as_ref().map(|found| found.list.len()).ok(), Some(3));
}

#[test]
fn a_look_fills_the_machines_and_the_requests_and_tells_the_system_once() {
    let (model, stage) = world();
    let (mut st, cmds) = after_a_look(&model, &stage);
    assert_eq!(shape(&cmds), ["notify"]);
    assert_eq!(st.machines.len(), 5);
    assert_eq!(st.requests.len(), 1);
    assert!(st.error.is_none());
    assert_eq!(st.looked_at, Stage::NOW);
    let notices = told(&cmds);
    assert_eq!(notices[0].id, "req-1");
    assert_eq!(notices[0].title.key, "azworkspace-mesh-notify-title");
    assert_eq!(notices[0].body.key, "azworkspace-mesh-notify-body");
    assert_eq!(notices[0].body.get("name"), Some("studio-laptop"));
    let again = apply(&mut st, &model, &stage.facts(), None, look_of(&stage));
    assert!(again.is_empty(), "the second look has no news: {:?}", shape(&again));
}

#[test]
fn the_notification_names_the_machine_and_never_the_code_the_fingerprint_or_the_address() {
    let (model, stage) = world();
    let (st, cmds) = after_a_look(&model, &stage);
    assert_eq!(st.requests[0].code, "481 927", "the screen has the code to compare");
    let notice = told(&cmds).into_iter().next().expect("a notification");
    let shown = format!("{notice:?}");
    for secret in ["481", "927", "7f3a", "91bc", "192.0.2"] {
        assert!(!shown.contains(secret), "{secret} is not in the notification: {shown}");
    }
    assert!(notice.title.args.is_empty());
    assert_eq!(notice.body.args.len(), 1);
}

#[test]
fn the_text_of_a_foreign_machine_is_made_safe_before_it_is_shown_or_told() {
    let (model, stage) = world();
    let dirty = format!("evil\u{202e}name\n{}", "x".repeat(200));
    let mut st = MeshUi::default();
    let cmds = apply(&mut st, &model, &stage.facts(), None, found(vec![join("req-3", &dirty, Stage::NOW)], Stage::NOW));
    let shown = &st.requests[0].name;
    assert!(shown.chars().count() <= azworkspace_core::mesh::NAME_CHARS, "cut: {shown}");
    assert!(!shown.contains('\u{202e}') && !shown.contains('\n'));
    assert_eq!(told(&cmds)[0].body.get("name"), Some(shown.as_str()));
}

#[test]
fn every_request_is_told_once_and_one_that_is_answered_is_forgotten() {
    let (model, stage) = world();
    let at = Stage::NOW;
    let mut st = MeshUi::default();
    let cmds = apply(&mut st, &model, &stage.facts(), None, found(vec![join("a", "one", at), join("b", "two", at)], at));
    assert_eq!(told(&cmds).iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    assert_eq!(st.notified.len(), 2);
    let refused = Answer { what: What::Refused("one".to_string()), ..found(vec![join("b", "two", at)], at) };
    let cmds = apply(&mut st, &model, &stage.facts(), None, refused);
    assert_eq!(shape(&cmds), ["notice"], "no new notification");
    assert_eq!(st.notified.len(), 1, "the answered request is forgotten");
}

#[test]
fn a_request_that_is_still_there_is_not_told_again_by_the_looks_after_the_first() {
    let (model, stage) = world();
    let at = Stage::NOW;
    let mut st = MeshUi::default();
    let first = apply(&mut st, &model, &stage.facts(), None, found(vec![join("a", "one", at)], at));
    assert_eq!(told(&first).len(), 1);
    for _ in 0..3 {
        let again = apply(&mut st, &model, &stage.facts(), None, found(vec![join("a", "one", at)], at + 5));
        assert!(told(&again).is_empty());
    }
}

#[test]
fn a_request_that_has_ended_is_neither_shown_nor_told() {
    let (model, stage) = world();
    let long_ago = Stage::NOW - 1000;
    let mut st = MeshUi::default();
    let cmds = apply(&mut st, &model, &stage.facts(), None, found(vec![join("old", "late", long_ago)], Stage::NOW));
    assert!(st.requests.is_empty());
    assert!(cmds.is_empty());
}

#[test]
fn the_setting_turns_the_notification_off_and_the_request_stays_on_the_screen() {
    let (mut model, stage) = world();
    let mut st = MeshUi::default();
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Notify(false));
    assert_eq!(shape(&cmds), ["save"]);
    assert!(!model.networks.notify_requests);
    let cmds = apply(&mut st, &model, &stage.facts(), None, look_of(&stage));
    assert!(told(&cmds).is_empty());
    assert_eq!(st.requests.len(), 1, "the request is on the screen all the same");
    press(&mut st, &mut model, &stage, MeshAct::Notify(true));
    assert!(model.networks.notify_requests);
    let cmds = apply(&mut st, &model, &stage.facts(), None, look_of(&stage));
    assert_eq!(told(&cmds).len(), 1, "turned on again, the request that waits is told");
}

#[test]
fn a_mesh_that_is_not_connected_says_so_and_shows_no_invented_machine() {
    let (mut model, mut stage) = world();
    stage.backends = Backends::unbuilt();
    let mut st = MeshUi::default();
    let (_busy, job) = job_of(press(&mut st, &mut model, &stage, MeshAct::Look)).expect("a job");
    let cmds = apply(&mut st, &model, &stage.facts(), None, run(job));
    assert!(st.machines.is_empty() && st.requests.is_empty());
    assert_eq!(st.error.as_ref().map(|w| w.key.as_str()), Some("azworkspace-mesh-not-built"));
    assert!(cmds.is_empty());
}

// ---- the answers of the person ----

#[test]
fn a_request_is_opened_and_a_sheet_is_left() {
    let (mut model, stage) = world();
    let mut st = MeshUi::default();
    let cmds = press(&mut st, &mut model, &stage, MeshAct::OpenRequest("req-1".to_string()));
    assert_eq!(shape(&cmds), ["quiet", "open"]);
    assert!(matches!(cmds.last(), Some(Cmd::Open(MeshSheet::Request { id })) if id == "req-1"));
    assert_eq!(shape(&press(&mut st, &mut model, &stage, MeshAct::Close)), ["close"]);
}

#[test]
fn a_request_is_accepted_with_the_code_that_is_on_the_screen_and_its_sheet_closes_after_the_answer() {
    let (mut model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    let sheet = MeshSheet::Request { id: "req-1".to_string() };
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Accept("req-1".to_string()));
    assert_eq!(shape(&cmds), ["quiet", "job"]);
    let (busy, job) = job_of(cmds).expect("a job");
    assert_eq!(busy, "azworkspace-busy-mesh");
    let answer = run(job);
    assert_eq!(answer.what, What::Accepted("studio-laptop".to_string()));
    assert!(answer.result.is_ok());
    let cmds = apply(&mut st, &model, &stage.facts(), Some(&sheet), answer);
    assert_eq!(shape(&cmds), ["notice", "close"]);
    let words = said(&cmds).expect("words");
    assert_eq!(words.key, "azworkspace-mesh-done-accepted");
    assert_eq!(words.get("name"), Some("studio-laptop"));
    assert!(st.requests.is_empty());
    assert!(st.machines.iter().any(|m| m.name == "studio-laptop"), "it is a machine of the mesh now");
}

#[test]
fn the_sheet_of_a_request_that_still_waits_stays_open() {
    let (model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    let sheet = MeshSheet::Request { id: "req-1".to_string() };
    let cmds = apply(&mut st, &model, &stage.facts(), Some(&sheet), look_of(&stage));
    assert!(!shape(&cmds).contains(&"close"));
    let remove = MeshSheet::Remove { machine: named("old-nuc"), kind: MachineKind::Ssh };
    let cmds = apply(&mut st, &model, &stage.facts(), Some(&remove), look_of(&stage));
    assert!(!shape(&cmds).contains(&"close"), "the question before a machine leaves is not about a request");
}

#[test]
fn a_request_that_is_gone_is_said_in_words_and_nothing_is_called() {
    let (mut model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Accept("req-9".to_string()));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-gone"));
}

#[test]
fn a_request_is_refused_by_name_and_forgotten() {
    let (mut model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    assert_eq!(st.notified.len(), 1);
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Refuse("req-1".to_string()));
    assert_eq!(shape(&cmds), ["quiet", "job"]);
    let (busy, job) = job_of(cmds).expect("a job");
    assert_eq!(busy, "azworkspace-busy-mesh");
    let answer = run(job);
    assert_eq!(answer.what, What::Refused("studio-laptop".to_string()));
    let cmds = apply(&mut st, &model, &stage.facts(), None, answer);
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-done-refused"));
    assert_eq!(said(&cmds).and_then(|w| w.get("name")), Some("studio-laptop"));
    assert!(st.requests.is_empty());
    assert!(st.notified.is_empty());
    assert!(!st.machines.iter().any(|m| m.name == "studio-laptop"));
}

#[test]
fn a_computer_that_is_not_the_founders_passes_the_request_on_and_cannot_accept() {
    let (mut model, mut stage) = world();
    let at = Stage::NOW;
    stage.backends.mesh = Arc::new(azworkspace_core::mesh_fake::FakeMesh::new().with_request(JoinRequest { can_accept: false, ..join("req-2", "kitchen-pc", at) }));
    let mut st = MeshUi::default();
    let _told = apply(&mut st, &model, &stage.facts(), None, found(vec![JoinRequest { can_accept: false, ..join("req-2", "kitchen-pc", at) }], at));
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Accept("req-2".to_string()));
    assert_eq!(shape(&cmds), ["notice"], "accepting is not offered to a computer that is not the founder's");
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Ask("req-2".to_string()));
    assert_eq!(shape(&cmds), ["quiet", "job"]);
    let (_busy, job) = job_of(cmds).expect("a job");
    let answer = run(job);
    assert_eq!(answer.what, What::Asked("kitchen-pc".to_string()));
    assert!(answer.result.is_ok());
    let asked = Answer { what: answer.what, ..found(vec![JoinRequest { can_accept: false, asked: true, ..join("req-2", "kitchen-pc", at) }], at) };
    let cmds = apply(&mut st, &model, &stage.facts(), None, asked);
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-done-asked"));
    assert!(st.requests[0].asked);
}

#[test]
fn a_machine_is_brought_up_to_date_and_taken_out_after_a_question() {
    let (mut model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Update(named("old-nuc")));
    assert_eq!(shape(&cmds), ["quiet", "job"]);
    let (_busy, job) = job_of(cmds).expect("a job");
    let answer = run(job);
    assert_eq!(answer.what, What::Updated(named("old-nuc")));
    assert_eq!(answer.update.as_ref().map(|end| end.verdict), Some(Verdict::Good));
    let cmds = apply(&mut st, &model, &stage.facts(), None, answer);
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-done-updated"));
    assert_eq!((st.updating.as_ref(), st.ended.get("old-nuc").map(|end| end.verdict)), (None, Some(Verdict::Good)));
    let nuc = st.machines.iter().find(|m| m.name == "old-nuc").expect("the machine");
    assert_eq!(nuc.update, UpdateState::Current);
    assert_ne!(nuc.state, MachineState::Silent(8));
    let cmds = press(&mut st, &mut model, &stage, MeshAct::AskRemove(named("old-nuc"), MachineKind::Ssh));
    assert_eq!(shape(&cmds), ["quiet", "open"]);
    assert!(matches!(cmds.last(), Some(Cmd::Open(MeshSheet::Remove { machine, kind: MachineKind::Ssh })) if machine.id == "old-nuc"));
    let cmds = press(&mut st, &mut model, &stage, MeshAct::Remove(named("old-nuc"), MachineKind::Ssh));
    assert_eq!(shape(&cmds), ["quiet", "close", "job"], "the question closes before the call goes out");
    let (_busy, job) = job_of(cmds).expect("a job");
    let answer = run(job);
    assert_eq!(answer.what, What::Removed("old-nuc".to_string()));
    let cmds = apply(&mut st, &model, &stage.facts(), None, answer);
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-done-removed"));
    assert!(!st.machines.iter().any(|m| m.name == "old-nuc"));
}

#[test]
fn a_host_key_that_nobody_confirmed_is_asked_about_and_the_update_goes_on_with_it() {
    let (mut model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    let question = MeshSheet::HostKey { machine: named("box1"), host: "192.0.2.55".to_string(), fingerprint: "SHA256:abc".to_string(), update: true };
    let answer = Answer {
        what: What::Updated(named("box1")),
        result: Err(MeshError::HostKey { host: "192.0.2.55".to_string(), fingerprint: "SHA256:abc".to_string() }.words()),
        question: Some(question.clone()),
        ..look_of(&stage)
    };
    let cmds = apply(&mut st, &model, &stage.facts(), None, answer);
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-host-key-new"));
    assert!(matches!(cmds.last(), Some(Cmd::Open(sheet)) if *sheet == question));
    let cmds = press(&mut st, &mut model, &stage, MeshAct::UpdateTrusted(named("box1"), "SHA256:abc".to_string()));
    assert_eq!(shape(&cmds), ["quiet", "close", "job"]);
    let (_busy, job) = job_of(cmds).expect("a job");
    assert!(matches!(&job.call, Call::Update { machine, host_key: Some(key) } if machine.id == "box1" && key == "SHA256:abc"));
}

#[test]
fn machines_that_cannot_be_read_are_said_and_the_others_are_shown() {
    let (model, stage) = world();
    let mut st = MeshUi::default();
    let mut answer = look_of(&stage);
    let missing = Words::new("azworkspace-mesh-members-unread").arg("why", "the signature is wrong");
    answer.machines = answer.machines.map(|found| Machines { missing: Some(missing.clone()), ..found });
    let _cmds = apply(&mut st, &model, &stage.facts(), None, answer);
    assert_eq!(st.machines.len(), 5);
    assert_eq!(st.error, Some(missing));
}

#[test]
fn a_machine_that_is_not_there_is_said_in_words() {
    let (mut model, stage) = world();
    let mut st = MeshUi::default();
    let (_busy, job) = job_of(press(&mut st, &mut model, &stage, MeshAct::Remove(named("no-such-machine"), MachineKind::Ssh))).expect("a job");
    let cmds = apply(&mut st, &model, &stage.facts(), None, run(job));
    assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-mesh-no-machine"));
}

#[test]
fn a_person_who_may_not_change_the_runners_answers_no_request() {
    let (mut model, mut stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    stage.actor = "ben@example.org".to_string();
    for act in [
        MeshAct::Accept("req-1".to_string()),
        MeshAct::Refuse("req-1".to_string()),
        MeshAct::Ask("req-1".to_string()),
        MeshAct::Update(named("box1")),
        MeshAct::UpdateTrusted(named("box1"), "SHA256:abc".to_string()),
        MeshAct::AskRemove(named("box1"), MachineKind::Ssh),
        MeshAct::Remove(named("box1"), MachineKind::Ssh),
    ] {
        let cmds = press(&mut st, &mut model, &stage, act.clone());
        assert_eq!(shape(&cmds), ["notice"], "{act:?}");
        assert_eq!(said(&cmds).map(|w| w.key.as_str()), Some("azworkspace-runners-not-allowed"), "{act:?}");
    }
    assert_eq!(st.requests.len(), 1);
}

// ---- the timer and the lines ----

#[test]
fn the_timer_looks_while_there_is_a_mesh_and_never_when_the_host_is_not_calm() {
    let (model, stage) = world();
    let st = MeshUi::default();
    assert_eq!(due(&st, &model, &stage.facts()), Some(MeshAct::Look));
    let not_calm = Facts { calm: false, ..stage.facts() };
    assert_eq!(due(&st, &model, &not_calm), None, "a sample run, a job or the first setup holds the look back");
    let just_looked = MeshUi { looked_at: Stage::NOW - LOOK_EVERY_SECS + 1, rules_asked: Stage::NOW, ..MeshUi::default() };
    assert_eq!(due(&just_looked, &model, &stage.facts()), None, "not yet");
    let time_to_look = MeshUi { looked_at: Stage::NOW - LOOK_EVERY_SECS, rules_asked: Stage::NOW, ..MeshUi::default() };
    assert_eq!(due(&time_to_look, &model, &stage.facts()), Some(MeshAct::Look));
    let page_opened = MeshUi { looked_at: Stage::NOW, ..MeshUi::default() };
    assert_eq!(due(&page_opened, &model, &stage.facts()), Some(MeshAct::Look), "the page asks what the machines follow at once");
}

#[test]
fn a_workspace_with_no_runner_and_no_network_of_runners_does_not_look() {
    let (_, stage) = world();
    let mut model = azworkspace_core::pages_sample::sample_with_pages();
    model.servers.clear();
    assert_eq!(due(&MeshUi::default(), &model, &stage.facts()), None);
}

#[test]
fn the_lines_name_a_request_that_waits_and_a_machine_that_does_not_answer() {
    let (model, stage) = world();
    assert!(lines(&MeshUi::default()).is_empty(), "nothing is known before the first look");
    let (st, _told) = after_a_look(&model, &stage);
    let all = lines(&st);
    let waiting = all.iter().find(|l| l.id == "mesh-request:req-1").expect("the request");
    assert_eq!(waiting.level, Level::Warn);
    assert_eq!(waiting.place, Place::Runners);
    assert_eq!(waiting.source, "studio-laptop");
    let silent = all.iter().find(|l| l.id == "mesh-silent:old-nuc").expect("the silent machine");
    assert_eq!(silent.level, Level::Fail);
    assert_eq!(silent.words.get("minutes"), Some("8"));
    assert_eq!(all.len(), 2, "the machines that answer have no line");
}

#[test]
fn the_sheets_have_names_for_the_state_op() {
    assert_eq!(name(&MeshSheet::Request { id: "r".into() }), "mesh-request");
    assert_eq!(name(&MeshSheet::Remove { machine: named("m"), kind: MachineKind::Ssh }), "mesh-remove");
    assert_eq!(name(&MeshSheet::HostKey { machine: named("m"), host: "h".into(), fingerprint: "f".into(), update: true }), "mesh-host-key");
}

#[test]
fn how_the_update_of_a_machine_ended_stays_until_the_next_one() {
    let (mut model, stage) = world();
    let (mut st, _told) = after_a_look(&model, &stage);
    let machine = named("old-nuc");
    let end = |error: MeshError| UpdateEnd::of(&machine, &Err(error)).map(|end| end.verdict);
    assert_eq!(end(MeshError::WentBack(Words::new("k"))), Some(Verdict::WentBack));
    assert_eq!(end(MeshError::NeedsLook(Words::new("k"))), Some(Verdict::Look));
    assert_eq!(end(MeshError::Failed("no".to_string())), Some(Verdict::Look));
    assert_eq!(end(MeshError::HostKey { host: "h".to_string(), fingerprint: "f".to_string() }), None, "nothing was sent yet");

    let back = MeshError::WentBack(Words::new("azworkspace-mesh-update-went-back").arg("name", "old-nuc").arg("why", "job"));
    let answer = Answer { what: What::Updated(machine.clone()), update: UpdateEnd::of(&machine, &Err(back.clone())), result: Err(back.words()), ..look_of(&stage) };
    let _cmds = apply(&mut st, &model, &stage.facts(), None, answer);
    // a look does not take it away, the next update does
    let _cmds = apply(&mut st, &model, &stage.facts(), None, look_of(&stage));
    assert_eq!(st.ended.get(&machine.id).map(|end| end.verdict), Some(Verdict::WentBack));
    let _cmds = press(&mut st, &mut model, &stage, MeshAct::Update(machine.clone()));
    assert_eq!((st.ended.get(&machine.id), st.updating.as_ref()), (None, Some(&machine.id)));
    // its work never came to run: the next look says that nothing runs
    let _cmds = apply(&mut st, &model, &stage.facts(), None, look_of(&stage));
    assert_eq!(st.updating, None);
}

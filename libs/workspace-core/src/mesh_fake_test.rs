use super::*;

const NOW: u64 = 1_000;

#[test]
fn the_sample_has_three_machines_one_request_and_one_machine_on_the_network() {
    let mesh = FakeMesh::sample(NOW);
    assert!(mesh.is_sample());
    let machines = mesh.machines().expect("machines").list;
    assert_eq!(machines.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), vec!["box1", "studio-mac", "old-nuc", "build-server", "release-agent"]);
    assert_eq!(machines[1].state, MachineState::Running(1));
    assert_eq!(machines[2].state, MachineState::Silent(8));
    assert_eq!(machines[2].update, UpdateState::Available(NEWEST.to_string()));
    let requests = mesh.requests(NOW).expect("requests");
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].name.as_str(), requests[0].code.as_str(), requests[0].expires_at), ("studio-laptop", "481 927", NOW + 300));
    let found = mesh.discover(3).expect("found");
    assert_eq!((found.len(), found[0].ssh_port), (1, 22));
}

#[test]
fn a_request_ends_by_itself() {
    let mesh = FakeMesh::sample(NOW);
    assert_eq!(mesh.requests(NOW + 299).expect("requests").len(), 1);
    assert!(mesh.requests(NOW + 300).expect("requests").is_empty());
}

#[test]
fn accepting_needs_the_code_the_person_compared() {
    let mesh = FakeMesh::sample(NOW);
    assert_eq!(mesh.accept("req-1", "000 000"), Err(MeshError::CodeDiffers));
    assert_eq!(mesh.requests(NOW).expect("requests").len(), 1, "a wrong code answers nothing");
    mesh.accept("req-1", "481927").expect("accepted");
    assert!(mesh.requests(NOW).expect("requests").is_empty());
    let machines = mesh.machines().expect("machines").list;
    assert_eq!(machines.len(), 6);
    assert_eq!(machines.last().map(|m| (m.name.as_str(), m.login.as_str(), m.update.clone())), Some(("studio-laptop", "192.0.2.77", UpdateState::Current)));
    assert_eq!(mesh.accept("req-1", "481 927"), Err(MeshError::Gone), "answered once");
}

#[test]
fn a_machine_that_joins_is_shown_with_cleaned_text() {
    let request = JoinRequest { id: "r".to_string(), name: "evil\u{202e}\nname".to_string(), code: "1 2".to_string(), fingerprint: "ab".to_string(), from: "1.2.3.4\n".to_string(), os: "Linux\n".to_string(), arch: "x86-64".to_string(), can_accept: true, asked: false, asked_at: NOW, expires_at: NOW + 10 };
    let mesh = FakeMesh::new().with_request(request);
    mesh.accept("r", "12").expect("accepted");
    let machines = mesh.machines().expect("machines").list;
    assert_eq!((machines[0].name.as_str(), machines[0].login.as_str(), machines[0].os.as_str()), ("evil name", "1.2.3.4", "Linux"));
}

#[test]
fn refusing_takes_the_request_away_and_a_second_answer_is_gone() {
    let mesh = FakeMesh::sample(NOW);
    assert_eq!(mesh.refuse("req-1", "222 222"), Err(MeshError::CodeDiffers), "another machine asks under the name now");
    mesh.refuse("req-1", "481 927").expect("refused");
    assert!(mesh.requests(NOW).expect("requests").is_empty());
    assert_eq!(mesh.machines().expect("machines").list.len(), 3);
    assert_eq!(mesh.refuse("req-1", "481 927"), Err(MeshError::Gone));
    assert_eq!(mesh.accept("nope", "1"), Err(MeshError::Gone));
}

#[test]
fn a_request_can_be_passed_on_to_the_founder_once_and_stays_open() {
    let mesh = FakeMesh::sample(NOW);
    assert!(!mesh.requests(NOW).expect("requests")[0].asked);
    mesh.ask("req-1", "481 927").expect("passed on");
    assert!(mesh.requests(NOW).expect("requests")[0].asked);
    assert_eq!(mesh.ask("nope", "481 927"), Err(MeshError::Gone));
    assert_eq!(mesh.calls(), vec!["ask req-1".to_string(), "ask nope".to_string()]);
}

#[test]
fn updating_brings_a_machine_to_the_newest_version() {
    let mesh = FakeMesh::sample(NOW);
    mesh.update("old-nuc", None).expect("updated");
    let machines = mesh.machines().expect("machines").list;
    assert_eq!((machines[2].version.as_deref(), machines[2].update.clone(), machines[2].state.clone()), (Some(NEWEST), UpdateState::Current, MachineState::Idle));
    assert_eq!(mesh.update("nobody", None), Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", "nobody"))));
}

#[test]
fn a_machine_can_be_taken_out_once() {
    let mesh = FakeMesh::sample(NOW);
    assert!(mesh.remove("box1", MachineKind::Member).is_err(), "box1 was added over SSH");
    assert_eq!(mesh.remove("box1", MachineKind::Ssh), Ok(Removed::Everywhere));
    assert_eq!(mesh.machines().expect("machines").list.len(), 2);
    assert_eq!(mesh.remove("box1", MachineKind::Ssh), Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", "box1"))));
}

#[test]
fn the_calls_name_the_verb_and_the_request_never_the_code() {
    let mesh = FakeMesh::sample(NOW);
    let _ = mesh.accept("req-1", "000 000");
    mesh.accept("req-1", "481 927").expect("accepted");
    mesh.update("box1", None).expect("updated");
    let calls = mesh.calls();
    assert_eq!(calls, vec!["accept req-1".to_string(), "accept req-1".to_string(), "update box1".to_string()]);
    assert!(calls.iter().all(|c| !c.contains("481")));
}

#[test]
fn the_settings_of_a_machine_are_saved_and_get_the_next_number() {
    use crate::runner_rules::{Follows, Rules};
    let mesh = FakeMesh::sample(1_000_000);
    let before = mesh.rules().expect("asked").expect("a network");
    let wanted = Rules { builds: false, ..Rules::default() };
    let was = before.get("build-server").expect("there").rules.clone();
    let after = mesh.save_rules("build-server", &was, &wanted).expect("saved");
    assert_eq!(after.version, before.version + 1);
    let runner = after.get("build-server").expect("there");
    assert_eq!(runner.rules, wanted);
    assert!(matches!(runner.follows, Follows::Version { version, .. } if version == after.version));
    assert!(mesh.set_agent("build-server", true).expect("an agent").get("build-server").is_some_and(|r| r.agent));
    assert!(mesh.save_rules("build-server", &was, &was).is_err(), "made from settings that do not hold any more");
    assert!(mesh.save_rules("nobody", &was, &wanted).is_err());
    assert!(FakeMesh::new().save_rules("build-server", &was, &wanted).is_err(), "no network");
}

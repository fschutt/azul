use super::*;
use crate::{
    admin_model::NewServer,
    limits::Limits,
    networks::networks_test::{install, with_proxies},
    ssh_keys::KeyRef,
};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> PagesCtx<'a> {
    PagesCtx { actor, today: 20_833, limits }
}

fn refusal<T: std::fmt::Debug>(result: Outcome<T>) -> Words {
    result.expect_err("a refusal")
}

fn add(ws: &mut Workspace, name: &str, host: &str, roles: Vec<ServerRole>) -> Id {
    let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles };
    ws.add_server(new, &Limits::default()).expect("a server").id
}

fn confirm(ws: &mut Workspace, id: &str) {
    ws.server_mut(id).expect("the server").host_key = Some("SHA256:abc".to_string());
}

fn key_ref(path: &str) -> KeyRef {
    KeyRef { label: "work".to_string(), path: path.to_string(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: false }
}

fn plain_installed(version: &str) -> Installed {
    Installed { version: version.to_string(), changed: true, reached_by: ReachedBy::Browsers { https: 443 }, next: None, in_the_way: None }
}

#[test]
fn a_port_opens_for_those_who_reach_the_program() {
    let port = |protocol, number| Port { protocol, number };
    assert_eq!(ReachedBy::Browsers { https: 8443 }.ports(), BTreeSet::from([port(Protocol::Tcp, 80), port(Protocol::Tcp, 8443)]));
    assert_eq!(ReachedBy::Machines { port: 7477 }.ports(), BTreeSet::from([port(Protocol::Udp, 7477)]));
}

#[test]
fn a_program_has_its_name_its_role_and_the_kind_of_network_it_makes() {
    assert_eq!((Program::Azproxy.bin(), Program::Azci.bin()), ("azproxy", "azci"));
    assert_eq!((Program::Azproxy.role(), Program::Azci.role()), (ServerRole::Pages, ServerRole::Runner));
    assert_eq!((Program::Azproxy.network_kind(), Program::Azci.network_kind()), (NetworkKind::Pages, NetworkKind::Runners));
    assert_eq!(Program::ALL.len(), 2);
}

#[test]
fn the_name_of_a_program_comes_from_the_name_of_the_server() {
    let (mut ws, _) = with_proxies();
    let cases = [
        ("Pages VM 1", "pages-vm-1"),
        ("  Web__Server ", "web-server"),
        ("Ünïcode", "ncode"),
        ("a.b_c", "a-b-c"),
        ("!!!", ""),
    ];
    for (n, (name, wanted)) in cases.iter().enumerate() {
        let id = add(&mut ws, name, &format!("198.51.100.{}", 100 + n), vec![ServerRole::Pages]);
        let got = ws.program_name(&id, Program::Azproxy);
        if wanted.is_empty() {
            assert_eq!(got, id, "a name that leaves nothing is made from the id");
        } else {
            assert_eq!(got, *wanted);
        }
        assert!(valid_name(&got), "{got}");
    }
    let long = add(&mut ws, &"x".repeat(NETWORK_NAME_MAX + 8), "198.51.100.200", vec![ServerRole::Pages]);
    assert_eq!(ws.program_name(&long, Program::Azproxy).len(), NETWORK_NAME_MAX);
}

#[test]
fn a_program_name_that_another_server_has_gets_the_id_of_the_server() {
    let (mut ws, _) = with_proxies();
    let a = add(&mut ws, "Web", "198.51.100.101", vec![ServerRole::Pages]);
    let b = add(&mut ws, "web", "198.51.100.102", vec![ServerRole::Pages]);
    assert_eq!((ws.program_name(&a, Program::Azproxy), ws.program_name(&b, Program::Azproxy)), ("web".to_string(), "web".to_string()));
    install(&mut ws, &a, Program::Azproxy);
    assert_eq!(ws.program_name(&a, Program::Azproxy), "web");
    assert_eq!(ws.program_name(&b, Program::Azproxy), format!("web-{b}"));
    let long = add(&mut ws, &"y".repeat(NETWORK_NAME_MAX + 8), "198.51.100.103", vec![ServerRole::Pages]);
    let twin = add(&mut ws, &"y".repeat(NETWORK_NAME_MAX + 8), "198.51.100.104", vec![ServerRole::Pages]);
    install(&mut ws, &long, Program::Azproxy);
    let name = ws.program_name(&twin, Program::Azproxy);
    assert!(name.len() <= NETWORK_NAME_MAX && name.ends_with(&twin) && valid_name(&name), "{name}");
}

#[test]
fn renaming_a_server_does_not_rename_its_program() {
    let (mut ws, ids) = with_proxies();
    assert_eq!(ws.program_name(&ids[0], Program::Azproxy), "proxy-1");
    ws.server_mut(&ids[0]).expect("the server").name = "Brand new name".to_string();
    assert_eq!(ws.program_name(&ids[0], Program::Azproxy), "proxy-1");
    assert_eq!(ws.server_of_program("proxy-1", Program::Azproxy).map(|s| s.id.clone()), Some(ids[0].clone()));
    assert!(ws.server_of_program("proxy-1", Program::Azci).is_none());
    assert!(ws.server_of_program("brand-new-name", Program::Azproxy).is_none());
}

#[test]
fn a_plan_needs_somebody_who_may_a_server_with_the_role_and_a_confirmed_host_key() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let mail = ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("the mail server");
    assert_eq!(refusal(ws.plan_install(&ctx(BEN, &limits), &ids[0], Program::Azproxy)).key, "azworkspace-networks-not-allowed");
    let wrong = refusal(ws.plan_install(&ctx(ANNA, &limits), &mail, Program::Azproxy));
    assert_eq!((wrong.key.as_str(), wrong.get("program")), ("azworkspace-program-needs-role", Some("azproxy")));
    assert_eq!(refusal(ws.plan_install(&ctx(ANNA, &limits), "srv-99", Program::Azci)).key, "azworkspace-program-needs-role");
    assert_eq!(refusal(ws.plan_install(&ctx(ANNA, &limits), &ids[0], Program::Azci)).key, "azworkspace-program-needs-role", "a Pages server is no runner");
    let fresh = add(&mut ws, "Fresh", "198.51.100.150", vec![ServerRole::Pages]);
    let unconfirmed = refusal(ws.plan_install(&ctx(ANNA, &limits), &fresh, Program::Azproxy));
    assert_eq!((unconfirmed.key.as_str(), unconfirmed.get("vm")), ("azworkspace-program-needs-host-key", Some("Fresh")));
}

#[test]
fn a_server_takes_one_more_role_when_the_actor_may_and_the_list_has_room() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    assert_eq!(refusal(ws.add_server_role(&ctx(BEN, &limits), &ids[0], ServerRole::Runner)).key, "azworkspace-networks-not-allowed");
    assert_eq!(refusal(ws.add_server_role(&ctx(ANNA, &limits), "srv-99", ServerRole::Runner)).key, "azworkspace-model-unknown");
    let before = ws.server(&ids[0]).expect("the server").roles.clone();
    ws.add_server_role(&ctx(ANNA, &limits), &ids[0], ServerRole::Pages).expect("a role it has");
    assert_eq!(ws.server(&ids[0]).expect("the server").roles, before, "a role it has is left as it is");
    ws.add_server_role(&ctx(ANNA, &limits), &ids[0], ServerRole::Runner).expect("a new role");
    assert!(ws.server(&ids[0]).expect("the server").roles.contains(&ServerRole::Runner));
    assert!(ws.plan_install(&ctx(ANNA, &limits), &ids[0], Program::Azci).is_ok(), "the role opens the install of its program");
    let full = Limits { runners: 1, ..Limits::default() };
    let other = add(&mut ws, "Other", "198.51.100.170", vec![ServerRole::Pages]);
    assert_eq!(refusal(ws.add_server_role(&ctx(ANNA, &full), &other, ServerRole::Runner)).key, "azworkspace-limit-runners");
    assert!(!ws.server(&other).expect("the server").roles.contains(&ServerRole::Runner));
}

#[test]
fn a_plan_has_the_login_the_host_key_the_name_and_whether_it_is_an_update() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let id = add(&mut ws, "Web 1", "198.51.100.150", vec![ServerRole::Pages]);
    confirm(&mut ws, &id);
    let plan = ws.plan_install(&c, &id, Program::Azproxy).expect("a plan");
    assert_eq!((plan.program, plan.server.as_str(), plan.server_name.as_str(), plan.name.as_str()), (Program::Azproxy, id.as_str(), "Web 1", "web-1"));
    assert_eq!((plan.login.as_str(), plan.ssh_port, plan.host_key.as_str(), plan.key_file.clone(), plan.update), ("root@198.51.100.150", 22, "SHA256:abc", None, false));
    assert!(ws.plan_install(&c, &ids[0], Program::Azproxy).expect("a plan").update, "azproxy is there already");
}

#[test]
fn the_line_of_an_install_is_what_a_terminal_types() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_install(&c, &ids[0], Program::Azproxy).expect("a plan");
    assert_eq!(plan.command(), "azproxy install --ssh root@198.51.100.11 --key KEYFILE --name proxy-1 --host-key SHA256:abc");
    assert_eq!(plan.check_command(), "azproxy status --proxy proxy-1");
    {
        let server = ws.server_mut(&ids[0]).expect("the server");
        server.port = 2222;
        server.key = Some(key_ref("/home/me/.ssh/id ed25519"));
    }
    let plan = ws.plan_install(&c, &ids[0], Program::Azproxy).expect("a plan");
    assert_eq!(plan.key_file.as_deref(), Some("/home/me/.ssh/id ed25519"));
    assert_eq!(plan.command(), "azproxy install --ssh root@198.51.100.11:2222 --key '/home/me/.ssh/id ed25519' --name proxy-1 --host-key SHA256:abc");
    let runner = add(&mut ws, "Runner 1", "198.51.100.160", vec![ServerRole::Runner]);
    confirm(&mut ws, &runner);
    let plan = ws.plan_install(&c, &runner, Program::Azci).expect("a plan");
    assert_eq!(plan.command(), "azci install --ssh root@198.51.100.160 --key KEYFILE --name runner-1 --host-key SHA256:abc");
    assert_eq!(plan.check_command(), "azci list");
}

#[test]
fn an_empty_key_path_means_the_key_store_holds_the_key() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    ws.server_mut(&ids[0]).expect("the server").key = Some(key_ref(""));
    assert_eq!(ws.plan_install(&ctx(ANNA, &limits), &ids[0], Program::Azproxy).expect("a plan").key_file, None);
}

#[test]
fn what_an_install_found_is_kept_with_the_server_and_the_name_stays() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let id = add(&mut ws, "Web", "198.51.100.150", vec![ServerRole::Pages]);
    confirm(&mut ws, &id);
    let plan = ws.plan_install(&c, &id, Program::Azproxy).expect("a plan");
    assert!(!ws.has_program(&id, Program::Azproxy));
    ws.note_installed(&plan, &plain_installed("azproxy 0.1.0"), 100).expect("noted");
    assert_eq!(ws.program_record(&id, Program::Azproxy), Some(&ProgramRecord { program: Program::Azproxy, name: "web".to_string(), version: "azproxy 0.1.0".to_string(), at: 100 }));
    ws.server_mut(&id).expect("the server").name = "Another".to_string();
    let again = ws.plan_install(&c, &id, Program::Azproxy).expect("a plan");
    assert!(again.update);
    assert_eq!(again.name, "web", "the name the program has");
    ws.note_installed(&again, &plain_installed("azproxy 0.2.0"), 200).expect("noted");
    let record = ws.program_record(&id, Program::Azproxy).expect("the record");
    assert_eq!((record.name.as_str(), record.version.as_str(), record.at), ("web", "azproxy 0.2.0", 200));
    assert_eq!(ws.server(&id).map(|s| s.programs.len()), Some(1), "one record for a program");
}

#[test]
fn two_programs_can_be_on_one_server_each_once() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let both = add(&mut ws, "Both", "198.51.100.150", vec![ServerRole::Pages, ServerRole::Runner]);
    confirm(&mut ws, &both);
    for program in Program::ALL {
        let plan = ws.plan_install(&ctx(ANNA, &limits), &both, program).expect("a plan");
        ws.note_installed(&plan, &plain_installed(&format!("{} 0.1.0", program.bin())), 1).expect("noted");
    }
    assert_eq!(ws.server(&both).map(|s| s.programs.len()), Some(2));
    assert!(ws.has_program(&both, Program::Azproxy) && ws.has_program(&both, Program::Azci));
}

#[test]
fn a_name_another_server_has_is_refused_and_so_is_a_server_that_is_gone() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let id = add(&mut ws, "Web", "198.51.100.150", vec![ServerRole::Pages]);
    confirm(&mut ws, &id);
    let mut plan = ws.plan_install(&c, &id, Program::Azproxy).expect("a plan");
    plan.name = "proxy-1".to_string();
    let taken = refusal(ws.note_installed(&plan, &plain_installed("azproxy 0.1.0"), 1));
    assert_eq!((taken.key.as_str(), taken.get("name")), ("azworkspace-program-name-taken", Some("proxy-1")));
    assert!(!ws.has_program(&id, Program::Azproxy));
    plan.name = "web".to_string();
    plan.server = "srv-99".to_string();
    assert_eq!(refusal(ws.note_installed(&plan, &plain_installed("azproxy 0.1.0"), 1)).key, "azworkspace-program-needs-role");
    assert_eq!(ws.program_name(&ids[0], Program::Azproxy), "proxy-1");
}

#[test]
fn the_steps_are_four_and_counted_from_one() {
    assert_eq!(INSTALL_STEPS, 4);
    assert_eq!(INSTALL_STAGES.iter().map(|s| s.number()).collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    assert_eq!(INSTALL_STAGES.iter().map(|s| s.label().key).collect::<Vec<_>>(), vec!["azworkspace-program-step-connect", "azworkspace-program-step-copy", "azworkspace-program-step-install", "azworkspace-program-step-check"]);
}

#[test]
fn an_install_error_says_what_to_do_and_keeps_the_text_of_a_program_for_the_log() {
    assert_eq!(InstallError::Unreachable.words().key, "azworkspace-program-unreachable");
    assert_eq!(InstallError::HostKeyChanged.words().key, "azworkspace-program-host-key-changed");
    let refused = Words::new("azworkspace-program-needs-role").arg("program", "azci");
    assert_eq!(InstallError::Refused(refused.clone()).words(), refused);
    let not_built = InstallError::NotBuilt("azci install").words();
    assert_eq!((not_built.key.as_str(), not_built.get("what")), ("azworkspace-program-not-built", Some("azci install")));
    let at = InstallError::Failed { step: Some(2), text: "scp: /root/.ssh/secret denied".to_string() };
    let words = at.words();
    assert_eq!((words.key.as_str(), words.get("step"), words.get("of")), ("azworkspace-program-failed-at", Some("2"), Some("4")));
    assert!(!format!("{words:?}").contains("secret"));
    assert!(at.to_string().contains("secret"), "the log has it");
    assert_eq!(InstallError::Failed { step: None, text: String::new() }.words().key, "azworkspace-program-failed");
    assert!(!InstallError::Unreachable.to_string().is_empty());
}

#[test]
fn the_records_are_saved_and_an_old_server_has_none() {
    let (ws, ids) = with_proxies();
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("read again");
    assert_eq!(back.server(&ids[0]).map(|s| s.programs.clone()), ws.server(&ids[0]).map(|s| s.programs.clone()));
    let mut value = serde_json::to_value(&ws).expect("json");
    for server in value["servers"].as_array_mut().expect("servers") {
        server.as_object_mut().expect("a server").remove("programs");
    }
    let old: Workspace = serde_json::from_value(value).expect("an old file");
    assert!(old.servers.iter().all(|s| s.programs.is_empty()));
}

//! The local stack's plan from the settings: which parts run in which order on which ports, what
//! a request adds or leaves out, what this machine cannot run, and the state each part and the
//! whole stack is in.

use super::*;
use crate::localcfg::{LocalConfig, Preset, Role};

/// A machine that has everything a part may need.
fn everything() -> Found {
    Found {
        checkout: true,
        workers_runner: true,
        relay: true,
        sqld: true,
    }
}

fn plan(cfg: &LocalConfig, req: &StackRequest) -> LocalStack {
    LocalStack::plan(cfg, req, &everything()).unwrap_or_else(|p| panic!("{p:?}"))
}

fn on(s: &LocalStack) -> Vec<Component> {
    s.running_order()
}

fn at(c: Component) -> usize {
    Component::ALL.iter().position(|x| *x == c).unwrap()
}

#[test]
fn the_parts_start_in_dependency_order_the_databases_and_the_relay_before_the_servers() {
    use Component::*;
    assert!(
        at(ControlDb) < at(Storage),
        "the servers register in the control plane"
    );
    assert!(
        at(Relay) < at(Storage),
        "the servers home on the relay as they boot"
    );
    assert!(
        at(FaultProxy) < at(Storage),
        "the servers' peers reach them through the proxy"
    );
    assert!(at(Storage) < at(LoadBalancer));
    assert!(
        at(LocalCa) < at(TokenServer),
        "the token server renews against the CA"
    );
    assert!(
        at(PaymentSandbox) < at(TokenServer),
        "it sells through the sandbox"
    );
    assert!(
        at(AppsDb) < at(Meet),
        "AzMeet keeps its rooms in the apps' database"
    );
    assert!(at(ControlDb) < at(Watcher));
    assert_eq!(Component::ALL.len(), 11);
}

#[test]
fn the_default_stack_is_what_local_testing_turns_on() {
    use Component::*;
    let s = plan(&LocalConfig::default(), &StackRequest::default());
    assert_eq!(
        on(&s),
        [
            ControlDb,
            Storage,
            LoadBalancer,
            LocalCa,
            PaymentSandbox,
            TokenServer,
            AppsDb,
            Watcher,
            Meet
        ]
    );
    assert_eq!(
        s.preset,
        Preset::Stage0,
        "the first rented server's shape, as fullsim ran it"
    );
    assert!(!s.vms);
    assert!(!s.token_worker);
    let stop: Vec<Component> = s.stop_order();
    assert_eq!(stop.first(), Some(&Meet), "the stop goes backwards");
    assert_eq!(stop.last(), Some(&ControlDb));
}

#[test]
fn with_and_without_override_the_settings_and_reach_the_services_of_the_start() {
    use Component::*;
    let req = StackRequest {
        with: vec![Relay, FaultProxy],
        without: vec![LoadBalancer, Watcher],
        ..StackRequest::default()
    };
    let s = plan(&LocalConfig::default(), &req);
    assert!(s.on(Relay) && s.on(FaultProxy));
    assert!(!s.on(LoadBalancer) && !s.on(Watcher));
    let services = s.services(&LocalConfig::default().services);
    assert!(services.on(Role::Relay) && services.on(Role::FaultProxy));
    assert!(!services.on(Role::LoadBalancer));
    assert!(
        services.on(Role::TokenServer),
        "what the request leaves alone stays"
    );
}

#[test]
fn the_required_parts_cannot_be_left_out() {
    for c in [Component::ControlDb, Component::Storage] {
        let req = StackRequest {
            without: vec![c],
            ..StackRequest::default()
        };
        let p = LocalStack::plan(&LocalConfig::default(), &req, &everything()).unwrap_err();
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].component, c);
    }
}

/// A shipped AzCtl without the azul-apps checkout cannot run the Workers: by default they are
/// left out with the reason; asked for, the plan refuses with it.
#[test]
fn a_part_this_machine_cannot_run_is_left_out_with_why_unless_it_is_asked_for() {
    use Component::*;
    let bare = Found {
        checkout: false,
        workers_runner: false,
        relay: false,
        sqld: false,
    };
    let s = LocalStack::plan(&LocalConfig::default(), &StackRequest::default(), &bare).unwrap();
    assert!(!s.on(Watcher) && !s.on(Meet));
    let why = s
        .part(Meet)
        .and_then(|p| p.why_not.clone())
        .unwrap_or_default();
    assert!(why.contains("checkout"), "{why}");
    assert!(s.on(AppsDb), "the apps' database is azctl's own");
    assert!(s.on(TokenServer), "the token server is azctl's own");
    let asked = StackRequest {
        with: vec![Meet, Relay],
        ..StackRequest::default()
    };
    let p = LocalStack::plan(&LocalConfig::default(), &asked, &bare).unwrap_err();
    let parts: Vec<Component> = p.iter().map(|x| x.component).collect();
    assert_eq!(parts, [Relay, Meet], "{p:?}");
    let mut sqld = LocalConfig::default();
    sqld.db.engine = Some(crate::localcfg::DbEngine::Sqld);
    let p = LocalStack::plan(&sqld, &StackRequest::default(), &bare).unwrap_err();
    assert!(
        p.iter()
            .any(|x| x.component == ControlDb && x.message.contains("sqld")),
        "{p:?}"
    );
}

#[test]
fn azmeets_server_needs_the_apps_database() {
    use Component::*;
    let req = StackRequest {
        without: vec![AppsDb],
        ..StackRequest::default()
    };
    let s = plan(&LocalConfig::default(), &req);
    assert!(!s.on(Meet), "left out with the database it needs");
    assert!(s.part(Meet).and_then(|p| p.why_not.clone()).is_some());
    let both = StackRequest {
        with: vec![Meet],
        without: vec![AppsDb],
        ..StackRequest::default()
    };
    let p = LocalStack::plan(&LocalConfig::default(), &both, &everything()).unwrap_err();
    assert_eq!(p[0].component, Meet, "{p:?}");
}

#[test]
fn the_worker_build_of_the_token_server_needs_the_checkout() {
    let mut cfg = LocalConfig::default();
    cfg.stack.token_worker = Some(true);
    let s = plan(&cfg, &StackRequest::default());
    assert!(s.token_worker);
    assert_eq!(Component::TokenServer.processes(true), ["worker-token"]);
    assert_eq!(Component::TokenServer.processes(false), ["token"]);
    let mut bare = everything();
    bare.checkout = false;
    let p = LocalStack::plan(&cfg, &StackRequest::default(), &bare).unwrap_err();
    assert_eq!(p[0].component, Component::TokenServer, "{p:?}");
}

#[test]
fn a_check_needs_the_token_server_and_the_payment_sandbox() {
    let req = StackRequest {
        check: true,
        without: vec![Component::PaymentSandbox],
        ..StackRequest::default()
    };
    let p = LocalStack::plan(&LocalConfig::default(), &req, &everything()).unwrap_err();
    assert!(
        p.iter().any(|x| x.component == Component::PaymentSandbox),
        "{p:?}"
    );
    let fine = StackRequest {
        check: true,
        ..StackRequest::default()
    };
    assert!(plan(&LocalConfig::default(), &fine).check);
}

/// Every part's address keeps its distance to the port base, and a service with a port of its
/// own (Local testing) keeps that one.
#[test]
fn every_part_has_its_address_on_the_port_base() {
    use Component::*;
    let mut cfg = LocalConfig::default();
    cfg.services.port_base = Some(18_080);
    cfg.services.relay.enabled = Some(true);
    cfg.services.payment_sandbox.port = Some(28_784);
    let s = plan(&cfg, &StackRequest::default());
    let addr = |c: Component| {
        s.part(c)
            .and_then(|p| p.address.clone())
            .unwrap_or_default()
    };
    assert_eq!(addr(ControlDb), "http://127.0.0.1:18080");
    assert_eq!(addr(TokenServer), "http://127.0.0.1:18081");
    assert_eq!(addr(AppsDb), "http://127.0.0.1:18082");
    assert_eq!(addr(Storage), "http://127.0.0.1:19001");
    assert_eq!(addr(LoadBalancer), "http://127.0.0.1:19000");
    assert_eq!(addr(LocalCa), "http://127.0.0.1:18785/acme/directory");
    assert_eq!(addr(PaymentSandbox), "http://127.0.0.1:28784");
    assert_eq!(addr(Relay), "http://127.0.0.1:13340");
    assert_eq!(addr(Watcher), "http://127.0.0.1:18783");
    assert_eq!(addr(Meet), "http://127.0.0.1:18790");
    assert_eq!(s.port_base, 18_080);
    assert_eq!(s.hook_url(), "http://127.0.0.1:18799");
}

#[test]
fn a_parts_word_reads_back() {
    for c in Component::ALL {
        assert_eq!(Component::parse(c.key()), Some(c), "{c:?}");
        assert_eq!(Component::parse(&c.key().to_ascii_uppercase()), Some(c));
        assert!(!c.words().is_empty());
    }
    assert_eq!(Component::parse("database"), None);
    assert_eq!(
        Component::parse_list("relay, meet").unwrap(),
        [Component::Relay, Component::Meet]
    );
    assert!(Component::parse_list("relay,nope")
        .unwrap_err()
        .contains("nope"));
}

#[test]
fn each_part_names_the_processes_it_runs() {
    use Component::*;
    assert_eq!(ControlDb.processes(false), ["sqld"]);
    assert_eq!(AppsDb.processes(false), ["apps-db"]);
    assert_eq!(
        Watcher.processes(false),
        ["worker-watcher", "mocks"],
        "its webhook and tick in the mock host"
    );
    assert_eq!(Meet.processes(false), ["worker-meet"]);
    assert!(
        Storage.processes(false).is_empty(),
        "the servers keep their pids in their folders"
    );
    let all: Vec<&str> = Component::ALL
        .iter()
        .flat_map(|c| c.processes(true).iter().chain(c.processes(false)))
        .copied()
        .collect();
    for name in STACK_PROCESSES {
        assert!(all.contains(&name), "{name} belongs to a part");
    }
}

#[test]
fn a_parts_state_comes_from_its_processes_and_its_health() {
    use ProcState::*;
    assert_eq!(part_state(false, &[Missing], None), PartState::Off);
    assert_eq!(
        part_state(true, &[Missing, Missing], None),
        PartState::Stopped
    );
    assert_eq!(
        part_state(true, &[Alive, Alive], Some(true)),
        PartState::Running
    );
    assert_eq!(
        part_state(true, &[Alive], None),
        PartState::Running,
        "not asked: its process runs"
    );
    assert_eq!(
        part_state(true, &[Alive], Some(false)),
        PartState::Starting,
        "it runs and does not answer yet (a Worker builds for minutes)"
    );
    assert_eq!(
        part_state(true, &[Alive, Dead], Some(true)),
        PartState::Failed
    );
    assert_eq!(
        part_state(true, &[Alive, Missing], None),
        PartState::Failed,
        "half of it is gone"
    );
    assert_eq!(part_state(true, &[Dead], None), PartState::Failed);
    assert_eq!(
        part_state(true, &[], None),
        PartState::Stopped,
        "no process: nothing runs"
    );
}

#[test]
fn the_stacks_state_is_running_when_every_part_that_is_on_runs() {
    let p = |state: PartState| PartStatus {
        component: Component::ControlDb,
        state,
        ..PartStatus::default()
    };
    use PartState::*;
    assert_eq!(
        stack_state(&[p(Running), p(Off)], false, None),
        StackState::Running
    );
    assert_eq!(
        stack_state(&[p(Running), p(Failed)], false, None),
        StackState::Degraded
    );
    assert_eq!(
        stack_state(&[p(Running), p(Starting)], false, None),
        StackState::Starting
    );
    assert_eq!(
        stack_state(&[p(Stopped), p(Off)], false, None),
        StackState::Stopped
    );
    assert_eq!(
        stack_state(&[p(Stopped)], true, None),
        StackState::Starting,
        "a start runs"
    );
    assert_eq!(
        stack_state(&[p(Stopped)], false, Some("the relay")),
        StackState::Failed
    );
    assert_eq!(
        stack_state(&[p(Running)], false, Some("old")),
        StackState::Running,
        "a stack that runs again is no failure"
    );
    assert_eq!(StackState::Degraded.word(), "degraded");
}

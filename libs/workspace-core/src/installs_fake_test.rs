use super::*;
use crate::{limits::Limits, networks::networks_test::with_proxies, pages::PagesCtx, words::Words};

fn plan_for(program: Program) -> InstallPlan {
    let (ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = PagesCtx { actor: "anna@example.org", today: 20_833, limits: &limits };
    ws.plan_install(&c, &ids[0], Program::Azproxy).map(|mut plan| {
        plan.program = program;
        plan
    })
    .expect("a plan")
}

fn run(fake: &FakeInstall, plan: &InstallPlan) -> (Vec<u8>, Result<Installed, InstallError>) {
    let mut seen = Vec::new();
    let result = fake.install(plan, &mut |stage| seen.push(stage.number()));
    (seen, result)
}

#[test]
fn the_four_steps_come_in_order_and_the_first_install_changes_something() {
    let fake = FakeInstall::new();
    assert!(fake.is_sample());
    let plan = plan_for(Program::Azproxy);
    let (seen, result) = run(&fake, &plan);
    assert_eq!(seen, vec![1, 2, 3, 4]);
    let installed = result.expect("installed");
    assert!(installed.changed);
    assert_eq!(installed.version, "azproxy 0.1.0 (sample)");
    assert_eq!(installed.reached_by, ReachedBy::Browsers { https: 443 });
    assert_eq!(installed.next.as_deref(), Some("azproxy status --proxy proxy-1"));
    let (_, again) = run(&fake, &plan);
    assert!(!again.expect("installed again").changed, "everything was as wanted");
}

#[test]
fn a_runner_is_reached_by_the_other_machines_and_the_next_thing_is_a_run() {
    let fake = FakeInstall::new();
    let installed = run(&fake, &plan_for(Program::Azci)).1.expect("installed");
    assert_eq!((installed.reached_by, installed.version.as_str()), (ReachedBy::Machines { port: 7477 }, "azci 0.1.0 (sample)"));
    assert!(installed.next.is_some_and(|n| n.starts_with("azci ")));
}

#[test]
fn a_server_that_does_not_answer_stops_the_walk_at_the_first_step() {
    let fake = FakeInstall::new();
    let plan = plan_for(Program::Azproxy);
    fake.set_down(&plan.server, true);
    let (seen, result) = run(&fake, &plan);
    assert_eq!((seen, result), (vec![1], Err(InstallError::Unreachable)));
    fake.set_down(&plan.server, false);
    assert!(run(&fake, &plan).1.is_ok());
}

#[test]
fn a_failure_can_be_made_to_happen_at_a_step_once() {
    let fake = FakeInstall::new();
    let plan = plan_for(Program::Azproxy);
    fake.fail_at(3, InstallError::Refused(Words::new("azworkspace-program-needs-role").arg("program", "azproxy")));
    let (seen, result) = run(&fake, &plan);
    assert_eq!(seen, vec![1, 2, 3]);
    assert!(matches!(result, Err(InstallError::Refused(_))));
    let (seen, result) = run(&fake, &plan);
    assert_eq!(seen, vec![1, 2, 3, 4], "it happens once");
    assert!(result.expect("installed").changed, "what failed was not installed");
}

#[test]
fn the_calls_say_the_program_the_name_and_the_login_and_nothing_secret() {
    let fake = FakeInstall::new();
    let plan = plan_for(Program::Azproxy);
    let _installed = run(&fake, &plan);
    assert_eq!(fake.calls(), vec!["azproxy proxy-1 root@198.51.100.11".to_string()]);
}

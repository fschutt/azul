use super::*;
use crate::{
    admin_model::{sample, NewServer},
    checks::Check,
};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";
const TODAY: u32 = 20_833;

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> RunnersCtx<'a> {
    RunnersCtx { actor, today: TODAY, limits }
}

/// The sample workspace with three runners: their ids.
fn with_runners() -> (Workspace, Vec<Id>) {
    let limits = Limits::default();
    let mut ws = sample();
    let mut ids = Vec::new();
    for (name, host) in [("runner-1", "198.51.100.7"), ("runner-2", "198.51.100.8"), ("runner-3", "198.51.100.9")] {
        let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
        ids.push(ws.add_server(new, &limits).expect("a runner").id);
    }
    (ws, ids)
}

fn key(result: Outcome<impl std::fmt::Debug>) -> String {
    result.expect_err("a refusal").key
}

// ---- what a runner starts with ----

#[test]
fn a_runner_starts_with_build_and_test_no_secret_no_agent_and_compute_off() {
    let (ws, ids) = with_runners();
    let setting = ws.runners.setting(&ids[0]);
    assert_eq!(setting.duties, vec![Duty::Build, Duty::Test]);
    assert!(setting.secrets.is_empty() && setting.agents.is_empty());
    assert!(!setting.team_offload);
    assert_eq!(setting.compute, Compute { on: false, idle_only: true, since: None });
    assert_eq!(ws.runners.rev, 0, "looking at a runner changes nothing");
}

#[test]
fn only_the_servers_with_the_role_are_runners() {
    let (ws, ids) = with_runners();
    let found: Vec<&str> = ws.runner_servers().iter().map(|s| s.id.as_str()).collect();
    assert_eq!(found, ids.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(ws.runner_rows().len(), 3);
    assert!(ws.servers.iter().any(|s| s.roles.contains(&ServerRole::Mail)), "the mail server is not in the list");
}

// ---- secrets ----

#[test]
fn a_secret_is_a_name_and_gets_an_id() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    let added = ws.add_secret(&ctx(ANNA, &limits), "  Pages deploy key ").expect("a secret");
    assert_eq!(added.id, "sec-1");
    assert_eq!(ws.runners.secret("sec-1").map(|s| s.name.as_str()), Some("Pages deploy key"));
    assert_eq!(ws.runners.rev, 1);
    let second = ws.add_secret(&ctx(ANNA, &limits), "Release signing key").expect("a secret");
    assert_eq!(second.id, "sec-2");
}

#[test]
fn a_name_in_the_list_is_refused_in_any_case_and_an_empty_one_too() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret");
    assert_eq!(key(ws.add_secret(&ctx(ANNA, &limits), "PAGES DEPLOY KEY")), "azworkspace-runners-secret-exists");
    assert_eq!(key(ws.add_secret(&ctx(ANNA, &limits), "   ")), "azworkspace-runners-secret-name-empty");
    assert_eq!(ws.runners.secrets.len(), 1);
    assert_eq!(ws.runners.rev, 1);
}

#[test]
fn a_value_that_is_pasted_in_place_of_a_name_is_refused_and_never_saved() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    for pasted in [
        // written in two pieces: the public-tree check reads a whole token in the source as a leaked one
        concat!("ghp", "_abcdefghijklmnopqrstuvwxyz0123456789"),
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "sk-live-4eC39HqLyjWDarjtT1zdp7dc",
        "AKIAIOSFODNN7EXAMPLE",
        "Xk3j9Zp2Qw8rT5vB1nM4cL7dH6",
    ] {
        assert_eq!(key(ws.add_secret(&ctx(ANNA, &limits), pasted)), "azworkspace-runners-looks-like-value", "{pasted}");
        assert_eq!(key(ws.add_agent(&ctx(ANNA, &limits), pasted)), "azworkspace-runners-looks-like-value", "{pasted}");
    }
    assert!(ws.runners.secrets.is_empty() && ws.runners.agents.is_empty());
    let saved = serde_json::to_string(&ws).expect("the workspace file");
    assert!(!saved.contains("ghp_") && !saved.contains("PRIVATE KEY"));
}

#[test]
fn names_a_person_may_really_give_are_taken() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    for name in ["Pages deploy key", "Package registry token", "pages-deploy-key", "package-registry-token-v2", "Cloud account token for the staging environment of the shop"] {
        assert!(!looks_like_value(name), "{name}");
        ws.add_secret(&ctx(ANNA, &limits), name).expect(name);
    }
    assert!(looks_like_value("  ghp_0123456789abcdefghij  "));
}

#[test]
fn a_name_over_its_cap_is_cut_and_says_so() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    let long = "key ".repeat(40);
    let added = ws.add_secret(&ctx(ANNA, &limits), &long).expect("a secret");
    assert_eq!(added.notes.len(), 1);
    assert_eq!(ws.runners.secret(&added.id).map(|s| s.name.chars().count()), Some(limits.name_chars));
}

#[test]
fn a_secret_is_renamed_and_the_new_name_must_be_free() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    let a = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    ws.add_secret(&ctx(ANNA, &limits), "Package registry token").expect("a secret");
    assert_eq!(key(ws.rename_secret(&ctx(ANNA, &limits), &a, "package registry token")), "azworkspace-runners-secret-exists");
    assert_eq!(key(ws.rename_secret(&ctx(ANNA, &limits), "sec-99", "Anything")), "azworkspace-runners-unknown-secret");
    ws.rename_secret(&ctx(ANNA, &limits), &a, "Pages key").expect("a rename");
    assert_eq!(ws.runners.secret(&a).map(|s| s.name.as_str()), Some("Pages key"));
    ws.rename_secret(&ctx(ANNA, &limits), &a, "PAGES KEY").expect("the same name in another case is the same secret");
}

#[test]
fn a_runner_sees_a_secret_when_it_is_switched_on_and_not_before() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    assert!(ws.runners.setting(&ids[0]).secrets.is_empty());
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("a switch");
    assert_eq!(ws.runners.setting(&ids[0]).secrets, vec![id.clone()]);
    assert!(ws.runners.setting(&ids[1]).secrets.is_empty(), "the others are untouched");
    let rev = ws.runners.rev;
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("the same again");
    assert_eq!(ws.runners.rev, rev, "a switch that is on already changes nothing");
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, false).expect("a switch");
    assert!(ws.runners.setting(&ids[0]).secrets.is_empty());
}

#[test]
fn a_secret_goes_only_to_a_runner_that_is_one_and_only_a_secret_that_is_in_the_list() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    let mail = ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("the mail server");
    assert_eq!(key(ws.set_secret_access(&ctx(ANNA, &limits), &mail, &id, true)), "azworkspace-runners-not-a-runner");
    assert_eq!(key(ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], "sec-99", true)), "azworkspace-runners-unknown-secret");
    assert!(ws.runners.settings.is_empty(), "a refusal leaves no setting behind");
}

#[test]
fn taking_a_secret_out_takes_it_from_every_runner_and_says_from_how_many() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    for runner in &ids[..2] {
        ws.set_secret_access(&ctx(ANNA, &limits), runner, &id, true).expect("a switch");
    }
    let notes = ws.remove_secret(&ctx(ANNA, &limits), &id).expect("a removal");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].get("count"), Some("2"));
    assert!(ws.runners.secrets.is_empty());
    assert!(ws.runners.settings.iter().all(|s| s.secrets.is_empty()));
    assert!(ws.remove_secret(&ctx(ANNA, &limits), &id).is_err());
}

// ---- agents ----

#[test]
fn a_new_agent_may_be_given_no_runner_until_it_is_confirmed() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_agent(&ctx(ANNA, &limits), "Helper agent").expect("an agent").id;
    assert_eq!(ws.runners.agent(&id).map(|a| a.confirmed), Some(false));
    assert_eq!(key(ws.set_agent_access(&ctx(ANNA, &limits), &ids[0], &id, true)), "azworkspace-runners-agent-unconfirmed");
    ws.confirm_agent(&ctx(ANNA, &limits), &id).expect("a confirmation");
    ws.set_agent_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("a switch");
    assert_eq!(ws.runners.setting(&ids[0]).agents, vec![id.clone()]);
    ws.set_agent_access(&ctx(ANNA, &limits), &ids[0], &id, false).expect("a switch off needs no confirmation");
}

#[test]
fn taking_an_agent_out_takes_it_from_every_runner() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_agent(&ctx(ANNA, &limits), "Docs agent").expect("an agent").id;
    ws.confirm_agent(&ctx(ANNA, &limits), &id).expect("a confirmation");
    for runner in &ids {
        ws.set_agent_access(&ctx(ANNA, &limits), runner, &id, true).expect("a switch");
    }
    ws.remove_agent(&ctx(ANNA, &limits), &id).expect("a removal");
    assert!(ws.runners.agents.is_empty());
    assert!(ws.runners.settings.iter().all(|s| s.agents.is_empty()));
    assert_eq!(key(ws.confirm_agent(&ctx(ANNA, &limits), &id)), "azworkspace-runners-unknown-agent");
}

#[test]
fn an_agent_name_in_the_list_is_refused_in_any_case() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    ws.add_agent(&ctx(ANNA, &limits), "Docs agent").expect("an agent");
    assert_eq!(key(ws.add_agent(&ctx(ANNA, &limits), "docs AGENT")), "azworkspace-runners-agent-exists");
    assert_eq!(key(ws.add_agent(&ctx(ANNA, &limits), "")), "azworkspace-runners-agent-name-empty");
}

// ---- the other switches ----

#[test]
fn a_duty_is_switched_off_and_on_and_the_list_stays_in_order() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    ws.set_duty(&ctx(ANNA, &limits), &ids[0], Duty::Build, false).expect("a switch");
    assert_eq!(ws.runners.setting(&ids[0]).duties, vec![Duty::Test]);
    ws.set_duty(&ctx(ANNA, &limits), &ids[0], Duty::Build, true).expect("a switch");
    assert_eq!(ws.runners.setting(&ids[0]).duties, vec![Duty::Build, Duty::Test]);
    let rev = ws.runners.rev;
    ws.set_duty(&ctx(ANNA, &limits), &ids[0], Duty::Build, true).expect("the same again");
    assert_eq!(ws.runners.rev, rev);
}

#[test]
fn team_computers_may_offload_to_a_runner_only_when_it_is_switched_on() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    ws.set_team_offload(&ctx(ANNA, &limits), &ids[1], true).expect("a switch");
    assert!(ws.runners.setting(&ids[1]).team_offload);
    assert!(!ws.runners.setting(&ids[0]).team_offload);
}

#[test]
fn compute_is_off_and_turning_it_on_needs_the_statement_that_it_is_understood() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    assert_eq!(key(ws.set_compute(&ctx(ANNA, &limits), &ids[2], true, false)), "azworkspace-runners-compute-confirm");
    assert!(!ws.runners.setting(&ids[2]).compute.on);
    ws.set_compute(&ctx(ANNA, &limits), &ids[2], true, true).expect("a switch");
    let compute = ws.runners.setting(&ids[2]).compute;
    assert!(compute.on && compute.idle_only);
    assert_eq!(compute.since, Some(TODAY));
    ws.set_compute(&ctx(ANNA, &limits), &ids[2], false, false).expect("off needs no statement");
    assert_eq!(ws.runners.setting(&ids[2]).compute, Compute { on: false, idle_only: true, since: None });
}

#[test]
fn a_runner_with_a_failing_thing_does_not_take_part_in_compute() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    if let Some(server) = ws.server_mut(&ids[0]) {
        server.checks = vec![Check::new("disk", Level::Fail, Words::new("azworkspace-runners-state-ok"))];
    }
    assert_eq!(key(ws.set_compute(&ctx(ANNA, &limits), &ids[0], true, true)), "azworkspace-runners-compute-check-failed");
    if let Some(server) = ws.server_mut(&ids[0]) {
        server.checks = vec![Check::new("disk", Level::Warn, Words::new("azworkspace-runners-state-ok"))];
    }
    ws.set_compute(&ctx(ANNA, &limits), &ids[0], true, true).expect("a warning does not stop it");
}

#[test]
fn compute_may_be_limited_to_the_time_the_runner_is_idle() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    ws.set_compute_idle_only(&ctx(ANNA, &limits), &ids[0], false).expect("a switch");
    assert!(!ws.runners.setting(&ids[0]).compute.idle_only);
    ws.set_compute_idle_only(&ctx(ANNA, &limits), &ids[0], true).expect("a switch");
    assert!(ws.runners.setting(&ids[0]).compute.idle_only);
}

// ---- who may, and the caps ----

#[test]
fn a_member_changes_nothing_and_nothing_is_saved_of_the_try() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    let agent = ws.add_agent(&ctx(ANNA, &limits), "Docs agent").expect("an agent").id;
    let before = ws.clone();
    let c = ctx(BEN, &limits);
    assert_eq!(key(ws.add_secret(&c, "Another")), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.rename_secret(&c, &id, "Another")), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.remove_secret(&c, &id)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.set_secret_access(&c, &ids[0], &id, true)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.add_agent(&c, "Another")), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.confirm_agent(&c, &agent)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.remove_agent(&c, &agent)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.set_agent_access(&c, &ids[0], &agent, false)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.set_team_offload(&c, &ids[0], true)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.set_duty(&c, &ids[0], Duty::Test, false)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.set_compute(&c, &ids[0], true, true)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.set_compute_idle_only(&c, &ids[0], false)), "azworkspace-runners-not-allowed");
    assert_eq!(ws, before);
}

#[test]
fn somebody_who_is_not_in_the_workspace_changes_nothing() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    assert_eq!(key(ws.add_secret(&ctx("nobody@elsewhere.example", &limits), "Pages deploy key")), "azworkspace-model-unknown");
}

#[test]
fn the_lists_have_caps_and_a_full_list_says_so() {
    let (mut ws, ids) = with_runners();
    let limits = Limits { secrets: 2, secrets_per_runner: 1, agents: 1, ..Limits::default() };
    let a = ws.add_secret(&ctx(ANNA, &limits), "First secret").expect("a secret").id;
    let b = ws.add_secret(&ctx(ANNA, &limits), "Second secret").expect("a secret").id;
    let refusal = ws.add_secret(&ctx(ANNA, &limits), "Third secret").expect_err("a full list");
    assert_eq!((refusal.key.as_str(), refusal.get("max")), ("azworkspace-runners-limit-secrets", Some("2")));
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &a, true).expect("a switch");
    let refusal = ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &b, true).expect_err("a runner that sees its share");
    assert_eq!((refusal.key.as_str(), refusal.get("max")), ("azworkspace-runners-limit-secrets-runner", Some("1")));
    ws.add_agent(&ctx(ANNA, &limits), "First agent").expect("an agent");
    assert_eq!(key(ws.add_agent(&ctx(ANNA, &limits), "Second agent")), "azworkspace-runners-limit-agents");
}

#[test]
fn the_list_of_runners_has_a_cap_and_a_server_that_is_no_runner_is_not_counted() {
    let (mut ws, _) = with_runners();
    let tight = Limits { runners: 3, ..Limits::default() };
    let new = |roles| NewServer { name: "another".to_string(), host: "198.51.100.20".to_string(), port: 22, user: "root".to_string(), roles };
    let refusal = ws.add_server(new(vec![ServerRole::Runner]), &tight).expect_err("a full list");
    assert_eq!((refusal.key.as_str(), refusal.get("max")), ("azworkspace-limit-runners", Some("3")));
    assert_eq!(ws.runner_servers().len(), 3);
    ws.add_server(new(vec![ServerRole::Pages]), &tight).expect("a server that is no runner");
    assert_eq!(key(ws.can_add_runner(&tight)), "azworkspace-limit-runners");
    assert!(ws.can_add_runner(&Limits::default()).is_ok());
}

#[test]
fn no_new_cap_is_zero() {
    let limits = Limits::default();
    assert!(limits.secrets > 0 && limits.secrets_per_runner > 0 && limits.agents > 0);
    assert!(limits.secrets_per_runner <= limits.secrets);
}

// ---- what the screens read ----

#[test]
fn a_row_says_how_the_runner_is_from_the_worst_thing_the_last_look_found() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let level = |ws: &Workspace, at: usize| ws.runner_rows()[at].level;
    assert_eq!(level(&ws, 0), Level::Warn, "never looked at");
    assert_eq!(ws.runner_rows()[0].state, Words::new("azworkspace-runners-state-unknown"));
    if let Some(server) = ws.server_mut(&ids[0]) {
        server.checks = vec![Check::new("disk", Level::Ok, Words::new("azworkspace-line-updates")), Check::new("queue", Level::Ok, Words::new("azworkspace-line-updates"))];
    }
    assert_eq!((level(&ws, 0), ws.runner_rows()[0].state.clone()), (Level::Ok, Words::new("azworkspace-runners-state-ok")));
    if let Some(server) = ws.server_mut(&ids[1]) {
        server.checks = vec![Check::new("disk", Level::Warn, Words::new("azworkspace-line-updates")), Check::new("reach", Level::Fail, Words::new("azworkspace-ssh-unreachable").arg("host", "198.51.100.8"))];
    }
    let row = &ws.runner_rows()[1];
    assert_eq!(row.level, Level::Fail);
    assert_eq!(row.state.key, "azworkspace-ssh-unreachable");
    let secret = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &secret, true).expect("a switch");
    ws.set_compute(&ctx(ANNA, &limits), &ids[0], true, true).expect("a switch");
    let row = &ws.runner_rows()[0];
    assert_eq!((row.secrets, row.agents, row.compute), (1, 0, true));
    assert_eq!(row.host, "198.51.100.7");
}

// ---- the saved file ----

#[test]
fn the_runners_are_saved_and_read_again_and_an_old_file_has_the_defaults() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("a switch");
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("the file read");
    assert_eq!(back, ws);
    let mut old: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    old.as_object_mut().expect("an object").remove("runners");
    let old: Workspace = serde_json::from_value(old).expect("an old file");
    assert_eq!(old.runners, Runners::default());
}

#[test]
fn a_secret_value_is_nowhere_in_the_file_only_the_name() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("a switch");
    let text = serde_json::to_string(&ws.runners).expect("the file");
    assert!(text.contains("Pages deploy key"));
    assert!(!text.contains("value") && !text.contains("token\":"));
}

#[test]
fn a_repair_drops_what_points_nowhere_and_says_how_much_and_a_second_one_has_nothing_to_do() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("a switch");
    ws.set_team_offload(&ctx(ANNA, &limits), &ids[1], true).expect("a switch");
    ws.runners.settings.push(RunnerSetting::new("srv-gone"));
    ws.runners.settings.push(RunnerSetting::new(&ids[0]));
    ws.runners.settings[0].secrets.push("sec-gone".to_string());
    ws.runners.settings[0].agents.push("agt-gone".to_string());
    let notes = ws.heal_runners(&limits);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].get("count"), Some("4"), "a setting of a server that is gone, a repeat, a secret and an agent that are not in the lists");
    assert_eq!(ws.runners.settings.len(), 2);
    assert_eq!(ws.runners.setting(&ids[0]).secrets, vec![id]);
    assert!(ws.heal_runners(&limits).is_empty());
}

#[test]
fn a_secret_that_was_granted_twice_is_granted_once_after_a_repair() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret").id;
    ws.set_secret_access(&ctx(ANNA, &limits), &ids[0], &id, true).expect("a switch");
    ws.runners.settings[0].secrets.push(id.clone());
    ws.heal_runners(&limits);
    assert_eq!(ws.runners.settings[0].secrets, vec![id]);
}

#[test]
fn the_revision_goes_up_once_for_each_change_and_not_for_a_refusal() {
    let (mut ws, ids) = with_runners();
    let limits = Limits::default();
    assert_eq!(ws.runners.rev, 0);
    ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key").expect("a secret");
    ws.set_team_offload(&ctx(ANNA, &limits), &ids[0], true).expect("a switch");
    assert_eq!(ws.runners.rev, 2);
    let _ = ws.add_secret(&ctx(BEN, &limits), "Another");
    let _ = ws.add_secret(&ctx(ANNA, &limits), "Pages deploy key");
    assert_eq!(ws.runners.rev, 2);
}

#[test]
fn the_duties_have_labels_that_are_keys() {
    for duty in Duty::ALL {
        assert!(duty.label().key.starts_with("azworkspace-runners-duty-"));
    }
}

use super::*;
use crate::{
    admin_model::{sample, NewServer},
    checks::Check,
};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> RunnersCtx<'a> {
    RunnersCtx { actor, limits }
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

#[test]
fn only_the_servers_with_the_role_are_runners() {
    let (ws, ids) = with_runners();
    let found: Vec<&str> = ws.runner_servers().iter().map(|s| s.id.as_str()).collect();
    assert_eq!(found, ids.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(ws.runner_rows().len(), 3);
    assert!(ws.servers.iter().any(|s| s.roles.contains(&ServerRole::Mail)), "the mail server is not in the list");
}

// ---- the names of the secrets ----

#[test]
fn a_secret_is_a_name_with_an_id_and_no_name_is_there_twice() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(ws.add_secret(&c, "  NPM_TOKEN ").expect("a secret").id, "sec-1");
    assert_eq!(ws.runners.secret("sec-1").map(|s| s.name.as_str()), Some("NPM_TOKEN"));
    assert_eq!(ws.add_secret(&c, "SIGNING_KEY").expect("a secret").id, "sec-2");
    assert_eq!(key(ws.add_secret(&c, "npm_token")), "azworkspace-runners-secret-exists");
    assert_eq!(key(ws.rename_secret(&c, "sec-2", "npm_token")), "azworkspace-runners-secret-exists");
    assert_eq!(key(ws.rename_secret(&c, "sec-99", "ANYTHING")), "azworkspace-runners-unknown-secret");
    ws.rename_secret(&c, "sec-1", "npm_token").expect("the same name in another case is the same secret");
    ws.remove_secret(&c, "sec-1").expect("removed");
    assert_eq!(ws.runners.secrets.len(), 1);
    assert_eq!(key(ws.remove_secret(&c, "sec-1")), "azworkspace-runners-unknown-secret");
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
    }
    assert!(ws.runners.secrets.is_empty());
}

#[test]
fn a_name_that_no_job_can_have_is_refused() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    assert_eq!(key(ws.add_secret(&ctx(ANNA, &limits), "   ")), "azworkspace-runners-secret-name-empty");
    for bad in ["Pages deploy key", "pages-key", "1_KEY", &"K".repeat(200)] {
        assert_eq!(key(ws.add_secret(&ctx(ANNA, &limits), bad)), "azworkspace-store-err-bad-name", "{bad}");
    }
}

#[test]
fn a_member_changes_nothing_and_somebody_unknown_neither() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    let id = ws.add_secret(&ctx(ANNA, &limits), "NPM_TOKEN").expect("a secret").id;
    let before = ws.clone();
    let c = ctx(BEN, &limits);
    assert_eq!(key(ws.add_secret(&c, "ANOTHER")), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.rename_secret(&c, &id, "ANOTHER")), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.remove_secret(&c, &id)), "azworkspace-runners-not-allowed");
    assert_eq!(key(ws.add_secret(&ctx("nobody@elsewhere.example", &limits), "ANOTHER")), "azworkspace-model-unknown");
    assert_eq!(ws, before);
}

#[test]
fn the_list_of_names_has_a_cap_and_a_repair_cuts_it_to_the_cap() {
    let (mut ws, _) = with_runners();
    let limits = Limits { secrets: 2, ..Limits::default() };
    for name in ["FIRST", "SECOND"] {
        ws.add_secret(&ctx(ANNA, &limits), name).expect("a secret");
    }
    let refusal = ws.add_secret(&ctx(ANNA, &limits), "THIRD").expect_err("a full list");
    assert_eq!((refusal.key.as_str(), refusal.get("max")), ("azworkspace-runners-limit-secrets", Some("2")));
    assert!(ws.heal_runners(&limits).is_empty());
    let notes = ws.heal_runners(&Limits { secrets: 1, ..limits });
    assert_eq!((notes.len(), notes[0].get("count"), ws.runners.secrets.len()), (1, Some("1"), 1));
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

// ---- what the screens read ----

#[test]
fn a_row_says_how_the_runner_is_from_the_worst_thing_the_last_look_found() {
    let (mut ws, ids) = with_runners();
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
    let row = &ws.runner_rows()[0];
    assert_eq!(row.host, "198.51.100.7");
}

// ---- the saved file ----

#[test]
fn the_names_are_saved_and_read_again() {
    let (mut ws, _) = with_runners();
    let limits = Limits::default();
    ws.add_secret(&ctx(ANNA, &limits), "NPM_TOKEN").expect("a secret");
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("the file read");
    assert_eq!(back, ws);
}

use std::path::PathBuf;

use azworkspace_core::{admin_model::{NewServer, ServerRole, Workspace}, limits::Limits};

use super::*;
use crate::{ws::{Services, Sheet}, ws_actions::reduce, ws_team::TeamAct};

fn window() -> (Ws, String) {
    let mut workspace = Workspace::default();
    let new = NewServer { name: "web1".to_string(), host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] };
    let id = workspace.add_server(new, &Limits::default()).unwrap().id;
    (Ws::with(PathBuf::from("/nonexistent"), workspace, Limits::default(), Services::sample(), None), id)
}

#[test]
fn a_server_goes_only_after_the_answer_to_the_question() {
    let (mut ws, id) = window();
    let act = Act::RemoveServer(id.clone());
    reduce(&mut ws, Act::Ask(Box::new(act.clone())));
    assert_eq!(ws.sheet, Sheet::Question(Box::new(act.clone())));
    assert!(ws.workspace.server(&id).is_some());
    reduce(&mut ws, Act::CloseSheet);
    assert!(ws.workspace.server(&id).is_some());
    reduce(&mut ws, Act::Sure(Box::new(act)));
    assert_eq!((ws.workspace.server(&id).is_none(), ws.sheet), (true, Sheet::None));
}

#[test]
fn every_question_has_its_own_words() {
    let (ws, id) = window();
    let all = [Act::RemoveServer(id), Act::Pages(PagesAct::ClearLink("p".to_string())), Act::Flow(crate::ws_flow::FlowAct::Discard(crate::ws_flow::Flow::Email)), Act::Team(TeamAct::StartAnew)];
    let titles: std::collections::BTreeSet<&str> = all.iter().map(|act| words(&ws, act).0).collect();
    assert_eq!(titles.len(), all.len());
    assert!(!titles.contains("azworkspace-ask-title"));
}

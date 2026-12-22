use azworkspace_core::{
    checks::{Check, Level},
    vm::lights::{lights, Direction, Light, Role, Source},
    vm::unblock,
    words::Words,
};

use super::*;
use crate::ws_port25;

/// The sample, its mail server at Linode as the person picked it.
fn window() -> (Ws, String) {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::sample(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    let id = crate::ws_lines::mail_server(&ws.workspace).expect("the sample has a mail server").id.clone();
    ws.mail_ui.port25.saved = ws_port25::Saved { server: id.clone(), provider: Some("linode".to_string()), ..ws_port25::Saved::default() };
    (ws, id)
}

#[test]
fn a_path_that_was_tried_counts_more_than_the_word_of_the_company() {
    let (mut ws, id) = window();
    let row = unblock::of("linode").unwrap();
    assert_eq!(probe_of(&ws, "linode"), Probe::new(), "nothing was looked at yet");
    assert_eq!(lights(row, Role::Mail, &probe_of(&ws, "linode")).outbound.source, Source::ProviderSays);
    ws.mail_ui.port25.saved.port25.last = Some((1_800_000_000, Port25Verdict::Open));
    let server = ws.workspace.servers.iter_mut().find(|s| s.id == id).unwrap();
    server.checked_at = 1_800_000_100;
    server.checks = vec![Check::new("reach-443", Level::Ok, Words::new("a")), Check::new("reach-25", Level::Warn, Words::new("b"))];
    let probe = probe_of(&ws, "linode");
    assert_eq!(probe.get(Channel::OutSmtp).map(|m| (m.open, m.at)), Some((true, 1_800_000_000)));
    assert_eq!(probe.get(Channel::InWeb).map(|m| (m.open, m.at)), Some((true, 1_800_000_100)));
    assert_eq!(probe.get(Channel::InSmtp), None, "many home networks shut port 25: that says nothing about the company");
    let outbound = lights(row, Role::Mail, &probe).view(Direction::Outbound).clone();
    assert_eq!((outbound.light, outbound.measured_at), (Light::Open, Some(1_800_000_000)));
    assert_eq!(probe_of(&ws, "hetzner"), Probe::new(), "another company is not measured by it");
    // a look that could not tell says nothing
    ws.mail_ui.port25.saved.port25.last = Some((1_800_000_200, Port25Verdict::Unclear));
    assert_eq!(probe_of(&ws, "linode").get(Channel::OutSmtp), None);
    assert_eq!(known_provider_of(&ws, ws.workspace.server(&id).unwrap()), Some(ProviderId::Linode));
}

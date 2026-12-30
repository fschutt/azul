use azworkspace_core::{
    admin_model::sample,
    checks::{Check, Level},
    limits::Limits,
    server_orders::program::Certificate,
    ssh_keys::KeyRef,
    words::Words,
};

use super::*;
use crate::{
    ws::{Services, Ws},
    ws_actions::{reduce, Effect},
    ws_fakes::{mail_with, SampleDoor},
    ws_jobs,
};

/// The sample workspace (its lines are all found) with the key of its server.
fn window() -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None);
    ws.workspace.servers[0].key = Some(KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    ws
}

const DOMAIN: &str = "example.org";

#[test]
fn a_domain_without_a_server_that_is_ready_has_no_card() {
    let mut ws = window();
    ws.workspace.servers[0].key = None;
    assert_eq!(state(&ws, DOMAIN), State::NoServer);
}

#[test]
fn the_card_waits_for_the_lines_then_offers_the_button_then_waits_for_the_server_then_is_green() {
    let mut ws = window();
    // the lines of the sample are found: the button is there
    assert_eq!(state(&ws, DOMAIN), State::Ready);
    // a line that is not found yet: the authority could not find the server
    if let Some(domain) = ws.workspace.domain_mut(DOMAIN) {
        if let Some(record) = domain.records.first_mut() {
            record.state = azworkspace_core::dns_records::State::Missing;
        }
    }
    assert_eq!(state(&ws, DOMAIN), State::WaitingForLines);
    // the lines are back and the server was told to ask
    if let Some(domain) = ws.workspace.domain_mut(DOMAIN) {
        for record in &mut domain.records {
            record.state = azworkspace_core::dns_records::State::Found;
        }
    }
    let id = ws.workspace.servers[0].id.clone();
    ws.cert_asked.push(id);
    assert_eq!(state(&ws, DOMAIN), State::Asked);
    // the look found a real one
    ws.workspace.servers[0].checks = vec![Check::new("certificate", Level::Ok, Words::new("azworkspace-check-certificate-ok"))];
    assert_eq!(state(&ws, DOMAIN), State::Valid);
}

#[test]
fn the_whole_way_in_a_sample_run_the_button_the_ask_the_look_and_a_real_certificate() {
    let mut ws = window();
    ws.services.door = std::sync::Arc::new(SampleDoor::with_mail(mail_with(Certificate::Own)));
    let id = ws.workspace.servers[0].id.clone();
    let mut queue: Vec<ws_jobs::WsJob> = reduce(&mut ws, Act::CheckServer(id.clone())).into_iter().filter_map(|e| if let Effect::Job(job) = e { Some(*job) } else { None }).collect();
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        queue.extend(ws_jobs::apply(&mut ws, answer).jobs);
    }
    // the certificate is a temporary one: the check warns and the button is offered
    assert_eq!(state(&ws, DOMAIN), State::Ready);
    let mut queue: Vec<ws_jobs::WsJob> = reduce(&mut ws, Act::ServerFix(id, Fix::GetCertificate)).into_iter().filter_map(|e| if let Effect::Job(job) = e { Some(*job) } else { None }).collect();
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        queue.extend(ws_jobs::apply(&mut ws, answer).jobs);
    }
    assert_eq!(state(&ws, DOMAIN), State::Valid);
}

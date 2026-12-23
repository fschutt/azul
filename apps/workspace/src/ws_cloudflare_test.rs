use azworkspace_core::{admin_model::sample, limits::Limits};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce, Effect},
    ws_fakes::{CASE_CONNECT, CASE_NO_TEMPLATE, SAMPLE_CF_TOKEN},
    ws_jobs::{self, WsJob},
};

/// The sample workspace with the signing service switched off, as a first release has it: the
/// domain at Cloudflare gets no one-click button and the page offers the key.
fn window() -> Ws {
    let mut services = Services::sample();
    services.signer = None;
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), services, None);
    let services = ws.services.clone();
    let answer = ws_jobs::run(WsJob::Discover { domain: CASE_CONNECT.to_string(), services }, &Limits::default());
    ws_jobs::apply(&mut ws, answer);
    ws
}

/// A press of a button with the work done at once, as the worker would; the jobs the answers ask
/// for are run too.
fn press(ws: &mut Ws, act: Act) {
    let mut queue: Vec<WsJob> = reduce(ws, act)
        .into_iter()
        .filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None })
        .collect();
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        let next = ws_jobs::apply(ws, answer);
        ws.running += next.jobs.len();
        queue.extend(next.jobs);
    }
}

#[test]
fn a_key_is_one_word_of_a_sane_length() {
    let mut ws = window();
    for bad in ["", "   ", "two words", "a\nb", &"x".repeat(300)] {
        ws.drafts.cf_token = bad.to_string();
        assert!(token(&ws).is_err(), "{bad:?}");
    }
    ws.drafts.cf_token = format!("  {SAMPLE_CF_TOKEN}  ");
    assert_eq!(token(&ws).map(|s| s.expose().to_string()), Ok(SAMPLE_CF_TOKEN.to_string()));
}

#[test]
fn a_domain_whose_names_are_at_cloudflare_is_offered_the_key_and_one_at_godaddy_is_not() {
    let ws = window();
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert_eq!(native_preset(&ws, view).map(|p| p.id), Some("cloudflare"));
    let mut other = window();
    let services = other.services.clone();
    let _added = other.workspace.add_domain(CASE_NO_TEMPLATE, &Limits::default());
    let answer = ws_jobs::run(WsJob::Discover { domain: CASE_NO_TEMPLATE.to_string(), services }, &Limits::default());
    ws_jobs::apply(&mut other, answer);
    let view = other.domain_view_of(CASE_NO_TEMPLATE).expect("a view");
    assert_eq!(native_preset(&other, view), None);
}

#[test]
fn the_key_is_checked_and_the_zone_of_the_domain_is_found() {
    let mut ws = window();
    ws.drafts.cf_token = SAMPLE_CF_TOKEN.to_string();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    match &ws.domain_view_of(CASE_CONNECT).expect("a view").cf {
        Cf::Ready { zone, account } => {
            assert_eq!(zone, CASE_CONNECT);
            assert_eq!(account, "Acme");
        }
        other => panic!("the key should work, not {other:?}"),
    }
}

#[test]
fn a_key_the_account_does_not_know_is_said_in_words_and_the_page_stays_calm() {
    let mut ws = window();
    ws.drafts.cf_token = "not-the-key-of-this-account".to_string();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    match &ws.domain_view_of(CASE_CONNECT).expect("a view").cf {
        Cf::Problem(words) => assert_eq!(words.key, "azworkspace-cf-token-denied"),
        other => panic!("the key should be refused, not {other:?}"),
    }
}

#[test]
fn nothing_runs_without_a_key_and_the_card_says_so() {
    let mut ws = window();
    assert!(reduce(&mut ws, Act::CfCheck(CASE_CONNECT.to_string())).is_empty());
    assert!(matches!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Problem(_)));
    assert!(reduce(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), replace: false }).is_empty());
    assert_eq!(ws.running, 0);
}

#[test]
fn the_lines_are_written_a_line_of_the_user_in_the_way_is_left_and_replacing_is_asked_for() {
    let mut ws = window();
    ws.drafts.cf_token = SAMPLE_CF_TOKEN.to_string();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), replace: false });
    let Cf::Done(first) = ws.domain_view_of(CASE_CONNECT).expect("a view").cf.clone() else {
        panic!("the lines should be written");
    };
    assert!(!first.created.is_empty());
    assert_eq!(first.conflicts.len(), 1, "the old SPF line of the user is in the way: {first:?}");
    assert!(first.replaced.is_empty());
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), replace: true });
    let Cf::Done(second) = ws.domain_view_of(CASE_CONNECT).expect("a view").cf.clone() else {
        panic!("the lines should be written");
    };
    assert!(second.conflicts.is_empty());
    assert_eq!(second.replaced.len(), 1);
}

#[test]
fn the_spf_line_that_is_written_keeps_who_sends_for_the_domain_today() {
    use azworkspace_core::dns_records::{Role, State};
    let mut ws = window();
    ws.drafts.cf_token = SAMPLE_CF_TOKEN.to_string();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    assert!(ws.workspace.set_spf_include(CASE_CONNECT, Some("mailgun.org")));
    let entry = ws.workspace.domain_mut(CASE_CONNECT).expect("the domain");
    entry.records.iter_mut().find(|r| r.role == Role::Spf).expect("a line").state = State::Wrong("v=spf1 include:_spf.google.com ~all".to_string());
    let out = reduce(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), replace: true });
    let written = out.iter().find_map(|effect| match effect {
        crate::ws_actions::Effect::Job(job) => match job.as_ref() {
            crate::ws_jobs::WsJob::CfWrite { records, .. } => records.iter().find(|r| r.role == Role::Spf).map(|r| r.value.clone()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(written.as_deref(), Some("v=spf1 include:_spf.google.com include:mailgun.org ~all"));
}

#[test]
fn after_the_writing_the_lines_are_read_back_from_dns_and_turn_green() {
    let mut ws = window();
    ws.drafts.cf_token = SAMPLE_CF_TOKEN.to_string();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), replace: true });
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert!(view.looked_at > 0, "the look came by itself");
    let entry = ws.workspace.domain(CASE_CONNECT).expect("the domain");
    assert!(entry.records.iter().all(|r| r.state == azworkspace_core::dns_records::State::Found), "{:?}", entry.records);
}

#[test]
fn the_key_is_in_no_saved_file_and_no_job_name() {
    let mut ws = window();
    ws.drafts.cf_token = SAMPLE_CF_TOKEN.to_string();
    let effects = reduce(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    for effect in &effects {
        assert!(!format!("{effect:?}").contains(SAMPLE_CF_TOKEN), "{effect:?}");
    }
    let saved = serde_json::to_string(&ws.workspace).expect("the workspace is JSON");
    assert!(!saved.contains(SAMPLE_CF_TOKEN));
}

#[test]
fn taking_the_key_away_empties_the_field_and_the_card() {
    let mut ws = window();
    ws.drafts.cf_token = SAMPLE_CF_TOKEN.to_string();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfForget(CASE_CONNECT.to_string()));
    assert!(ws.drafts.cf_token.is_empty());
    assert_eq!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Idle);
}

#[test]
fn a_zone_that_is_not_active_yet_is_a_calm_line_and_not_a_green_one() {
    let pending = Zone {
        id: "1".to_string(),
        name: "example.org".to_string(),
        status: "pending".to_string(),
        name_servers: Vec::new(),
        account_id: String::new(),
        account_name: "Acme".to_string(),
    };
    assert!(matches!(checked(Ok(pending)), Cf::Problem(words) if words.key == "azworkspace-cf-zone-pending"));
}

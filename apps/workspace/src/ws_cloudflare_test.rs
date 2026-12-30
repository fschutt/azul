use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use azul_storage::transport::{HttpCall, HttpReply, Method};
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

/// Pastes `text` into the field of the card of `domain`.
fn paste(ws: &mut Ws, domain: &str, text: &str) {
    let company = company_of(ws, domain).expect("a company that takes a key");
    ws.keep_draft(&Field::CfToken(KeyFor { domain: domain.to_string(), company }), text);
}

#[test]
fn a_key_is_one_word_of_a_sane_length() {
    let mut ws = window();
    for bad in ["two words", "a\nb", &"x".repeat(300)] {
        paste(&mut ws, CASE_CONNECT, bad);
        assert!(token(&ws, CASE_CONNECT).is_err(), "{bad:?}");
    }
    paste(&mut ws, CASE_CONNECT, &format!("  {SAMPLE_CF_TOKEN}  "));
    assert!(matches!(token(&ws, CASE_CONNECT), Ok((Company::Cloudflare, KeyFrom::Typed(key))) if key.expose() == SAMPLE_CF_TOKEN));
    for empty in ["", "   "] {
        paste(&mut ws, CASE_CONNECT, empty);
        assert!(matches!(token(&ws, CASE_CONNECT), Ok((Company::Cloudflare, KeyFrom::Saved(_)))), "the saved token is taken");
    }
}

#[test]
fn a_domain_at_a_company_the_app_can_write_to_is_offered_the_key_and_one_elsewhere_is_not() {
    let ws = window();
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert_eq!(native_preset(&ws, view).map(|p| p.id), Some("cloudflare"));
    assert_eq!(company_of(&ws, CASE_CONNECT), Some(Company::Cloudflare));
    let mut other = window();
    let services = other.services.clone();
    let _added = other.workspace.add_domain(CASE_NO_TEMPLATE, &Limits::default());
    let answer = ws_jobs::run(WsJob::Discover { domain: CASE_NO_TEMPLATE.to_string(), services }, &Limits::default());
    ws_jobs::apply(&mut other, answer);
    let view = other.domain_view_of(CASE_NO_TEMPLATE).expect("a view");
    assert_eq!(native_preset(&other, view).map(|p| p.id), Some("godaddy"));
    assert_eq!(company_of(&other, CASE_NO_TEMPLATE), Some(Company::Other(ProviderId::GoDaddy)));
    // Strato has no way in for a program: the checklist stays the page
    let mut by_hand = at("Strato");
    let view = by_hand.domain_view(CASE_NO_TEMPLATE).clone();
    assert_eq!(native_preset(&by_hand, &view), None);
    assert_eq!(company_of(&by_hand, CASE_NO_TEMPLATE), None, "a company that takes no key is not Cloudflare");
    assert_eq!(token(&by_hand, CASE_NO_TEMPLATE).map_err(|words| words.key).err().as_deref(), Some("azworkspace-cf-no-company"));
}

#[test]
fn the_key_is_checked_and_the_zone_of_the_domain_is_found() {
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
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
    paste(&mut ws, CASE_CONNECT, "not-the-key-of-this-account");
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    match &ws.domain_view_of(CASE_CONNECT).expect("a view").cf {
        Cf::Problem(words) => assert_eq!(words.key, "azworkspace-cf-token-denied"),
        other => panic!("the key should be refused, not {other:?}"),
    }
}

#[test]
fn with_no_key_in_the_field_the_saved_token_is_taken_and_without_one_the_card_says_so() {
    let mut ws = window();
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    assert!(matches!(&ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Problem(words) if words.key == "azworkspace-cf-no-token"));
    ws.services.keyring.set(&azworkspace_core::connect::zone_token_entry(CASE_CONNECT), SAMPLE_CF_TOKEN).expect("the keyring of the sample");
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    assert!(matches!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Ready { .. }));
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave });
    assert!(matches!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Done(_)));
    assert_eq!(ws.running, 0);
}

#[test]
fn the_lines_are_written_a_line_of_the_user_in_the_way_is_left_and_replacing_is_asked_for() {
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave });
    let Cf::Done(first) = ws.domain_view_of(CASE_CONNECT).expect("a view").cf.clone() else {
        panic!("the lines should be written");
    };
    let first = first.written;
    assert!(!first.created.is_empty());
    assert_eq!(first.conflicts.len(), 1, "the old SPF line of the user is in the way: {first:?}");
    assert!(first.replaced.is_empty());
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Replace });
    let Cf::Done(second) = ws.domain_view_of(CASE_CONNECT).expect("a view").cf.clone() else {
        panic!("the lines should be written");
    };
    let second = second.written;
    assert!(second.conflicts.is_empty());
    assert_eq!(second.replaced.len(), 1);
}

#[test]
fn the_spf_line_that_is_written_keeps_who_sends_for_the_domain_today() {
    use azworkspace_core::dns_records::{Role, State};
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    assert!(ws.workspace.set_spf_include(CASE_CONNECT, Some("mailgun.org")));
    let entry = ws.workspace.domain_mut(CASE_CONNECT).expect("the domain");
    entry.records.iter_mut().find(|r| r.role == Role::Spf).expect("a line").state = State::Wrong("v=spf1 include:_spf.google.com ~all".to_string());
    let out = reduce(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Replace });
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
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Replace });
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert!(view.looked_at > 0, "the look came by itself");
    let entry = ws.workspace.domain(CASE_CONNECT).expect("the domain");
    assert!(entry.records.iter().all(|r| r.state == azworkspace_core::dns_records::State::Found), "{:?}", entry.records);
}

#[test]
fn the_key_is_in_no_saved_file_and_no_job_name() {
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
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
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfForget(CASE_CONNECT.to_string()));
    assert!(ws.drafts.cf_token.text().is_empty());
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
        permissions: Vec::new(),
    };
    assert!(matches!(checked(in_use(Some(pending), CASE_CONNECT)), Cf::Problem(words) if words.key == "azworkspace-cf-zone-pending"));
}

/// The window with a domain whose names are kept at the company `name`, with the lines of the mail server to add.
fn at(name: &str) -> Ws {
    let mut ws = window();
    let _added = ws.workspace.add_domain(CASE_NO_TEMPLATE, &Limits::default());
    let server = crate::ws_lines::mail_server(&ws.workspace).map(|s| s.id.clone()).expect("a mail server");
    ws.workspace.plan_mail_records(CASE_NO_TEMPLATE, &server).expect("the lines");
    ws.workspace.domain_mut(CASE_NO_TEMPLATE).expect("the domain").provider = Some(name.to_string());
    ws.domain_view(CASE_NO_TEMPLATE);
    open(&mut ws, Some(CASE_NO_TEMPLATE.to_string()));
    ws
}

/// The key the stand-in for Gandi knows.
const GANDI_KEY: &str = "gandi-sample-key-0000";

/// Gandi, one domain of it: the sets of lines by `name/TYPE`.
#[derive(Default)]
struct Gandi {
    sets: Mutex<BTreeMap<String, Vec<String>>>,
}

impl Transport for Gandi {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let reply = |status: u16, body: serde_json::Value| HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() };
        let base = format!("https://api.gandi.net/v5/livedns/domains/{CASE_NO_TEMPLATE}");
        let Some(path) = call.url.strip_prefix(base.as_str()) else { return Err(format!("asked {}", call.url)) };
        if !call.headers.iter().any(|(name, value)| name == "Authorization" && value == &format!("Bearer {GANDI_KEY}")) {
            return Ok(reply(401, serde_json::json!({ "message": "no" })));
        }
        let mut sets = self.sets.lock().expect("the sets");
        let path = path.split('?').next().unwrap_or_default();
        let body = serde_json::from_slice::<serde_json::Value>(&call.body).unwrap_or_default();
        let values = || body["rrset_values"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>();
        Ok(match (&call.method, path) {
            (Method::Get, "") => reply(200, serde_json::json!({ "fqdn": CASE_NO_TEMPLATE })),
            (Method::Get, "/records") => {
                let all: Vec<serde_json::Value> = sets
                    .iter()
                    .filter_map(|(key, values)| key.rsplit_once('/').map(|(name, kind)| serde_json::json!({ "rrset_name": name, "rrset_type": kind, "rrset_ttl": 300, "rrset_values": values })))
                    .collect();
                reply(200, serde_json::Value::Array(all))
            }
            (Method::Post, "/records") => {
                sets.insert(format!("{}/{}", body["rrset_name"].as_str().unwrap_or_default(), body["rrset_type"].as_str().unwrap_or_default()), values());
                reply(201, serde_json::json!({ "message": "made" }))
            }
            (method, path) => {
                let key = path.trim_start_matches("/records/").to_string();
                match (method, sets.get(&key).cloned()) {
                    (Method::Get, Some(values)) => reply(200, serde_json::json!({ "rrset_ttl": 300, "rrset_values": values })),
                    (Method::Put, _) => {
                        sets.insert(key, values());
                        reply(201, serde_json::json!({ "message": "made" }))
                    }
                    (Method::Delete, Some(_)) => {
                        sets.remove(&key);
                        reply(204, serde_json::Value::Null)
                    }
                    _ => reply(404, serde_json::json!({ "message": "not here" })),
                }
            }
        })
    }
}

#[test]
fn the_lines_of_a_domain_at_gandi_are_written_with_the_key_of_gandi() {
    let mut ws = at("Gandi");
    let gandi = Arc::new(Gandi::default());
    gandi.sets.lock().expect("the sets").insert("@/TXT".to_string(), vec!["\"google-site-verification=abc\"".to_string(), "\"v=spf1 include:_spf.old.example -all\"".to_string()]);
    ws.services.http = gandi.clone();
    paste(&mut ws, CASE_NO_TEMPLATE, "another-key");
    press(&mut ws, Act::CfCheck(CASE_NO_TEMPLATE.to_string()));
    assert!(matches!(&ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf, Cf::Problem(words) if words.get("provider") == Some("Gandi")), "the wrong key");
    paste(&mut ws, CASE_NO_TEMPLATE, GANDI_KEY);
    press(&mut ws, Act::CfCheck(CASE_NO_TEMPLATE.to_string()));
    assert_eq!(ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf, Cf::ReadyAt { company: ProviderId::Gandi });
    press(&mut ws, Act::CfWrite { domain: CASE_NO_TEMPLATE.to_string(), in_the_way: InTheWay::Leave });
    let Cf::Done(first) = ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf.clone() else {
        panic!("the lines should be written, not {:?}", ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf);
    };
    assert_eq!(first.written.conflicts.len(), 1, "the user's own SPF line is in the way: {first:?}");
    assert!(first.written.created.len() > 1, "{first:?}");
    assert!(gandi.sets.lock().expect("the sets")["@/TXT"].iter().any(|v| v.contains("_spf.old.example")), "it is left alone");
    press(&mut ws, Act::CfWrite { domain: CASE_NO_TEMPLATE.to_string(), in_the_way: InTheWay::Replace });
    let Cf::Done(second) = ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf.clone() else {
        panic!("the lines should be written");
    };
    assert!(second.written.conflicts.is_empty() && second.written.kept.len() >= first.written.created.len(), "{second:?}");
    let sets = gandi.sets.lock().expect("the sets");
    // one new SPF line for the old one: our server is in it, and who sent for the domain before goes on sending
    assert!(sets["@/TXT"].contains(&"\"v=spf1 include:_spf.old.example mx -all\"".to_string()), "{:?}", sets["@/TXT"]);
    assert!(sets["@/TXT"].iter().any(|v| v.contains("google-site-verification")), "the other line of the same set stays: {:?}", sets["@/TXT"]);
    assert_eq!(sets["@/TXT"].iter().filter(|v| v.contains("v=spf1")).count(), 1, "{:?}", sets["@/TXT"]);
}

#[test]
fn a_company_with_a_key_of_several_parts_says_which_one_is_missing() {
    let mut ws = at("OVHcloud");
    assert_eq!(company_of(&ws, CASE_NO_TEMPLATE), Some(Company::Other(ProviderId::Ovh)));
    paste(&mut ws, CASE_NO_TEMPLATE, "app-key app-secret");
    assert_eq!(token(&ws, CASE_NO_TEMPLATE).map_err(|words| words.key.clone()).err().as_deref(), Some("azworkspace-prov-key-missing"));
    paste(&mut ws, CASE_NO_TEMPLATE, "app-key app-secret consumer-key");
    assert!(token(&ws, CASE_NO_TEMPLATE).is_ok(), "the region has a default");
}

#[test]
fn a_key_pasted_for_one_domain_is_not_in_the_field_of_the_next_one() {
    let mut ws = window();
    press(&mut ws, Act::OpenDomain(CASE_CONNECT.to_string()));
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::OpenDomain(CASE_CONNECT.to_string()));
    assert_eq!(ws.drafts.cf_token.text(), SAMPLE_CF_TOKEN, "the same domain once more");
    let _added = ws.workspace.add_domain(CASE_NO_TEMPLATE, &Limits::default());
    press(&mut ws, Act::OpenDomain(CASE_NO_TEMPLATE.to_string()));
    assert!(ws.drafts.cf_token.text().is_empty(), "the key of Cloudflare is not sent to GoDaddy");
    assert_eq!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Idle, "without its key it is to be checked again");
}

#[test]
fn a_key_is_sent_only_for_the_domain_and_to_the_company_it_was_pasted_for() {
    let mut ws = at("Gandi");
    paste(&mut ws, CASE_NO_TEMPLATE, GANDI_KEY);
    assert!(token(&ws, CASE_NO_TEMPLATE).is_ok());
    // the field of the Cloudflare domain is empty, so the saved Cloudflare token is used, and not the key typed for Gandi
    assert!(matches!(token(&ws, CASE_CONNECT), Ok((Company::Cloudflare, KeyFrom::Saved(_)))), "the domain at Cloudflare does not get it");
    ws.domain_view(CASE_NO_TEMPLATE).cf = Cf::ReadyAt { company: ProviderId::Gandi };
    // its names moved to another company while the key was in the field
    ws.workspace.domain_mut(CASE_NO_TEMPLATE).expect("the domain").provider = Some("Hetzner".to_string());
    assert_eq!(company_of(&ws, CASE_NO_TEMPLATE), Some(Company::Other(ProviderId::Hetzner)));
    assert!(matches!(token(&ws, CASE_NO_TEMPLATE), Ok((Company::Other(ProviderId::Hetzner), KeyFrom::Saved(_)))), "Hetzner does not get the key of Gandi");
    assert!(reduce(&mut ws, Act::CfWrite { domain: CASE_NO_TEMPLATE.to_string(), in_the_way: InTheWay::Replace }).is_empty());
}

#[test]
fn a_page_that_opens_the_names_of_a_domain_empties_the_field_too() {
    let mut ws = window();
    press(&mut ws, Act::OpenDomain(CASE_CONNECT.to_string()));
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    let _added = ws.workspace.add_domain(CASE_NO_TEMPLATE, &Limits::default());
    press(&mut ws, Act::Mail(crate::ws_mail_work::MailAct::Reputation(crate::ws_mail_reputation::RepAct::FixDns(CASE_NO_TEMPLATE.to_string()))));
    assert_eq!(current_domain(&ws).as_deref(), Some(CASE_NO_TEMPLATE));
    assert!(ws.drafts.cf_token.text().is_empty());
}

#[test]
fn nothing_of_the_old_company_stays_on_the_card_when_another_one_keeps_the_names() {
    let mut ws = at("Gandi");
    ws.domain_view(CASE_NO_TEMPLATE).cf = Cf::ReadyAt { company: ProviderId::Gandi };
    // the look at the name servers says GoDaddy
    let services = ws.services.clone();
    let answer = ws_jobs::run(WsJob::Discover { domain: CASE_NO_TEMPLATE.to_string(), services }, &Limits::default());
    ws_jobs::apply(&mut ws, answer);
    assert_eq!(company_of(&ws, CASE_NO_TEMPLATE), Some(Company::Other(ProviderId::GoDaddy)));
    assert_eq!(ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf, Cf::Idle);
    // the key that is being pasted for another domain stays
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    company_changed(&mut ws, CASE_NO_TEMPLATE);
    assert_eq!(ws.drafts.cf_token.text(), SAMPLE_CF_TOKEN);
    // an answer of Gandi that was still on its way
    let late = ws_jobs::WsResult::CfChecked { domain: CASE_NO_TEMPLATE.to_string(), company: Company::Other(ProviderId::Gandi), key: KeyFrom::Saved(ws.saved_tokens), result: Ok(Works::At(ProviderId::Gandi)) };
    ws_jobs::apply(&mut ws, late);
    assert_eq!(ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf, Cf::Idle);
}

/// Another key than the checked one is never written with, neither by a button that was drawn before nor by an answer that comes late.
#[test]
fn a_key_that_was_not_checked_writes_nothing() {
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    let key = token(&ws, CASE_CONNECT).expect("a key").1;
    paste(&mut ws, CASE_CONNECT, "");
    let write = Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave };
    assert!(reduce(&mut ws, write.clone()).is_empty());
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-cf-need-check"));
    let late = ws_jobs::WsResult::CfChecked { domain: CASE_CONNECT.to_string(), company: Company::Cloudflare, key, result: Ok(Works::At(ProviderId::Gandi)) };
    ws_jobs::apply(&mut ws, late);
    assert_eq!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Idle);
    assert!(reduce(&mut ws, write).is_empty());
}

/// What was written stays on the card. The next write needs a key that was checked: neither the saved one that takes the place of a pasted
/// one, nor one that was typed while the write ran.
#[test]
fn after_a_write_another_key_is_checked_first() {
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    let write = Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave };
    press(&mut ws, write.clone());
    assert!(ws.domain_view_of(CASE_CONNECT).is_some_and(may_write), "the same key once more");
    let _added = ws.workspace.add_domain(CASE_NO_TEMPLATE, &Limits::default());
    press(&mut ws, Act::OpenDomain(CASE_NO_TEMPLATE.to_string()));
    press(&mut ws, Act::OpenDomain(CASE_CONNECT.to_string()));
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert!(!may_write(view));
    let Cf::Done(report) = view.cf.clone() else { panic!("the report stays on the card, not {:?}", view.cf) };
    assert!(reduce(&mut ws, write.clone()).is_empty());

    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    let running = reduce(&mut ws, write);
    assert_eq!(running.len(), 1);
    paste(&mut ws, CASE_CONNECT, "another-key");
    let end = ws_jobs::WsResult::CfWritten { domain: CASE_CONNECT.to_string(), company: Company::Cloudflare, result: Ok(*report) };
    ws_jobs::apply(&mut ws, end);
    assert!(!ws.domain_view_of(CASE_CONNECT).is_some_and(may_write));
}

/// The pasted key goes when somebody signs out, and with it what was checked: the saved token that is taken after that was not.
#[test]
fn after_a_sign_out_the_key_is_checked_again() {
    let mut ws = window();
    ws.services.keyring.set(&azworkspace_core::connect::zone_token_entry(CASE_CONNECT), "another-token").expect("the keyring of the sample");
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    assert!(ws.domain_view_of(CASE_CONNECT).is_some_and(may_write));
    ws.lock();
    assert!(ws.drafts.cf_token.text().is_empty());
    assert!(!ws.domain_view_of(CASE_CONNECT).is_some_and(may_write));
}

/// A write reads the saved token when it runs. One that took the place of the checked one meanwhile is checked before the first record: here
/// it has run out, and the simulated account would still write with it.
#[test]
fn a_saved_token_that_was_replaced_while_the_write_waited_is_checked_before_the_first_record() {
    use azworkspace_testbeds::{
        cloudflare_sim::{CloudflareSim, Token},
        net::VirtualNet,
    };
    let entry = azworkspace_core::connect::zone_token_entry(CASE_CONNECT);
    let ws = window();
    let sim = CloudflareSim::new();
    let zone = sim.add_zone(CASE_CONNECT, "active");
    sim.add_token("good-token-0123456789");
    sim.add_token_with(Token { value: "old-token-0123456789".to_string(), status: "expired".to_string(), can_read: true, can_edit: true });
    let net = VirtualNet::new();
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    let wanted = Wanted { zone: CASE_CONNECT.to_string(), records: ws.workspace.lines_to_have(CASE_CONNECT), template: None };
    let keyring = ws.services.keyring.as_ref();
    let write = |token: &str| {
        keyring.set(&entry, token).expect("the keyring of the sample");
        write_from(&net, keyring, &Limits::default(), &wanted, Company::Cloudflare, KeyFrom::Saved(ws.saved_tokens), InTheWay::Leave)
    };
    assert_eq!(write("old-token-0123456789").expect_err("a token that has run out").key, "azworkspace-cf-token-inactive");
    assert!(sim.records(&zone).is_empty(), "nothing was written with it");
    write("good-token-0123456789").expect("the lines are written");
    assert!(!sim.records(&zone).is_empty());
}

/// The card stands on the saved token, and that one is taken away or replaced: from "Advanced" of this domain or of another one, also while
/// a check of the old one runs.
#[test]
fn a_changed_keychain_is_checked_again_before_anything_is_written() {
    let entry = azworkspace_core::connect::zone_token_entry(CASE_CONNECT);
    let mut ws = window();
    ws.services.keyring.set(&entry, SAMPLE_CF_TOKEN).expect("the keyring of the sample");
    let write = Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave };
    let answers = [
        crate::ws_zone::Answer::Removed(Ok(())),
        crate::ws_zone::Answer::Removed(Err(Words::new("azworkspace-zone-keychain"))),
        crate::ws_zone::Answer::Kept(Err(Words::new("azworkspace-zone-keychain"))),
    ];
    for answer in answers {
        press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
        assert!(ws.domain_view_of(CASE_CONNECT).is_some_and(may_write));
        let mut running = reduce(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
        // the part was closed by then: its flow is another one
        let closed = ws.zone_ui.flow.wrapping_add(1);
        let _next = crate::ws_host_zone::apply(&mut ws, closed, answer);
        assert!(!ws.domain_view_of(CASE_CONNECT).is_some_and(may_write));
        assert!(reduce(&mut ws, write.clone()).is_empty());
        let Some(Effect::Job(job)) = running.pop() else { panic!("the check is a job") };
        let late = ws_jobs::run(*job, &Limits::default());
        ws_jobs::apply(&mut ws, late);
        assert!(!ws.domain_view_of(CASE_CONNECT).is_some_and(may_write), "a check of the token that was there before");
    }
}

/// One press for the lines, one of its own for the mail.
#[test]
fn the_mail_moves_with_a_button_of_its_own() {
    use azworkspace_core::{admin_model::Mailbox, dns_records::{MailMove, Role, State}};
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    let entry = ws.workspace.domain_mut(CASE_CONNECT).expect("the domain");
    entry.mail_move = MailMove::NotYet;
    entry.records.iter_mut().find(|r| r.role == Role::MailExchanger).expect("a line").state = State::Wrong("1 aspmx.l.google.com".to_string());
    let written = |ws: &mut Ws, act: Act| {
        reduce(ws, act).into_iter().find_map(|effect| match effect {
            Effect::Job(job) => match *job {
                WsJob::CfWrite { records, in_the_way, .. } => Some((records.iter().any(|r| r.role == Role::MailExchanger), in_the_way)),
                _ => None,
            },
            _ => None,
        })
    };
    let replace = Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Replace };
    assert_eq!(written(&mut ws, replace.clone()), Some((false, InTheWay::Replace)));
    ws.workspace.people.iter_mut().filter_map(|p| p.mail.as_mut()).for_each(|mail| mail.mailbox = Mailbox::No);
    assert_eq!(written(&mut ws, Act::MoveMail(CASE_CONNECT.to_string())), None, "nobody has a mailbox there");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-move-no-mailbox"));
    // two people have an address there, and one of them would lose mail
    ws.workspace.people.iter_mut().find_map(|p| p.mail.as_mut()).expect("somebody with an address").mailbox = Mailbox::Yes;
    assert_eq!(written(&mut ws, Act::MoveMail(CASE_CONNECT.to_string())), None);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-move-without"));
    ws.workspace.people.iter_mut().filter_map(|p| p.mail.as_mut()).for_each(|mail| mail.mailbox = Mailbox::Yes);
    assert_eq!(written(&mut ws, Act::MoveMail(CASE_CONNECT.to_string())), Some((true, InTheWay::ReplaceAndMoveMail)));
    assert_eq!(written(&mut ws, replace), Some((true, InTheWay::ReplaceAndMoveMail)), "agreed once");
}

/// The company cannot be reached when "Move mail" is pressed: the card with that button is gone by then, and the one of the key offers it.
#[test]
fn a_move_of_the_mail_that_did_not_get_through_is_offered_again() {
    use azworkspace_core::{admin_model::Mailbox, dns_records::{MailMove, Role, State}};
    use azworkspace_testbeds::{cloudflare_sim::CloudflareSim, net::VirtualNet};
    const THEIRS: &str = "aspmx.l.google.com";
    let sim = CloudflareSim::new();
    let zone = sim.add_zone(CASE_CONNECT, "active");
    sim.add_token(SAMPLE_CF_TOKEN);
    sim.put_record(&zone, "MX", CASE_CONNECT, THEIRS, Some(1), None);
    let net = VirtualNet::new();
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    let mail_arrives_at = || sim.records(&zone).into_iter().filter(|(kind, ..)| kind == "MX").map(|(_, _, content, ..)| content).collect::<Vec<String>>();
    let mut ws = window();
    ws.services.http = Arc::new(net);
    ws.workspace.people.iter_mut().filter_map(|p| p.mail.as_mut()).for_each(|mail| mail.mailbox = Mailbox::Yes);
    let entry = ws.workspace.domain_mut(CASE_CONNECT).expect("the domain");
    entry.mail_move = MailMove::NotYet;
    entry.records.iter_mut().find(|r| r.role == Role::MailExchanger).expect("a line").state = State::Wrong(format!("1 {THEIRS}"));
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    sim.fail_next(1);
    press(&mut ws, Act::MoveMail(CASE_CONNECT.to_string()));
    assert!(matches!(&ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Problem(_)));
    assert!(ws.workspace.domain(CASE_CONNECT).expect("the domain").mail_waits_at().is_none(), "its own button is gone");

    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave });
    let Cf::Done(report) = ws.domain_view_of(CASE_CONNECT).expect("a view").cf.clone() else { panic!("the lines should be written") };
    // the card has the button "Replace DNS records" as soon as a record is in the way
    assert_eq!(report.written.conflicts, [format!("MX {CASE_CONNECT}")]);
    assert_eq!(mail_arrives_at(), [THEIRS]);
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Replace });
    assert_eq!(mail_arrives_at(), [azworkspace_core::dns_records::mail_host(CASE_CONNECT)]);
}

/// "Save" on the card of the mail: the website of the same domain and "Advanced" find the token, and the card goes on without the field.
#[test]
fn s1043_a_token_saved_for_the_mail_is_found_for_the_website_too() {
    let mut ws = window();
    paste(&mut ws, CASE_CONNECT, SAMPLE_CF_TOKEN);
    let keep = Act::CfKeep(CASE_CONNECT.to_string());
    assert!(reduce(&mut ws, keep.clone()).is_empty(), "a key that was not checked is not saved");
    press(&mut ws, Act::CfCheck(CASE_CONNECT.to_string()));
    let keyring = ws.services.keyring.clone();
    assert!(matches!(ws_zone::load(keyring.as_ref(), CASE_CONNECT), Ok(LoadEnd::Nothing)), "a check alone saves nothing");
    press(&mut ws, keep);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-cf-key-saved"));
    assert!(ws.drafts.cf_token.text().is_empty());
    assert!(matches!(ws_zone::load(keyring.as_ref(), CASE_CONNECT), Ok(LoadEnd::Found(kept)) if kept.token.expose() == SAMPLE_CF_TOKEN));
    assert!(ws.domain_view_of(CASE_CONNECT).is_some_and(may_write), "it is the key that was checked");
    press(&mut ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), in_the_way: InTheWay::Leave });
    assert!(matches!(ws.domain_view_of(CASE_CONNECT).expect("a view").cf, Cf::Done(_)), "the lines are written with the saved one");
}

/// The same with the key of another company: the website page reads this entry (`SavedKey`), and what it saved is used here.
#[test]
fn s1043_a_saved_key_of_another_company_is_used_when_the_field_is_empty() {
    let mut ws = at("Gandi");
    ws.services.http = Arc::new(Gandi::default());
    let keyring = ws.services.keyring.clone();
    press(&mut ws, Act::CfCheck(CASE_NO_TEMPLATE.to_string()));
    assert!(matches!(&ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf, Cf::Problem(words) if words.key == "azworkspace-pageconnect-no-provider-key"));
    paste(&mut ws, CASE_NO_TEMPLATE, GANDI_KEY);
    press(&mut ws, Act::CfCheck(CASE_NO_TEMPLATE.to_string()));
    press(&mut ws, Act::CfKeep(CASE_NO_TEMPLATE.to_string()));
    let saved = SavedKey::load(ProviderId::Gandi, keyring.as_ref()).expect("readable").expect("a saved key");
    assert_eq!(saved.fields.iter().map(|(_, value)| value.as_str()).collect::<Vec<_>>(), [GANDI_KEY]);
    // a later visit with the empty field
    ws.domain_view(CASE_NO_TEMPLATE).cf_key = KeyCheck::Open;
    press(&mut ws, Act::CfCheck(CASE_NO_TEMPLATE.to_string()));
    assert_eq!(ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").cf, Cf::ReadyAt { company: ProviderId::Gandi });
    assert!(ws.domain_view_of(CASE_NO_TEMPLATE).is_some_and(may_write));
}

/// The key stopped working between the check and "Save", or another one was typed meanwhile: the saved key that works stays, and what is in
/// the field is not taken for checked.
#[test]
fn s1043_only_a_key_that_works_takes_the_place_of_the_saved_one() {
    let mut ws = at("Gandi");
    ws.services.http = Arc::new(Gandi::default());
    let keyring = ws.services.keyring.clone();
    SavedKey::new(ProviderId::Gandi, &pasted_fields(ProviderId::Gandi, GANDI_KEY).expect("its fields")).expect("a key").save(keyring.as_ref()).expect("the keyring of the sample");
    let company = Company::Other(ProviderId::Gandi);
    let refused = keep(ws.services.http.as_ref(), keyring.as_ref(), &Limits::default(), CASE_NO_TEMPLATE, company, &Secret::new("a-key-that-ended"));
    assert!(refused.is_err());
    let saved = SavedKey::load(ProviderId::Gandi, keyring.as_ref()).expect("readable").expect("a saved key");
    assert_eq!(saved.fields.iter().map(|(_, value)| value.as_str()).collect::<Vec<_>>(), [GANDI_KEY]);

    paste(&mut ws, CASE_NO_TEMPLATE, GANDI_KEY);
    press(&mut ws, Act::CfCheck(CASE_NO_TEMPLATE.to_string()));
    paste(&mut ws, CASE_NO_TEMPLATE, "typed-while-it-was-saved");
    let late = ws_jobs::WsResult::CfKept { domain: CASE_NO_TEMPLATE.to_string(), company, typed: Secret::new(GANDI_KEY), result: Ok(()) };
    ws_jobs::apply(&mut ws, late);
    assert_eq!(ws.drafts.cf_token.text(), "typed-while-it-was-saved");
    assert!(!ws.domain_view_of(CASE_NO_TEMPLATE).is_some_and(may_write));
}

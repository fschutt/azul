use azul_crypto::{
    registry::SUITE_CLASSIC,
    rng::testing::SeqRng,
    sig::{default_suite, sig_keygen, VerifyKeys},
};

use super::*;
use crate::{
    admin_model::{sample, NewServer, ServerRole},
    limits::Limits,
    runners::RunnersCtx,
};

const ANNA: &str = "anna@example.org";

fn keys() -> (VerifyKeys, SigningKeys) {
    sig_keygen(default_suite(false), &mut SeqRng::counting(1, 4096)).expect("a key pair")
}

fn rng() -> SeqRng {
    SeqRng::counting(9, 8192)
}

/// The sample with two runners, a secret and an agent given to the first.
fn workspace() -> (Workspace, Vec<String>) {
    let limits = Limits::default();
    let c = RunnersCtx { actor: ANNA, today: 20_833, limits: &limits };
    let mut ws = sample();
    let mut ids = Vec::new();
    for (name, host) in [("runner-2", "198.51.100.8"), ("runner-1", "198.51.100.7")] {
        let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
        ids.push(ws.add_server(new, &limits).expect("a runner").id);
    }
    let secret = ws.add_secret(&c, "Pages deploy key").expect("a secret").id;
    ws.add_secret(&c, "Package registry token").expect("a secret");
    let agent = ws.add_agent(&c, "Docs agent").expect("an agent").id;
    ws.confirm_agent(&c, &agent).expect("a confirmation");
    ws.set_secret_access(&c, &ids[0], &secret, true).expect("a switch");
    ws.set_agent_access(&c, &ids[0], &agent, true).expect("a switch");
    ws.set_team_offload(&c, &ids[0], true).expect("a switch");
    (ws, ids)
}

fn error(result: Outcome<impl std::fmt::Debug>) -> Words {
    result.expect_err("a refusal")
}

// ---- the document ----

#[test]
fn the_document_holds_names_and_never_ids_or_values() {
    let (ws, ids) = workspace();
    let doc = settings_doc(&ws);
    assert_eq!(doc.fmt_ver, SETTINGS_FMT);
    assert_eq!(doc.rev, ws.runners.rev);
    assert_eq!(doc.runners.len(), 2, "the runners and not the mail server");
    let first = doc.runners.iter().find(|r| r.runner == ids[0]).expect("the first runner");
    assert_eq!(first.secrets, vec!["Pages deploy key".to_string()]);
    assert_eq!(first.agents, vec!["Docs agent".to_string()]);
    assert!(first.team_offload && !first.compute && first.compute_idle_only);
    let text = String::from_utf8(doc_bytes(&doc)).expect("text");
    assert!(!text.contains("sec-1") && !text.contains("agt-3"), "the ids of the secrets and agents are not in the file");
}

#[test]
fn the_runners_come_sorted_by_id_so_the_same_decisions_are_the_same_bytes() {
    let (ws, ids) = workspace();
    let doc = settings_doc(&ws);
    let listed: Vec<&str> = doc.runners.iter().map(|r| r.runner.as_str()).collect();
    let mut sorted = ids.iter().map(String::as_str).collect::<Vec<_>>();
    sorted.sort_unstable();
    assert_eq!(listed, sorted);
    assert_eq!(doc_bytes(&doc), doc_bytes(&settings_doc(&ws)));
}

#[test]
fn the_order_the_secrets_were_given_in_does_not_change_the_bytes() {
    let (mut one, ids) = workspace();
    let (mut other, _) = workspace();
    let limits = Limits::default();
    let c = RunnersCtx { actor: ANNA, today: 20_833, limits: &limits };
    one.set_secret_access(&c, &ids[0], "sec-2", true).expect("a switch");
    other.set_secret_access(&c, &ids[0], "sec-2", false).expect("a switch");
    other.set_secret_access(&c, &ids[0], "sec-1", false).expect("a switch");
    other.set_secret_access(&c, &ids[0], "sec-2", true).expect("a switch");
    other.set_secret_access(&c, &ids[0], "sec-1", true).expect("a switch");
    one.runners.rev = other.runners.rev;
    assert_eq!(doc_bytes(&settings_doc(&one)), doc_bytes(&settings_doc(&other)));
}

// ---- signing and reading ----

#[test]
fn a_signed_file_is_read_again_and_gives_the_document_that_was_signed() {
    let (ws, _) = workspace();
    let (public, secret) = keys();
    let signed = sign_settings(&ws, &Policy::default(), &secret, &mut rng()).expect("a signature");
    assert_eq!(signed.signatures.len(), 1);
    assert_eq!(signed.header.kind().expect("a kind"), Kind::File);
    let doc = open_settings(&signed, &Policy::default(), &public).expect("a verified file");
    assert_eq!(doc, settings_doc(&ws));
    let text = serde_json::to_string(&signed).expect("the file");
    let back: SignedSettings = serde_json::from_str(&text).expect("the file read");
    assert_eq!(back, signed);
}

#[test]
fn a_document_that_was_changed_after_it_was_signed_is_refused() {
    let (ws, _) = workspace();
    let (public, secret) = keys();
    let mut signed = sign_settings(&ws, &Policy::default(), &secret, &mut rng()).expect("a signature");
    let text = String::from_utf8(STANDARD.decode(&signed.document).expect("base64")).expect("text");
    signed.document = STANDARD.encode(text.replace("Pages deploy key", "Everything key"));
    let refusal = error(open_settings(&signed, &Policy::default(), &public));
    assert_eq!(refusal.key, "azworkspace-runners-settings-unverified");
    assert_eq!(refusal.get("why"), Some("bad-signature"));
}

#[test]
fn a_file_with_no_signature_or_with_one_of_a_key_nobody_knows_is_refused() {
    let (ws, _) = workspace();
    let (public, secret) = keys();
    let mut signed = sign_settings(&ws, &Policy::default(), &secret, &mut rng()).expect("a signature");
    let stranger = sig_keygen(default_suite(false), &mut SeqRng::counting(77, 4096)).expect("a key pair").0;
    let refusal = error(open_settings(&signed, &Policy::default(), &stranger));
    assert_eq!((refusal.key.as_str(), refusal.get("why")), ("azworkspace-runners-settings-unverified", Some("unknown-key")));
    signed.signatures.clear();
    let refusal = error(open_settings(&signed, &Policy::default(), &public));
    assert_eq!((refusal.key.as_str(), refusal.get("why")), ("azworkspace-runners-settings-unverified", Some("no-signature")));
}

#[test]
fn a_file_that_is_not_one_is_refused_in_words_and_does_not_crash() {
    let (ws, _) = workspace();
    let (public, secret) = keys();
    let signed = sign_settings(&ws, &Policy::default(), &secret, &mut rng()).expect("a signature");
    let policy = Policy::default();
    let mut file = signed.clone();
    file.document = "not base64 at all !!".to_string();
    assert_eq!(error(open_settings(&file, &policy, &public)).key, "azworkspace-runners-settings-bad");
    let mut file = signed.clone();
    file.signatures = vec!["AAAA".to_string()];
    assert_eq!(error(open_settings(&file, &policy, &public)).key, "azworkspace-runners-settings-bad");
    let mut file = signed.clone();
    file.header = Header::plain(Kind::Pack, 1);
    assert_eq!(error(open_settings(&file, &policy, &public)).key, "azworkspace-runners-settings-bad");
    let mut file = signed;
    file.document = "A".repeat(MAX_SETTINGS_BYTES * 2);
    assert_eq!(error(open_settings(&file, &policy, &public)).key, "azworkspace-runners-settings-too-big");
}

#[test]
fn a_document_of_a_newer_layout_is_refused_with_the_number() {
    let (ws, _) = workspace();
    let (public, secret) = keys();
    let mut doc = settings_doc(&ws);
    doc.fmt_ver = SETTINGS_FMT + 1;
    let bytes = doc_bytes(&doc);
    let set = sig::sign(&Policy::default(), &secret, SETTINGS_DOMAIN, &bytes, &mut rng()).expect("a signature");
    let signed = SignedSettings { header: Header::plain(Kind::File, SETTINGS_FMT), document: STANDARD.encode(&bytes), signatures: vec![STANDARD.encode(set.to_bytes())] };
    let refusal = error(open_settings(&signed, &Policy::default(), &public));
    assert_eq!(refusal.key, "azworkspace-runners-settings-too-new");
    assert_eq!(refusal.get("version"), Some("2"));
}

#[test]
fn a_signature_made_for_another_purpose_does_not_open_the_settings() {
    let (ws, _) = workspace();
    let (public, secret) = keys();
    let bytes = doc_bytes(&settings_doc(&ws));
    let set = sig::sign(&Policy::default(), &secret, "some-other-domain", &bytes, &mut rng()).expect("a signature");
    let signed = SignedSettings { header: Header::plain(Kind::File, SETTINGS_FMT), document: STANDARD.encode(&bytes), signatures: vec![STANDARD.encode(set.to_bytes())] };
    assert_eq!(error(open_settings(&signed, &Policy::default(), &public)).get("why"), Some("bad-signature"));
}

#[test]
fn a_suite_the_policy_does_not_write_is_refused_with_the_code_of_the_reason() {
    let (ws, _) = workspace();
    let weak = sig_keygen(SUITE_CLASSIC, &mut SeqRng::counting(1, 4096)).expect("a key pair").1;
    let refusal = error(sign_settings(&ws, &Policy::default(), &weak, &mut rng()));
    assert_eq!(refusal.key, "azworkspace-runners-sign-failed");
    assert!(refusal.get("why").is_some_and(|why| !why.is_empty()));
}

#[test]
fn a_stronger_signature_goes_beside_the_first_and_only_for_the_document_that_was_signed() {
    let (mut ws, _) = workspace();
    let (public, secret) = keys();
    let first = sign_settings(&ws, &Policy::default(), &secret, &mut rng()).expect("a signature");
    let both = countersign_settings(&first, &ws, &Policy::default(), &secret, &mut rng()).expect("a second set");
    assert_eq!(both.signatures.len(), 2);
    assert_eq!(both.document, first.document);
    assert!(open_settings(&both, &Policy::default(), &public).is_ok());
    let limits = Limits::default();
    let c = RunnersCtx { actor: ANNA, today: 20_833, limits: &limits };
    ws.add_secret(&c, "A newer secret").expect("a secret");
    assert_eq!(error(countersign_settings(&first, &ws, &Policy::default(), &secret, &mut rng())).key, "azworkspace-runners-settings-changed");
}

// ---- what a runner does with a job ----

fn ask(kind: JobKind) -> JobAsk {
    JobAsk { kind, agent: None, secrets: Vec::new(), offloaded: false }
}

fn doc_and_first() -> (SettingsDoc, String) {
    let (ws, ids) = workspace();
    (settings_doc(&ws), ids[0].clone())
}

#[test]
fn a_job_that_matches_is_taken() {
    let (doc, first) = doc_and_first();
    let job = JobAsk { kind: JobKind::Build, agent: Some("Docs agent".to_string()), secrets: vec!["Pages deploy key".to_string()], offloaded: true };
    assert!(runner_decides(&doc, &first, &job).is_ok());
    assert!(runner_decides(&doc, &first, &ask(JobKind::Test)).is_ok(), "a job with no agent and no secret needs nothing listed");
}

#[test]
fn a_job_that_does_not_match_is_refused_for_the_reason_it_does_not() {
    let (doc, first) = doc_and_first();
    let refused = |job: &JobAsk| error(runner_decides(&doc, &first, job));
    assert_eq!(error(runner_decides(&doc, "srv-none", &ask(JobKind::Build))).key, "azworkspace-runners-job-unknown-runner");
    let job = JobAsk { agent: Some("Release agent".to_string()), ..ask(JobKind::Build) };
    let refusal = refused(&job);
    assert_eq!((refusal.key.as_str(), refusal.get("name")), ("azworkspace-runners-job-agent", Some("Release agent")));
    let job = JobAsk { secrets: vec!["Package registry token".to_string()], ..ask(JobKind::Build) };
    let refusal = refused(&job);
    assert_eq!((refusal.key.as_str(), refusal.get("name")), ("azworkspace-runners-job-secret", Some("Package registry token")));
    assert_eq!(refused(&ask(JobKind::Compute)).key, "azworkspace-runners-job-compute-off");
}

#[test]
fn a_runner_that_may_not_build_refuses_a_build_and_one_that_takes_no_offload_refuses_it() {
    let (mut ws, ids) = workspace();
    let limits = Limits::default();
    let c = RunnersCtx { actor: ANNA, today: 20_833, limits: &limits };
    ws.set_duty(&c, &ids[1], Duty::Build, false).expect("a switch");
    let doc = settings_doc(&ws);
    let refusal = error(runner_decides(&doc, &ids[1], &ask(JobKind::Build)));
    assert_eq!(refusal.key, "azworkspace-runners-job-no-build");
    assert!(runner_decides(&doc, &ids[1], &ask(JobKind::Test)).is_ok());
    let offloaded = JobAsk { offloaded: true, ..ask(JobKind::Test) };
    assert_eq!(error(runner_decides(&doc, &ids[1], &offloaded)).key, "azworkspace-runners-job-offload");
}

#[test]
fn a_compute_job_is_taken_only_where_compute_is_on_and_it_may_ask_for_no_secret() {
    let (mut ws, ids) = workspace();
    let limits = Limits::default();
    let c = RunnersCtx { actor: ANNA, today: 20_833, limits: &limits };
    ws.set_compute(&c, &ids[0], true, true).expect("a switch");
    let doc = settings_doc(&ws);
    assert!(runner_decides(&doc, &ids[0], &ask(JobKind::Compute)).is_ok());
    let job = JobAsk { secrets: vec!["Pages deploy key".to_string()], ..ask(JobKind::Compute) };
    assert_eq!(error(runner_decides(&doc, &ids[0], &job)).key, "azworkspace-runners-job-compute-secret");
    assert_eq!(error(runner_decides(&doc, &ids[1], &ask(JobKind::Compute))).key, "azworkspace-runners-job-compute-off");
}

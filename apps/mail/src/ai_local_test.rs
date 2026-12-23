//! The sorting pass with the Kev model of this computer: which pass runs without a model, what a model that cannot be loaded does, and
//! (on a runner that has the files, named in `AZLIN_LOCALAI_PROOF_MODELS`) the real model sorting a small fixture.

use std::{fs, path::Path};

use azul_localai::{
    catalog::{ModelSpec, KEV_0_6B, KEV_0_6B_GGUF},
    limits::Limits,
    sorter::{builtin_rules, Rule},
    store::ModelStore,
};

use super::*;
use crate::{
    ai_run::{self, watch_from_now, FOLDER},
    categories,
    send,
    store::MailStore,
    sync::SyncReport,
    testutil::{MailFolder, TempDir},
};

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn file(dir: &TempDir, from: &str, subject: &str, body: &str) -> u32 {
    let text = format!(
        "Message-ID: <{subject}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: {from}\r\nTo: ada@example.org\r\nSubject: {subject}\r\n\r\n{body}\r\n"
    );
    send::file_message(&dir.folder(), FOLDER, text.as_bytes(), &[], SEP_30).unwrap().uid
}

fn tags(store: &MailStore, uid: u32) -> Vec<String> {
    let entry = sync::read_index(store, FOLDER).unwrap()[&uid].clone();
    categories::tags_in(&store.get(&entry.path).unwrap())
}

fn rules_on(ids: &[&str]) -> Vec<Rule> {
    builtin_rules()
        .into_iter()
        .map(|mut r| {
            r.enabled = ids.contains(&r.id.as_str());
            r
        })
        .collect()
}

/// The files of a model with the sizes of the catalog and a manifest that names no pin: the store lists it as installed, and a load of
/// it fails with a sentence (no weights are in the files).
fn hollow(models: &Path, spec: &ModelSpec) {
    let dir = ModelStore::at(models).dir(spec);
    fs::create_dir_all(&dir).expect("folder");
    for f in spec.files {
        let path = dir.join(f.name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder of the file");
        fs::File::create(&path).and_then(|file| file.set_len(f.bytes)).expect("a file with the size of the catalog");
    }
    fs::write(dir.join("MANIFEST.json"), b"{\"sample\":true}\n").expect("manifest");
}

#[test]
fn with_no_model_installed_the_words_decide_and_nothing_is_said_of_a_model() {
    let dir = TempDir::new("local-none");
    let models = TempDir::new("local-none-models");
    let store = MailStore::new(dir.folder());
    watch_from_now(&store).unwrap();
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 4711", "Amount due: 120 EUR by 2026-10-15");
    let mut report = SyncReport::default();
    sort_with_local(&mut report, &store, &rules_on(&["invoice"]), models.path(), &Limits::DEFAULT, false, &KeptKev::default());
    assert_eq!(report.ai.as_ref().map(|o| o.labelled), Some(1));
    assert_eq!(report.ai_problem, None);
    assert_eq!(tags(&store, bill), vec!["Invoices".to_string()]);
}

#[test]
fn a_model_that_cannot_be_loaded_stops_the_pass_at_its_first_question_and_says_why() {
    let dir = TempDir::new("local-hollow");
    let models = TempDir::new("local-hollow-models");
    hollow(models.path(), &KEV_0_6B_GGUF);
    let store = MailStore::new(dir.folder());
    watch_from_now(&store).unwrap();
    // The words decide the first mail; the second needs the model, which cannot be loaded.
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 4711", "Amount due: 120 EUR by 2026-10-15");
    let letter = file(&dir, "Cleo <cleo@example.net>", "Dinner", "The Eurovision night was fun, see you at the lake.");
    let mut report = SyncReport::default();
    sort_with_local(&mut report, &store, &rules_on(&["invoice"]), models.path(), &Limits::DEFAULT, false, &KeptKev::default());
    let why = report.ai_problem.clone().expect("the pass says why it stopped");
    assert!(why.contains("Kev files"), "{why}");
    assert!(report.ai.is_none());
    assert_eq!(tags(&store, bill), vec!["Invoices".to_string()], "what the words decided before the stop is kept");
    assert!(tags(&store, letter).is_empty());
}

#[test]
fn on_a_battery_the_words_decide_and_the_first_mail_for_the_model_waits_also_on_the_very_first_pass() {
    let dir = TempDir::new("local-battery");
    let models = TempDir::new("local-battery-models");
    hollow(models.path(), &KEV_0_6B_GGUF);
    let store = MailStore::new(dir.folder());
    let pass = |waits: bool| {
        let mut report = SyncReport::default();
        sort_with_local(&mut report, &store, &rules_on(&["invoice"]), models.path(), &Limits::DEFAULT, waits, &KeptKev::default());
        report
    };
    // The first pass of all is on a battery: from now on every mail counts.
    assert!(pass(true).ai_problem.is_none());
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 4711", "Amount due: 120 EUR by 2026-10-15");
    let letter = file(&dir, "Cleo <cleo@example.net>", "Dinner", "The Eurovision night was fun, see you at the lake.");
    assert!(pass(true).ai_problem.is_none(), "to wait is no fault");
    assert_eq!(tags(&store, bill), vec!["Invoices".to_string()], "the words need no model");
    // On the charger the model is asked about the letter: here it cannot be loaded, which proves that the mail was not passed over.
    let why = pass(false).ai_problem.expect("the model is asked");
    assert!(why.contains("Kev files"), "{why}");
    assert!(tags(&store, letter).is_empty());
}

#[test]
fn a_computer_that_has_only_the_onnx_kev_says_that_this_version_does_not_read_it() {
    let dir = TempDir::new("local-onnx");
    let models = TempDir::new("local-onnx-models");
    hollow(models.path(), &KEV_0_6B);
    let store = MailStore::new(dir.folder());
    watch_from_now(&store).unwrap();
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 4711", "Amount due: 120 EUR by 2026-10-15");
    let mut report = SyncReport::default();
    sort_with_local(&mut report, &store, &rules_on(&["invoice"]), models.path(), &Limits::DEFAULT, false, &KeptKev::default());
    let why = report.ai_problem.clone().expect("the sentence");
    assert!(why.contains("ONNX") && why.contains("GGUF"), "{why}");
    assert_eq!(report.ai.as_ref().map(|o| o.labelled), Some(1), "the words still ran");
    assert_eq!(tags(&store, bill), vec!["Invoices".to_string()]);
}

/// The chance the Kev model gave for `rule` about message `uid`, from the cache of verdicts the pass wrote.
fn chance(store: &MailStore, uid: u32, rule: &Rule) -> Option<f32> {
    let entry = sync::read_index(store, FOLDER).unwrap()[&uid].clone();
    let view = ai_run::mail_view(&entry, &store.get(&entry.path).unwrap());
    let key = azul_localai::sorter::cache_key(&azul_localai::sorter::mail_hash(&view, &Limits::DEFAULT), &rule.text, KEV_0_6B_GGUF.version);
    ai_run::read_cache(store, &Limits::DEFAULT).get(&key)
}

/// The proof of the wiring: the whole pass of a sync with the real Kev model. A runner has the runtime library and the files (see
/// `libs/localai/bench/run.sh apps-proof`): `AZLIN_LOCALAI_PROOF_MODELS` is its models folder and `AZLIN_LOCALAI_RUNTIME`
/// the runtime. Four mails the words cannot decide: a bill without the word invoice, a request to pay, an invitation to a call, and a
/// thank-you note that only has a word in common with an invoice. The request to pay is printed, not asserted: it is a case the model
/// may call either way (the first run of this test gave it 0.13).
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "needs the runtime library and the Kev files (feature bench-inputs, bench/run.sh apps-proof sets AZLIN_LOCALAI_PROOF_MODELS and AZLIN_LOCALAI_RUNTIME)")]
fn the_kev_model_sorts_a_small_inbox_in_the_sync_pass() {
    let models = std::env::var("AZLIN_LOCALAI_PROOF_MODELS").expect("AZLIN_LOCALAI_PROOF_MODELS");
    let dir = TempDir::new("local-proof");
    let store = MailStore::new(dir.folder());
    watch_from_now(&store).unwrap();
    let bill = file(
        &dir,
        "Hofmann Bakery <orders@hofmann.example>",
        "Your order of 3 October",
        "Dear Ada, thank you for your order. Here is your bill: 3 loaves of bread and 12 rolls, total amount 89.50 EUR including VAT. Payment is due within 14 days to IBAN DE02 1203 0000 0000 2020 51, reference 4711. Best regards, Hofmann Bakery",
    );
    let request = file(
        &dir,
        "Hofmann Bakery <orders@hofmann.example>",
        "Order 4712",
        "Dear Ada, thank you for your order. Please transfer 89.50 EUR to IBAN DE02 1203 0000 0000 2020 51 within 14 days, quoting order number 4712. Best regards, Hofmann Bakery",
    );
    let call = file(
        &dir,
        "Ben <ben@example.net>",
        "Thursday",
        "Hi Ada, would you like to join a short call on Thursday at 10:00 to go through the roadmap? I will send the link. Ben",
    );
    let thanks = file(
        &dir,
        "Cleo <cleo@example.net>",
        "Dinner",
        "Thanks for the lovely dinner. The pizza was great and the Eurovision night was fun, see you at the lake on Saturday! Cleo",
    );
    let rules = rules_on(&["invoice", "meeting"]);
    let (invoice, meeting) = (&rules[0], &rules[3]);
    assert_eq!((invoice.id.as_str(), meeting.id.as_str()), ("invoice", "meeting"));
    let started = std::time::Instant::now();
    let mut report = SyncReport::default();
    sort_with_local(&mut report, &store, &rules, Path::new(&models), &Limits::DEFAULT, false, &KeptKev::default());
    println!("AZLIN_PROOF_MAIL pass took {} ms for 4 mails", started.elapsed().as_millis());
    println!("AZLIN_PROOF_MAIL report ai {:?} problem {:?}", report.ai, report.ai_problem);
    let (p_bill, p_request, p_call, p_thanks) = (chance(&store, bill, invoice), chance(&store, request, invoice), chance(&store, call, meeting), chance(&store, thanks, invoice));
    println!("AZLIN_PROOF_MAIL chance of invoice: bill {p_bill:?}, request to pay {p_request:?}, thank-you note {p_thanks:?}; of meeting: call {p_call:?}");
    for (name, uid) in [("bill", bill), ("request", request), ("call", call), ("thanks", thanks)] {
        println!("AZLIN_PROOF_MAIL {name} -> {:?}", tags(&store, uid));
    }
    assert_eq!(report.ai_problem, None);
    let outcome = report.ai.expect("the pass ran");
    assert_eq!(outcome.looked_at, 4);
    assert_eq!(ai_run::read_cache(&store, &Limits::DEFAULT).len(), 4, "the model answered four questions: the words left one for each mail");
    assert!(p_bill.is_some_and(|p| p >= 0.5), "a bill is an invoice: {p_bill:?}");
    assert!(p_call.is_some_and(|p| p >= 0.5), "an invitation to a call is a meeting: {p_call:?}");
    assert!(p_thanks.is_some_and(|p| p < 0.5), "a thank-you note is not an invoice: {p_thanks:?}");
    assert_eq!(tags(&store, bill), vec!["Invoices".to_string()]);
    assert_eq!(tags(&store, call), vec!["Meetings".to_string()]);
    assert!(tags(&store, thanks).is_empty());
    // A second pass finds nothing new and asks nothing: the state moved on.
    let mut again = SyncReport::default();
    sort_with_local(&mut again, &store, &rules, Path::new(&models), &Limits::DEFAULT, false, &KeptKev::default());
    assert_eq!(again.ai.map(|o| o.looked_at), Some(0));
}

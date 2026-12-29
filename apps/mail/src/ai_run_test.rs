//! The on-device sorting pass: the words first, a model only for the rest, the labels and categories in the files, undo.

use super::*;
use crate::{
    send,
    testutil::{MailFolder, TempDir},
};
use azul_localai::{
    ask::{AiError, Classifier},
    sorter::{builtin_rules, Builtin},
};

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn file(dir: &TempDir, from: &str, subject: &str, extra: &str, body: &str) -> u32 {
    let text = format!(
        "Message-ID: <{subject}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: {from}\r\nTo: ada@example.org\r\n{extra}Subject: {subject}\r\n\r\n{body}\r\n"
    );
    send::file_message(&dir.folder(), FOLDER, text.as_bytes(), &[], SEP_30).unwrap().uid
}

fn store(dir: &TempDir) -> MailStore {
    MailStore::new(dir.folder())
}

fn bytes_of(store: &MailStore, uid: u32) -> Vec<u8> {
    let entry = sync::read_index(store, FOLDER).unwrap()[&uid].clone();
    store.get(&entry.path).unwrap()
}

/// What a sync does to the Inbox's state: every message up to `uid` is in the index. (A message filed by hand leaves the cursor
/// where it was, so a test that wants mail that was there before the rules were switched on sets it.)
fn moved_to(store: &MailStore, uid: u32) {
    let mut inbox = inbox_state(store).expect("the Inbox has a state once a message is filed");
    inbox.last_uid = uid;
    store.put(&state_key(FOLDER), inbox.to_json().as_bytes()).unwrap();
}

/// The five built-in rules, those named switched on.
fn rules_on(ids: &[&str]) -> Vec<Rule> {
    builtin_rules().into_iter().map(|mut r| {
        r.enabled = ids.contains(&r.id.as_str());
        r
    }).collect()
}

/// A model that says one chance for every question and counts what it was asked.
struct Fake {
    chance: f32,
    asked: usize,
    fail: bool,
}

impl Classifier for Fake {
    fn version(&self) -> &str {
        "fake@1"
    }

    fn ask(&mut self, _text: &str, questions: &[&str], _cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, AiError> {
        if self.fail {
            return Err(AiError::Backend("broken".to_string()));
        }
        self.asked += questions.len();
        Ok(questions.iter().map(|_| Some(self.chance)).collect())
    }
}

fn never() -> bool {
    false
}

#[test]
fn the_words_label_an_invoice_without_any_model_and_leave_a_personal_mail_alone() {
    let dir = TempDir::new("ai-words");
    let store = store(&dir);
    // The rules are switched on before the mail arrives: what arrives from now on is looked at.
    watch_from_now(&store).unwrap();
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 4711", "", "Amount due: 120 EUR by 2026-10-15");
    let letter = file(&dir, "Ben <ben@example.net>", "Saturday", "", "See you at the lake.");
    let rules = rules_on(&["invoice"]);
    let outcome = after_sync(&store, &rules, None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(outcome.looked_at, 2);
    assert_eq!(outcome.labelled, 1);
    assert_eq!(categories::tags_in(&bytes_of(&store, bill)), vec!["Invoices".to_string()]);
    assert!(categories::tags_in(&bytes_of(&store, letter)).is_empty());
    // The state moved on: a second pass looks at nothing.
    let again = after_sync(&store, &rules, None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(again.looked_at, 0);
}

#[test]
fn what_is_in_the_inbox_when_the_rules_are_first_switched_on_is_left_alone() {
    let dir = TempDir::new("ai-from-now");
    let store = store(&dir);
    let old = file(&dir, "Shop <billing@shop.example>", "Invoice 1", "", "Amount due: 10 EUR");
    moved_to(&store, old);
    let rules = rules_on(&["invoice"]);
    let outcome = after_sync(&store, &rules, None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(outcome.looked_at, 0);
    assert!(categories::tags_in(&bytes_of(&store, old)).is_empty());
    // What arrives after that is looked at.
    let new = file(&dir, "Shop <billing@shop.example>", "Invoice 2", "", "Amount due: 20 EUR");
    moved_to(&store, new);
    let outcome = after_sync(&store, &rules, None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(outcome.looked_at, 1);
    assert_eq!(categories::tags_in(&bytes_of(&store, new)), vec!["Invoices".to_string()]);
    assert!(categories::tags_in(&bytes_of(&store, old)).is_empty());
}

#[test]
fn a_newsletter_goes_to_promotions_only_when_it_is_still_in_primary_and_undo_puts_it_back() {
    let dir = TempDir::new("ai-category");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    let news = file(&dir, "News <news@garden.example>", "Bulbs: 20% off", "List-Unsubscribe: <https://x/u>\r\n", "Spring is here.");
    let rules = rules_on(&["newsletter"]);
    let outcome = after_sync(&store, &rules, None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(outcome.categorised, 1);
    assert_eq!(categories::category_in(&bytes_of(&store, news)), Some(Category::Promotions));
    let entry = sync::read_index(&store, FOLDER).unwrap()[&news].clone();
    assert_eq!(entry.size, bytes_of(&store, news).len() as u64, "the index says the new size");
    let done = applied(&store);
    assert_eq!(done.len(), 1);
    assert_eq!((done[0].kind.as_str(), done[0].name.as_str(), done[0].before.as_str()), ("category", "promotions", ""));
    undo(&store, &done[0]).unwrap();
    assert_eq!(categories::category_in(&bytes_of(&store, news)), None, "there was no header before");
    assert!(applied(&store).is_empty());
}

#[test]
fn a_mail_the_person_or_another_pass_put_in_forums_is_not_moved_by_the_sorter() {
    let dir = TempDir::new("ai-keeps-category");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    let uid = file(&dir, "List <list@lists.example>", "Weekly", "List-Unsubscribe: <https://x/u>\r\nX-Azlin-Category: forums\r\n", "Digest.");
    let outcome = after_sync(&store, &rules_on(&["newsletter"]), None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(outcome.categorised, 0);
    assert_eq!(categories::category_in(&bytes_of(&store, uid)), Some(Category::Forums));
}

#[test]
fn the_model_is_asked_only_what_the_words_cannot_decide_and_its_chance_is_kept() {
    let dir = TempDir::new("ai-model");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    let ask = file(&dir, "Ben <ben@example.net>", "Report", "", "Could you send me the report by Friday? Thanks.");
    let robot = file(&dir, "noreply@tool.example", "Build 5 passed", "Auto-Submitted: auto-generated\r\n", "All green.");
    let rules = rules_on(&["needs_reply"]);
    let mut model = Fake { chance: 0.9, asked: 0, fail: false };
    let outcome = after_sync(&store, &rules, Some(&mut model), &Limits::DEFAULT, &never).unwrap();
    assert_eq!(model.asked, 1, "the automated mail is a No by its headers and never reaches the model");
    assert_eq!(outcome.labelled, 1);
    assert_eq!(categories::tags_in(&bytes_of(&store, ask)), vec!["Needs reply".to_string()]);
    assert!(categories::tags_in(&bytes_of(&store, robot)).is_empty());
    assert_eq!(read_cache(&store, &Limits::DEFAULT).len(), 1, "the chance of the one question is on disk");
}

#[test]
fn a_low_chance_does_not_fire_and_a_rule_the_words_cannot_decide_does_not_fire_without_a_model() {
    let dir = TempDir::new("ai-low");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    let uid = file(&dir, "Ben <ben@example.net>", "Report", "", "Could you send me the report by Friday? Thanks.");
    let rules = rules_on(&["needs_reply"]);
    let mut model = Fake { chance: 0.1, asked: 0, fail: false };
    let low = after_sync(&store, &rules, Some(&mut model), &Limits::DEFAULT, &never).unwrap();
    assert_eq!((low.looked_at, low.labelled), (1, 0));
    let dir2 = TempDir::new("ai-no-model");
    let store2 = self::store(&dir2);
    watch_from_now(&store2).unwrap();
    let uid2 = file(&dir2, "Ben <ben@example.net>", "Report", "", "Could you send me the report by Friday? Thanks.");
    let none = after_sync(&store2, &rules, None, &Limits::DEFAULT, &never).unwrap();
    assert_eq!((none.looked_at, none.labelled), (1, 0));
    assert!(categories::tags_in(&bytes_of(&store2, uid2)).is_empty());
    assert!(categories::tags_in(&bytes_of(&store, uid)).is_empty());
}

#[test]
fn a_model_that_fails_keeps_what_was_decided_before_it_and_stops_the_pass_there() {
    let dir = TempDir::new("ai-fail");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 1", "", "Amount due: 10 EUR");
    let ask = file(&dir, "Ben <ben@example.net>", "Report", "", "Could you send me the report by Friday? Thanks.");
    let rules = rules_on(&["invoice", "needs_reply"]);
    let mut model = Fake { chance: 0.9, asked: 0, fail: true };
    let result = after_sync(&store, &rules, Some(&mut model), &Limits::DEFAULT, &never);
    assert!(result.is_err(), "the failure is reported");
    assert_eq!(categories::tags_in(&bytes_of(&store, bill)), vec!["Invoices".to_string()], "the first mail was decided by words");
    assert!(categories::tags_in(&bytes_of(&store, ask)).is_empty());
    assert_eq!(State::read(&store).map(|s| s.seen), Some(bill), "the next pass starts at the mail that failed");
}

/// The mails that were marked before are in it: a new list over it would lose them.
#[test]
fn a_new_suspect_is_kept_when_the_list_is_full() {
    let mut suspects = Suspects::default();
    for mail in ["a", "b", "b", "c"] {
        let _ = suspects.add(mail.to_string(), 2); // drop: what the list holds is looked at below
    }
    assert_eq!(suspects.mails, ["b", "c"], "the oldest went");
}

#[test]
fn a_list_of_suspects_that_cannot_be_used_ends_the_pass_before_the_model_is_asked() {
    let dir = TempDir::new("ai-suspects");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    file(&dir, "Bank <a@bank.example>", "Account", "", "Send us your password today or your account is closed.");
    let rules = rules_on(&["fraud"]);
    let mut model = Fake { chance: 0.9, asked: 0, fail: false };
    for text in ["[\"one\"", "{\"version\":2,\"mails\":[\"one\"]}"] {
        store.put(SUSPECTS_FILE, text.as_bytes()).unwrap();
        assert!(after_sync(&store, &rules, Some(&mut model), &Limits::DEFAULT, &never).is_err(), "{text}");
        assert_eq!((model.asked, store.get(SUSPECTS_FILE).unwrap()), (0, text.as_bytes().to_vec()));
    }
    store.delete(SUSPECTS_FILE).unwrap();
    after_sync(&store, &rules, Some(&mut model), &Limits::DEFAULT, &never).unwrap();
    assert_eq!(suspects(&store).or_empty().unwrap().mails.len(), 1, "the mail waited for a list that can be read");
}

#[test]
fn a_folder_rule_is_a_suggestion_and_changes_no_file() {
    let dir = TempDir::new("ai-suggest");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    let bill = file(&dir, "Shop <billing@shop.example>", "Invoice 1", "", "Amount due: 10 EUR");
    let mut rules = rules_on(&["invoice"]);
    for r in &mut rules {
        if r.builtin == Some(Builtin::Invoice) {
            r.action = AiAction::Folder { name: "Receipts".to_string() };
        }
    }
    let before = bytes_of(&store, bill);
    let state = State::read(&store).unwrap();
    let mut cache = VerdictCache::default();
    let planned = plan(&store, &rules, &state, None, &mut cache, &Limits::DEFAULT, &never).unwrap();
    assert_eq!(planned.suggestions().len(), 1);
    let outcome = apply(&store, &planned, "h").unwrap();
    assert_eq!((outcome.labelled, outcome.categorised, outcome.suggested), (0, 0, 1));
    assert_eq!(bytes_of(&store, bill), before);
}

#[test]
fn a_cancel_stops_before_the_first_mail_and_looks_at_nothing() {
    let dir = TempDir::new("ai-cancel");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    file(&dir, "Shop <billing@shop.example>", "Invoice 1", "", "Amount due: 10 EUR");
    let result = after_sync(&store, &rules_on(&["invoice"]), None, &Limits::DEFAULT, &|| true);
    assert!(matches!(result, Err(SyncError::Stopped)));
    assert_eq!(State::read(&store).map(|s| s.seen), Some(0));
}

#[test]
fn a_batch_is_capped_and_the_note_says_so() {
    let dir = TempDir::new("ai-batch");
    let store = store(&dir);
    watch_from_now(&store).unwrap();
    for i in 0..5 {
        file(&dir, "Shop <billing@shop.example>", &format!("Invoice {i}"), "", "Amount due: 10 EUR");
    }
    let mut limits = Limits::DEFAULT;
    limits.batch_mails = 3;
    let state = State::read(&store).unwrap();
    let planned = plan(&store, &rules_on(&["invoice"]), &state, None, &mut VerdictCache::default(), &limits, &never).unwrap();
    assert_eq!(planned.looked_at, 3);
    assert!(planned.notes.iter().any(|n| n.key == "ai-limit-batch" && n.asked == 5 && n.used == 3));
}

#[test]
fn the_sorting_rules_file_is_read_and_written_and_no_file_is_no_rules() {
    let dir = TempDir::new("ai-rules-file");
    let root = dir.folder();
    assert_eq!(read_rules(&root, "acct").unwrap().0.len(), 0);
    write_rules(&root, "acct", &RuleFile::new(rules_on(&["invoice"]))).unwrap();
    let (rules, notes) = read_rules(&root, "acct").unwrap();
    assert!(notes.is_empty());
    assert_eq!(rules.len(), 6);
    assert_eq!(rules.iter().filter(|r| r.enabled).count(), 1);
    account_store(&root, "acct").put(RULES_FILE, b"{\"format\":\"other\",\"version\":1,\"rules\":[]}").unwrap();
    assert!(read_rules(&root, "acct").is_err(), "a file of another format says why and nothing runs");
}

#[test]
fn the_sorter_gets_the_address_of_a_name_with_a_comma() {
    let read = |from: &str| name_and_address(from);
    assert_eq!(read("\"Lovelace, Ada\" <ada@example.org>"), (String::from("Lovelace, Ada"), String::from("ada@example.org")));
    assert_eq!(read("Ada <ada@example.org>, Ben <ben@example.org>"), (String::from("Ada"), String::from("ada@example.org")));
    assert_eq!(read("ada@example.org"), (String::new(), String::from("ada@example.org")));
    assert_eq!(read(""), (String::new(), String::new()));
}

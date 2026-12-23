use std::collections::HashMap;

use crate::{
    ask::{AiError, Classifier},
    limits::Limits,
    sorter::{
        builtin_rules, cache_key, inverse, judge, mail_hash, rules_hash, threshold, Action, Builtin, Inverse, MailView, Rule, RuleFile, Stage, UndoEntry, VerdictCache, Why,
        FRAUD_QUESTIONS, MAX_RULES,
    },
};

fn mail(subject: &str, body: &str) -> MailView {
    MailView { from_name: "Dana Ruiz".to_string(), from_addr: "dana.ruiz@example.org".to_string(), subject: subject.to_string(), body: body.to_string(), ..MailView::default() }
}

fn with_header(mut m: MailView, name: &str, value: &str) -> MailView {
    m.headers.push((name.to_string(), value.to_string()));
    m
}

/// Answers by the text of the question; records what it was asked.
struct Fake {
    version: String,
    answers: HashMap<&'static str, f32>,
    asked: Vec<Vec<String>>,
    fail: Option<AiError>,
}

impl Fake {
    fn new(version: &str) -> Self {
        Self { version: version.to_string(), answers: HashMap::new(), asked: Vec::new(), fail: None }
    }
}

impl Classifier for Fake {
    fn version(&self) -> &str {
        &self.version
    }

    fn ask(&mut self, _text: &str, questions: &[&str], _cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, AiError> {
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        self.asked.push(questions.iter().map(|q| (*q).to_string()).collect());
        Ok(questions.iter().map(|q| self.answers.iter().find(|(k, _)| q.contains(**k)).map(|(_, p)| *p)).collect())
    }
}

fn all_on() -> Vec<crate::sorter::Rule> {
    builtin_rules().into_iter().map(|mut r| {
        r.enabled = true;
        r
    }).collect()
}

fn run(rules: &[crate::sorter::Rule], m: &MailView, c: Option<&mut Fake>, cache: &mut VerdictCache) -> Result<crate::sorter::Judged, AiError> {
    judge(rules, m, c.map(|c| c as &mut dyn Classifier), cache, &Limits::DEFAULT, &|| false)
}

fn verdict<'a>(j: &'a crate::sorter::Judged, id: &str) -> &'a crate::sorter::Verdict {
    j.verdicts.iter().find(|v| v.rule_id == id).expect("a verdict for the rule")
}

#[test]
fn the_sensitivity_turns_a_chance_into_a_level() {
    assert!((threshold(50) - 0.5).abs() < 1e-6);
    assert!((threshold(100) - 0.05).abs() < 1e-6);
    assert!((threshold(0) - 0.95).abs() < 1e-6);
    assert!((threshold(250) - 0.05).abs() < 1e-6, "above 100 is 100");
}

#[test]
fn a_list_header_makes_a_newsletter_without_asking_the_model() {
    let m = with_header(mail("Your monthly digest", "20 percent off"), "list-unsubscribe", "<mailto:u@example.org>");
    let mut fake = Fake::new("v1");
    let mut cache = VerdictCache::default();
    let j = run(&all_on(), &m, Some(&mut fake), &mut cache).expect("judged");
    let v = verdict(&j, "newsletter");
    assert!(v.hit);
    assert_eq!(v.stage, Stage::Words);
    assert_eq!(v.why, vec![Why::ListHeader("List-Unsubscribe")]);
    assert_eq!(v.why[0].key(), "ai-why-list-header");
    assert_eq!(v.why[0].arg().as_deref(), Some("List-Unsubscribe"));
}

#[test]
fn an_invoice_in_german_is_found_by_its_subject_and_a_number_without_the_model() {
    let m = mail("Ihre Rechnung RE-2026-4711", "anbei die Rechnung über 120,00 EUR");
    let j = run(&all_on(), &m, None, &mut VerdictCache::default()).expect("judged");
    let v = verdict(&j, "invoice");
    assert!(v.hit && v.stage == Stage::Words);
    assert_eq!(v.why, vec![Why::SubjectWord("rechnung".to_string())]);
}

#[test]
fn a_mail_without_any_cue_is_decided_no_by_the_words_and_the_model_is_not_asked() {
    let m = mail("Lunch", "See you at noon.");
    let mut fake = Fake::new("v1");
    let rules: Vec<_> = all_on().into_iter().filter(|r| r.id != "personal").collect();
    let j = run(&rules, &m, Some(&mut fake), &mut VerdictCache::default()).expect("judged");
    assert!(j.verdicts.iter().all(|v| !v.hit && v.stage == Stage::Words && v.why == vec![Why::NoCue]), "{:?}", j.verdicts);
    assert_eq!(j.asked, 0);
    assert!(fake.asked.is_empty());
}

#[test]
fn the_words_that_cannot_decide_go_to_the_model_in_one_pass_for_all_rules() {
    let m = mail("Quick question about the budget", "could you send me the files by Friday? Let me know if that works. The meeting is on Tuesday.");
    let mut fake = Fake::new("v1");
    fake.answers.insert("write back", 0.9);
    fake.answers.insert("meeting or a call", 0.2);
    fake.answers.insert("personal message", 0.8);
    let j = run(&all_on(), &m, Some(&mut fake), &mut VerdictCache::default()).expect("judged");
    assert_eq!(fake.asked.len(), 1, "one forward pass for the mail");
    assert_eq!(fake.asked[0].len(), 3, "needs_reply, meeting, personal: invoice and newsletter had no cue");
    assert_eq!(j.asked, 3);
    assert!(verdict(&j, "needs_reply").hit);
    assert!(!verdict(&j, "meeting").hit);
    assert!(verdict(&j, "personal").hit);
    let v = verdict(&j, "needs_reply");
    assert_eq!(v.stage, Stage::Model);
    assert_eq!(v.model_version.as_deref(), Some("v1"));
    assert!(matches!(v.why.last(), Some(Why::Model { p, needed }) if (*p - 0.9).abs() < 1e-6 && (*needed - 0.5).abs() < 1e-6));
}

#[test]
fn a_verdict_is_cached_by_the_mail_the_rule_and_the_model_and_a_slider_changes_no_entry() {
    let m = mail("Quick question", "could you send me the file?");
    let mut rules = all_on();
    rules.retain(|r| r.id == "needs_reply");
    let mut fake = Fake::new("v1");
    fake.answers.insert("write back", 0.6);
    let mut cache = VerdictCache::default();
    let first = run(&rules, &m, Some(&mut fake), &mut cache).expect("judged");
    assert!(verdict(&first, "needs_reply").hit);
    assert_eq!(cache.len(), 1);
    // same mail, same rule, same model: no question, same answer
    let again = run(&rules, &m, Some(&mut fake), &mut cache).expect("judged");
    assert_eq!((again.asked, fake.asked.len()), (0, 1));
    assert_eq!(first.verdicts[0].hit, again.verdicts[0].hit);
    // the person moves the slider to 30 (a chance of 0.7 is needed): another verdict, from the same cache entry
    rules[0].sensitivity = 30;
    let stricter = run(&rules, &m, Some(&mut fake), &mut cache).expect("judged");
    assert!(!stricter.verdicts[0].hit);
    assert_eq!((stricter.asked, cache.len()), (0, 1));
    // another model version asks again
    let mut newer = Fake::new("v2");
    newer.answers.insert("write back", 0.1);
    let other = run(&rules, &m, Some(&mut newer), &mut cache).expect("judged");
    assert_eq!(other.asked, 1);
    assert_eq!(cache.len(), 2);
    // the same text in another mail is another entry
    assert_ne!(mail_hash(&m, &Limits::DEFAULT), mail_hash(&mail("Quick question", "other"), &Limits::DEFAULT));
    assert_ne!(cache_key("a", "q", "v1"), cache_key("a", "q", "v2"));
}

#[test]
fn without_a_model_the_rules_the_words_cannot_decide_do_not_fire_and_say_why() {
    let m = mail("Quick question", "could you send me the file?");
    let j = run(&all_on(), &m, None, &mut VerdictCache::default()).expect("judged");
    let v = verdict(&j, "needs_reply");
    assert!(!v.hit);
    assert_eq!(v.stage, Stage::NeedsModel);
    assert_eq!(v.why.last(), Some(&Why::NoModel));
}

#[test]
fn a_cancelled_or_failed_model_gives_an_error_and_caches_nothing() {
    let m = mail("Quick question", "could you send me the file?");
    let mut fake = Fake::new("v1");
    fake.fail = Some(AiError::Cancelled);
    let mut cache = VerdictCache::default();
    assert_eq!(run(&all_on(), &m, Some(&mut fake), &mut cache), Err(AiError::Cancelled));
    assert!(cache.is_empty());
}

#[test]
fn a_question_the_model_could_not_answer_is_not_cached_and_does_not_fire() {
    let m = mail("Quick question", "could you send me the file?");
    let mut fake = Fake::new("v1"); // no answers: every question gets None
    let mut cache = VerdictCache::default();
    let j = run(&all_on(), &m, Some(&mut fake), &mut cache).expect("judged");
    assert!(j.verdicts.iter().all(|v| !v.hit));
    assert!(cache.is_empty());
}

#[test]
fn the_machine_senders_are_never_personal_and_never_wait_for_a_reply() {
    let m = with_header(mail("Your order", "Do you have questions? Please do not reply."), "auto-submitted", "auto-generated");
    let j = run(&all_on(), &m, None, &mut VerdictCache::default()).expect("judged");
    assert_eq!(verdict(&j, "personal").why, vec![Why::Automated]);
    assert_eq!(verdict(&j, "needs_reply").why, vec![Why::Automated]);
    let robot = MailView { from_addr: "noreply@shop.example".to_string(), ..mail("Hi", "text") };
    let j = run(&all_on(), &robot, None, &mut VerdictCache::default()).expect("judged");
    assert_eq!(verdict(&j, "personal").why, vec![Why::Automated]);
}

#[test]
fn a_calendar_part_makes_a_meeting() {
    let m = MailView { has_calendar_part: true, ..mail("Project sync", "when: Tuesday") };
    let j = run(&all_on(), &m, None, &mut VerdictCache::default()).expect("judged");
    assert_eq!(verdict(&j, "meeting").why, vec![Why::CalendarPart]);
    assert!(verdict(&j, "meeting").hit);
}

#[test]
fn the_cache_drops_its_oldest_entries_past_the_ceiling_and_says_so() {
    let mut cache = VerdictCache::default();
    let key = |i: u32| format!("{i:032}");
    for i in 0..3 {
        assert_eq!(cache.put(key(i), 0.5, 3), None);
    }
    let note = cache.put(key(3), 0.5, 3).expect("a note");
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-cache", 4, 3));
    assert_eq!(cache.get(&key(0)), None);
    assert_eq!(cache.get(&key(3)), Some(0.5));
}

#[test]
fn the_cache_file_is_read_back_and_a_torn_or_foreign_line_is_skipped() {
    let mut cache = VerdictCache::default();
    cache.put(format!("{:032}", 1), 0.25, 10);
    cache.put(format!("{:032}", 2), 0.75, 10);
    let mut text = cache.to_lines();
    text.push_str("garbage without a tab\nshort\t0.5\n");
    text.push_str(&format!("{:032}\tnan\n", 3));
    text.push_str(&format!("{:032}\t7.5\n", 4));
    text.push_str(&format!("{:032}\t0.5", 5)); // no newline at the end
    let back = VerdictCache::from_lines(&text, 10);
    assert_eq!(back.len(), 3);
    assert_eq!(back.get(&format!("{:032}", 2)), Some(0.75));
    assert_eq!(back.get(&format!("{:032}", 4)), None);
}

#[test]
fn the_rules_file_round_trips_and_refuses_what_it_does_not_know() {
    let file = RuleFile::new(builtin_rules());
    let (back, notes) = RuleFile::from_json(&file.to_json()).expect("read");
    assert_eq!(back, file);
    assert!(notes.is_empty());
    let newer = file.to_json().replace("\"version\": 1", "\"version\": 2");
    assert!(RuleFile::from_json(&newer).is_err());
    assert!(RuleFile::from_json("{\"nonsense\": true}").is_err());
}

#[test]
fn too_many_rules_and_too_long_a_text_are_cut_with_notes_not_refused() {
    let mut rules = Vec::new();
    for i in 0..(MAX_RULES + 5) {
        let mut r = builtin_rules().remove(0);
        r.id = format!("r{i}");
        r.text = "x".repeat(400);
        r.sensitivity = 200;
        rules.push(r);
    }
    let (file, notes) = RuleFile::from_json(&RuleFile::new(rules).to_json()).expect("read");
    assert_eq!(file.rules.len(), MAX_RULES);
    assert_eq!(file.rules[0].text.chars().count(), 300);
    assert_eq!(file.rules[0].sensitivity, 100);
    assert!(notes.iter().any(|n| n.key == "ai-limit-rules"));
    assert!(notes.iter().any(|n| n.key == "ai-limit-rule-text"));
}

#[test]
fn the_rules_hash_follows_the_texts_of_the_enabled_rules_only() {
    let mut rules = all_on();
    let before = rules_hash(&rules);
    rules[0].sensitivity = 10;
    rules[0].action = Action::Archive;
    assert_eq!(rules_hash(&rules), before, "the slider and the action do not change what is asked");
    rules[0].text.push('!');
    assert_ne!(rules_hash(&rules), before);
    let mut off = all_on();
    off[1].enabled = false;
    assert_ne!(rules_hash(&off), before);
}

#[test]
fn every_sorting_can_be_undone() {
    let entry = |applied: Action, was_read: bool| UndoEntry {
        mail_key: "inbox/42".to_string(),
        rule_id: "invoice".to_string(),
        applied,
        folder_before: "inbox".to_string(),
        was_read,
        at_unix: 1,
    };
    assert_eq!(inverse(&entry(Action::Label { name: "Invoices".to_string() }, false)), vec![Inverse::RemoveLabel { name: "Invoices".to_string() }]);
    assert_eq!(inverse(&entry(Action::Category { name: "promotions".to_string() }, false)), vec![Inverse::RemoveCategory { name: "promotions".to_string() }]);
    assert_eq!(inverse(&entry(Action::Archive, false)), vec![Inverse::MoveBack { folder: "inbox".to_string() }]);
    assert_eq!(inverse(&entry(Action::Folder { name: "Bills".to_string() }, true)), vec![Inverse::MoveBack { folder: "inbox".to_string() }]);
    assert_eq!(inverse(&entry(Action::MarkRead, false)), vec![Inverse::MarkUnread]);
    assert!(inverse(&entry(Action::MarkRead, true)).is_empty(), "it was read before: nothing to undo");
}

#[test]
fn a_huge_mail_is_cut_for_the_model_and_the_cut_is_noted() {
    let m = mail("Long", &format!("could you answer? {}", "x".repeat(50_000)));
    let mut fake = Fake::new("v1");
    let rules: Vec<_> = all_on().into_iter().filter(|r| r.id == "needs_reply").collect();
    let j = run(&rules, &m, Some(&mut fake), &mut VerdictCache::default()).expect("judged");
    assert!(j.notes.iter().any(|n| n.key == "ai-limit-mail" && n.used == 12_000));
}

/// Answers each question by its place in the list of the fraud rule.
struct Three([Option<f32>; 3], usize);

impl Classifier for Three {
    fn version(&self) -> &str {
        "three"
    }

    fn ask(&mut self, _text: &str, questions: &[&str], _cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, AiError> {
        self.1 += questions.len();
        Ok(questions.iter().map(|q| FRAUD_QUESTIONS.iter().position(|known| known == q).and_then(|at| self.0[at])).collect())
    }
}

#[test]
fn a_fraud_wants_something_and_presses_or_speaks_for_somebody() {
    let rules: Vec<Rule> = builtin_rules().into_iter().filter(|r| r.builtin == Some(Builtin::Fraud)).map(|r| Rule { enabled: true, ..r }).collect();
    assert_eq!(rules[0].action, Action::Suspect);
    let m = mail("Your account", "Please confirm your password today.");
    let hit = |chances: [Option<f32>; 3], cache: &mut VerdictCache| {
        let mut three = Three(chances, 0);
        let judged = judge(&rules, &m, Some(&mut three), cache, &Limits::DEFAULT, &|| false).unwrap();
        (judged.verdicts[0].hit, three.1)
    };
    for (chances, wanted) in [([0.9, 0.9, 0.1], true), ([0.9, 0.1, 0.9], true), ([0.9, 0.1, 0.1], false), ([0.1, 0.9, 0.9], false)] {
        assert_eq!(hit(chances.map(Some), &mut VerdictCache::default()), (wanted, 3), "{chances:?}");
    }
    // a question without an answer: no verdict; the two answers are kept, and only the third is asked again
    let mut cache = VerdictCache::default();
    assert_eq!(hit([Some(0.9), None, Some(0.9)], &mut cache), (false, 3));
    assert_eq!(hit([None, Some(0.2), None], &mut cache), (true, 1));
    assert_eq!(hit([None, None, None], &mut cache), (true, 0));
    // a list, and a mail that wants nothing, are not asked about
    let none = |m: &MailView| judge(&rules, m, Some(&mut Three([Some(1.0); 3], 0)), &mut VerdictCache::default(), &Limits::DEFAULT, &|| false).unwrap().asked;
    assert_eq!((none(&mail("Sunday", "Coffee at four?")), none(&with_header(m.clone(), "list-id", "<a.example>"))), (0, 0));
}

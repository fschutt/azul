//! The mail sorter: plain-text rules, a deterministic stage first, a model only for what the words cannot decide.
//!
//! Per mail and rule: (1) the headers and words decide when they can (a `List-Unsubscribe` header makes a newsletter; a mail with no
//! cue at all is not an invoice); (2) otherwise the classifier is asked, once for all the rules that still need it; (3) the answer is a
//! chance, and the rule's sensitivity turns it into a yes or no. The chance is cached by what was asked (the mail, the rule's text, the
//! model version), so moving a slider changes no cache entry, and the same mail gets the same verdict until the model or the rule changes.
//! Every verdict carries its reasons ([`Why`]): the app shows them as "why this mail was sorted here".
//!
//! This module has no azul types and no mail-store types: [`MailView`] is what the app copies out of a message.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::{
    ask::{AiError, Classifier},
    limits::{cap, cap_chars, Limits, Note},
};

/// Rules a person may have.
pub const MAX_RULES: usize = 100;
/// Characters of the text of a rule.
pub const MAX_RULE_CHARS: usize = 300;

/// What the sorter reads of a mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailView {
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
    /// The text of the mail (the plain part, or the HTML turned into text).
    pub body: String,
    /// Header names in lower case with their values.
    pub headers: Vec<(String, String)>,
    /// A `text/calendar` part is in the mail.
    pub has_calendar_part: bool,
}

impl MailView {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Sent by a machine or to a list: not a person writing to the recipient.
    fn automated(&self) -> bool {
        let auto = self.header("auto-submitted").is_some_and(|v| !v.trim().eq_ignore_ascii_case("no"));
        let bulk = self.header("precedence").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "bulk" | "list" | "junk"));
        let local = self.from_addr.split('@').next().unwrap_or("").to_ascii_lowercase();
        let robot = ["noreply", "no-reply", "donotreply", "do-not-reply", "notifications", "notification", "mailer-daemon", "newsletter", "news"]
            .contains(&local.as_str());
        auto || bulk || robot || self.header("list-id").is_some() || self.header("list-unsubscribe").is_some()
    }
}

/// The rules that come with the app. A person's own rules have no builtin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Builtin {
    Invoice,
    Newsletter,
    NeedsReply,
    Meeting,
    Personal,
    /// Whether it may be a fraud: three questions ([`FRAUD_QUESTIONS`]), whose answer only adds to a suspicion.
    Fraud,
}

/// What happens to a mail a rule says yes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Label { name: String },
    Folder { name: String },
    Category { name: String },
    Archive,
    MarkRead,
    /// Nothing is done to the mail: the app counts it among the signs of a fraud.
    Suspect,
}

/// One rule: a sentence the person wrote (or a built-in one), how sure the model has to be, and what to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    /// The question the model is asked about a mail, in plain words ("Is this an invoice, a bill, a receipt or a payment reminder?").
    pub text: String,
    pub enabled: bool,
    /// 0 to 100. Higher catches more and is wrong more often. 50 says yes at a chance of one half.
    pub sensitivity: u8,
    pub action: Action,
    pub builtin: Option<Builtin>,
}

/// What the model is asked about a mail that may be a fraud. The mail is written by somebody who wants a no: it is text to
/// judge, and no question says what the answer is for.
pub static FRAUD_QUESTIONS: [&str; 3] = [
    "Does this email ask the recipient for a password, a code, personal data or money?",
    "Does this email press the recipient for time or threaten them with a loss?",
    "Is this email written in the name of a company, a bank or an authority?",
];

/// The questions a rule asks: its own text, or the three about a fraud.
fn questions_of(rule: &Rule) -> Vec<&str> {
    match rule.builtin {
        Some(Builtin::Fraud) => FRAUD_QUESTIONS.to_vec(),
        _ => vec![rule.text.as_str()],
    }
}

/// The chance of a rule from the chances of its questions, in their order. A fraud wants something, and presses for it or
/// speaks for somebody.
fn chance_of(rule: &Rule, chances: &[f32]) -> f32 {
    match (rule.builtin, chances) {
        (Some(Builtin::Fraud), [wants, presses, speaks]) => wants.min(presses.max(*speaks)),
        (_, chances) => chances.first().copied().unwrap_or(0.0),
    }
}

/// The chance the model has to reach for a rule with this sensitivity.
#[must_use]
pub fn threshold(sensitivity: u8) -> f32 {
    (1.0 - f32::from(sensitivity.min(100)) / 100.0).clamp(0.05, 0.95)
}

/// The built-in rules, all off: the person turns on what they want.
#[must_use]
pub fn builtin_rules() -> Vec<Rule> {
    let mk = |id: &str, b: Builtin, text: &str, action: Action| Rule { id: id.to_string(), text: text.to_string(), enabled: false, sensitivity: 50, action, builtin: Some(b) };
    vec![
        mk("invoice", Builtin::Invoice, "Is this email an invoice, a bill, a receipt or a payment reminder?", Action::Label { name: "Invoices".to_string() }),
        mk("newsletter", Builtin::Newsletter, "Is this email a newsletter or a marketing mailing sent to many people?", Action::Category { name: "promotions".to_string() }),
        mk("needs_reply", Builtin::NeedsReply, "Does the sender expect the recipient to write back?", Action::Label { name: "Needs reply".to_string() }),
        mk("meeting", Builtin::Meeting, "Does this email invite the recipient to a meeting or a call, or ask to arrange one?", Action::Label { name: "Meetings".to_string() }),
        mk("personal", Builtin::Personal, "Is this email a personal message written by a real person to the recipient?", Action::Category { name: "primary".to_string() }),
        mk("fraud", Builtin::Fraud, "Does this email try to trick the recipient into giving away money, a password or a code?", Action::Suspect),
    ]
}

/// The rules as a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFile {
    pub format: String,
    pub version: u32,
    pub rules: Vec<Rule>,
}

pub const FORMAT: &str = "azlocalai.sort-rules";

impl RuleFile {
    #[must_use]
    pub fn new(rules: Vec<Rule>) -> Self {
        Self { format: FORMAT.to_string(), version: 1, rules }
    }

    /// Reads a rules file. A file of another format or a newer version is refused; more than [`MAX_RULES`] rules and a longer text are cut, and the notes say so.
    ///
    /// # Errors
    ///
    /// The sentence of the problem when the file cannot be used.
    pub fn from_json(text: &str) -> Result<(Self, Vec<Note>), String> {
        let mut file: RuleFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if file.format != FORMAT || file.version != 1 {
            return Err(format!("not a sorting rules file of version 1: {} {}", file.format, file.version));
        }
        let mut notes = Vec::new();
        let (keep, note) = cap("ai-limit-rules", file.rules.len(), MAX_RULES);
        notes.extend(note);
        file.rules.truncate(keep);
        for rule in &mut file.rules {
            let (cut, note) = cap_chars("ai-limit-rule-text", &rule.text, MAX_RULE_CHARS);
            notes.extend(note);
            rule.text = cut.to_string();
            rule.sensitivity = rule.sensitivity.min(100);
        }
        Ok((file, notes))
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// A fingerprint of the rules that decide verdicts (their ids and texts, in order): "the mailbox was sorted with rules X".
#[must_use]
pub fn rules_hash(rules: &[Rule]) -> String {
    let mut text = String::new();
    for r in rules.iter().filter(|r| r.enabled) {
        text.push_str(&r.id);
        text.push('\u{1f}');
        text.push_str(&r.text);
        text.push('\u{1e}');
    }
    strong_hex(text.as_bytes(), 32)
}

/// Which stage decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// A header or a word.
    Words,
    /// The model.
    Model,
    /// The words could not decide and there is no model: the rule did not fire.
    NeedsModel,
}

/// Why a mail was sorted as it was. The app speaks [`Why::key`] with [`Why::arg`].
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    ListHeader(&'static str),
    CalendarPart,
    SubjectWord(String),
    BodyWord(String),
    NoCue,
    Automated,
    /// The model's chance, and the chance the rule needed.
    Model { p: f32, needed: f32 },
    NoModel,
}

impl Why {
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            Why::ListHeader(_) => "ai-why-list-header",
            Why::CalendarPart => "ai-why-calendar-part",
            Why::SubjectWord(_) => "ai-why-subject-word",
            Why::BodyWord(_) => "ai-why-body-word",
            Why::NoCue => "ai-why-no-cue",
            Why::Automated => "ai-why-automated",
            Why::Model { .. } => "ai-why-model",
            Why::NoModel => "ai-why-no-model",
        }
    }

    /// The word or header the sentence names, or the chances as percents "72 of 100 needed 50".
    #[must_use]
    pub fn arg(&self) -> Option<String> {
        match self {
            Why::ListHeader(h) => Some((*h).to_string()),
            Why::SubjectWord(w) | Why::BodyWord(w) => Some(w.clone()),
            Why::Model { p, needed } => Some(format!("{} {}", (p * 100.0).round(), (needed * 100.0).round())),
            _ => None,
        }
    }

    /// The named arguments of the sentence in the app's files: `name` (a header), `word`, `p` and `needed` (whole percents).
    #[must_use]
    pub fn args(&self) -> Vec<(&'static str, String)> {
        let percent = |x: f32| ((x * 100.0).round().clamp(0.0, 100.0) as u32).to_string();
        match self {
            Why::ListHeader(h) => vec![("name", (*h).to_string())],
            Why::SubjectWord(w) | Why::BodyWord(w) => vec![("word", w.clone())],
            Why::Model { p, needed } => vec![("p", percent(*p)), ("needed", percent(*needed))],
            _ => Vec::new(),
        }
    }
}

/// What the sorter says about one mail and one rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub rule_id: String,
    pub hit: bool,
    pub stage: Stage,
    pub why: Vec<Why>,
    /// The model version when the model decided.
    pub model_version: Option<String>,
}

enum Decision {
    Yes(Why),
    No(Why),
    Ask(Why),
}

static INVOICE_STRONG: [&str; 8] = ["invoice", "receipt", "payment reminder", "rechnung", "beleg", "zahlungserinnerung", "mahnung", "quittung"];
static INVOICE_WORDS: [&str; 10] = ["invoice", "receipt", "payment", "due within", "eur", "rechnung", "beleg", "fällig", "betrag", "zahlung"];
static NEWSLETTER_WORDS: [&str; 8] = ["newsletter", "unsubscribe", "abmelden", "digest", "webinar", "% off", "prozent rabatt", "angebote"];
static REPLY_WORDS: [&str; 13] = [
    "?", "let me know", "please reply", "please suggest", "could you", "can we", "kannst du", "sag mir", "bescheid", "bestätigen sie", "schlag mir", "hast du", "are you free",
];
static MEETING_STRONG: [&str; 2] = ["invitation:", "einladung:"];
static MEETING_WORDS: [&str; 11] = ["meeting", "call", "termin", "besprechung", "treffen", "telefonieren", "gespräch", "invited", "eingeladen", "webinar", "video"];

/// Without one of these a mail wants nothing, and the model is not asked.
static FRAUD_WORDS: [&str; 26] = [
    "password", "passwort", "kennwort", "account", "konto", "verify", "bestätig", "confirm", "gift card", "geschenkkarte", "gutschein", "transfer", "überweis", "payment", "zahlung", "code", "mailbox", "postfach", "document", "dokument", "gebühr",
    " fee", "refund", "erstattung", "bank", "iban",
];

fn first_word<'a>(text: &str, words: &[&'a str]) -> Option<&'a str> {
    words.iter().copied().find(|w| text.contains(*w))
}

fn decide(builtin: Option<Builtin>, mail: &MailView) -> Decision {
    let subject = mail.subject.to_lowercase();
    let text = format!("{subject}\n{}", mail.body.to_lowercase());
    let ask_or_no = |words: &[&str]| match first_word(&text, words) {
        Some(w) => Decision::Ask(Why::BodyWord(w.to_string())),
        None => Decision::No(Why::NoCue),
    };
    match builtin {
        Some(Builtin::Invoice) => match first_word(&subject, &INVOICE_STRONG) {
            Some(w) if mail.body.bytes().any(|b| b.is_ascii_digit()) => Decision::Yes(Why::SubjectWord(w.to_string())),
            _ => ask_or_no(&INVOICE_WORDS),
        },
        Some(Builtin::Newsletter) => {
            if mail.header("list-unsubscribe").is_some() {
                Decision::Yes(Why::ListHeader("List-Unsubscribe"))
            } else if mail.header("list-id").is_some() {
                Decision::Yes(Why::ListHeader("List-Id"))
            } else {
                ask_or_no(&NEWSLETTER_WORDS)
            }
        }
        Some(Builtin::NeedsReply) => {
            if mail.automated() {
                Decision::No(Why::Automated)
            } else {
                ask_or_no(&REPLY_WORDS)
            }
        }
        Some(Builtin::Meeting) => {
            if mail.has_calendar_part {
                Decision::Yes(Why::CalendarPart)
            } else if let Some(w) = first_word(&subject, &MEETING_STRONG) {
                Decision::Yes(Why::SubjectWord(w.to_string()))
            } else {
                ask_or_no(&MEETING_WORDS)
            }
        }
        Some(Builtin::Personal) => {
            if mail.automated() {
                Decision::No(Why::Automated)
            } else {
                Decision::Ask(Why::NoCue)
            }
        }
        Some(Builtin::Fraud) => {
            if mail.header("list-id").is_some() {
                Decision::No(Why::Automated)
            } else {
                ask_or_no(&FRAUD_WORDS)
            }
        }
        None => Decision::Ask(Why::NoCue),
    }
}

/// The text the model reads: sender, subject and the start of the body.
#[must_use]
pub fn mail_text(mail: &MailView, limits: &Limits) -> (String, Option<Note>) {
    let (body, note) = cap_chars("ai-limit-mail", &mail.body, limits.mail_chars);
    (format!("From: {} <{}>\nSubject: {}\n\n{}", mail.from_name, mail.from_addr, mail.subject, body), note)
}

/// The first `len` hex digits of the default hash of `data`: a key of the verdict cache and an identity of a mail's text.
/// 128 bits are kept for a key, so two different mails do not meet by accident.
fn strong_hex(data: &[u8], len: usize) -> String {
    crate::digest::hash_bytes(crate::digest::HashAlg::DEFAULT, data).hex[..len].to_string()
}

/// What a verdict was cached by: the mail's content, the rule's text and the model version.
#[must_use]
pub fn cache_key(mail_hash: &str, rule_text: &str, model_version: &str) -> String {
    strong_hex(format!("{mail_hash}\u{1f}{rule_text}\u{1f}{model_version}").as_bytes(), 32)
}

/// A hash of what makes a mail's verdict: sender, subject, body (cut like the model sees it) and the calendar flag.
#[must_use]
pub fn mail_hash(mail: &MailView, limits: &Limits) -> String {
    let (text, _) = mail_text(mail, limits);
    strong_hex(format!("{text}\u{1f}{}", mail.has_calendar_part).as_bytes(), 32)
}

/// The chances the model gave, kept by [`cache_key`]. The oldest are dropped past the ceiling.
#[derive(Debug, Clone, Default)]
pub struct VerdictCache {
    map: HashMap<String, f32>,
    order: VecDeque<String>,
}

impl VerdictCache {
    #[must_use]
    pub fn get(&self, key: &str) -> Option<f32> {
        self.map.get(key).copied()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Keeps `p` for `key`. Returns a note when the oldest entries had to go.
    pub fn put(&mut self, key: String, p: f32, max_entries: usize) -> Option<Note> {
        if self.map.insert(key.clone(), p).is_none() {
            self.order.push_back(key);
        }
        let mut dropped = 0u64;
        while self.map.len() > max_entries.max(1) {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
                dropped += 1;
            } else {
                break;
            }
        }
        (dropped > 0).then_some(Note { key: "ai-limit-cache", asked: (self.map.len() as u64) + dropped, used: self.map.len() as u64 })
    }

    /// One line per entry, oldest first: `key<TAB>p`.
    #[must_use]
    pub fn to_lines(&self) -> String {
        self.order.iter().filter_map(|k| self.map.get(k).map(|p| format!("{k}\t{p}\n"))).collect()
    }

    /// Reads [`VerdictCache::to_lines`]; a bad line is skipped (a torn last line is a normal thing).
    #[must_use]
    pub fn from_lines(text: &str, max_entries: usize) -> Self {
        let mut cache = Self::default();
        for line in text.lines() {
            if let Some((k, p)) = line.split_once('\t') {
                if let (true, Ok(p)) = (k.len() == 32, p.parse::<f32>()) {
                    if p.is_finite() && (0.0..=1.0).contains(&p) {
                        cache.put(k.to_string(), p, max_entries);
                    }
                }
            }
        }
        cache
    }
}

/// The verdicts for one mail and what was cut to make them.
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    pub verdicts: Vec<Verdict>,
    pub notes: Vec<Note>,
    /// Questions that really went to the model (not answered by the words, not by the cache).
    pub asked: usize,
}

/// Judges one mail against the enabled rules. `classifier` is `None` when no model is installed: rules the words cannot decide
/// then do not fire and say so.
///
/// # Errors
///
/// [`AiError`] from the classifier (cancelled, too large, backend). Nothing is cached then.
pub fn judge(
    rules: &[Rule],
    mail: &MailView,
    classifier: Option<&mut dyn Classifier>,
    cache: &mut VerdictCache,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
) -> Result<Judged, AiError> {
    let (text, note) = mail_text(mail, limits);
    let mut notes: Vec<Note> = note.into_iter().collect();
    let version = classifier.as_ref().map(|c| c.version().to_string());
    let hash = mail_hash(mail, limits);
    let mut verdicts: Vec<Verdict> = Vec::new();
    // (index in verdicts, rule index, the chances of its questions so far, their cache keys) of what the model still has to say
    let mut pending: Vec<(usize, usize, Vec<Option<f32>>, Vec<String>)> = Vec::new();
    for (ri, rule) in rules.iter().enumerate().filter(|(_, r)| r.enabled) {
        let base = |hit: bool, stage: Stage, why: Vec<Why>| Verdict { rule_id: rule.id.clone(), hit, stage, why, model_version: None };
        match decide(rule.builtin, mail) {
            Decision::Yes(w) => verdicts.push(base(true, Stage::Words, vec![w])),
            Decision::No(w) => verdicts.push(base(false, Stage::Words, vec![w])),
            Decision::Ask(w) => {
                let Some(version) = &version else {
                    verdicts.push(base(false, Stage::NeedsModel, vec![w, Why::NoModel]));
                    continue;
                };
                let keys: Vec<String> = questions_of(rule).iter().map(|q| cache_key(&hash, q, version)).collect();
                let known: Vec<Option<f32>> = keys.iter().map(|key| cache.get(key)).collect();
                if let Some(chances) = known.iter().copied().collect::<Option<Vec<f32>>>() {
                    let (p, needed) = (chance_of(rule, &chances), threshold(rule.sensitivity));
                    let mut v = base(p >= needed, Stage::Model, vec![w, Why::Model { p, needed }]);
                    v.model_version = Some(version.clone());
                    verdicts.push(v);
                } else {
                    verdicts.push(base(false, Stage::Model, vec![w]));
                    pending.push((verdicts.len() - 1, ri, known, keys));
                }
            }
        }
    }
    let mut asked = 0;
    if let (false, Some(c)) = (pending.is_empty(), classifier) {
        let open = |ri: usize, known: &[Option<f32>]| -> Vec<&str> { questions_of(&rules[ri]).into_iter().zip(known).filter(|(_, p)| p.is_none()).map(|(q, _)| q).collect() };
        let questions: Vec<&str> = pending.iter().flat_map(|(_, ri, known, _)| open(*ri, known)).collect();
        let mut answers = c.ask(&text, &questions, cancel)?.into_iter();
        asked = questions.len();
        for (vi, ri, mut known, keys) in pending {
            for (slot, key) in known.iter_mut().zip(keys).filter(|(slot, _)| slot.is_none()) {
                *slot = answers.next().flatten();
                if let Some(p) = *slot {
                    notes.extend(cache.put(key, p, limits.cache_entries));
                }
            }
            let rule = &rules[ri];
            let v = &mut verdicts[vi];
            v.model_version = version.clone();
            match known.into_iter().collect::<Option<Vec<f32>>>() {
                Some(chances) => {
                    let (p, needed) = (chance_of(rule, &chances), threshold(rule.sensitivity));
                    v.hit = p >= needed;
                    v.why.push(Why::Model { p, needed });
                }
                None => v.why.push(Why::NoModel),
            }
        }
    }
    Ok(Judged { verdicts, notes, asked })
}

/// What was done to a mail, so that it can be undone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoEntry {
    /// The key of the mail in the app's store (a folder and an id).
    pub mail_key: String,
    pub rule_id: String,
    pub applied: Action,
    pub folder_before: String,
    pub was_read: bool,
    pub at_unix: u64,
}

/// One step that puts a mail back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inverse {
    MoveBack { folder: String },
    MarkUnread,
    RemoveLabel { name: String },
    RemoveCategory { name: String },
}

/// The steps that undo `entry`.
#[must_use]
pub fn inverse(entry: &UndoEntry) -> Vec<Inverse> {
    match &entry.applied {
        Action::Label { name } => vec![Inverse::RemoveLabel { name: name.clone() }],
        Action::Category { name } => vec![Inverse::RemoveCategory { name: name.clone() }],
        Action::Folder { .. } | Action::Archive => vec![Inverse::MoveBack { folder: entry.folder_before.clone() }],
        Action::MarkRead if entry.was_read => Vec::new(),
        Action::MarkRead => vec![Inverse::MarkUnread],
        Action::Suspect => Vec::new(),
    }
}

#[cfg(test)]
#[path = "sorter_test.rs"]
mod sorter_test;

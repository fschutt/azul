//! A second look at what the server filed as spam and what it let through: the Junk folder and the Inbox, read again
//! with what the message says about itself and with what the person has done before.
//!
//! The signals are the server's own (`X-Spam-Status`, `X-Spam-Score`), the results of the checks of the sender's
//! domain (`Authentication-Results`: SPF, DKIM, DMARC) and the person's earlier moves of mail of the same sender
//! ([`Learned`]). Each adds or takes away points; the sum is a verdict with its reasons ([`Reason`], which a program says in words). The engine only
//! SUGGESTS a move: a program that moves mail by itself trains the server with its own mistakes, so what the person
//! confirms is what the server is told ([`feedback_keyword`]).
//!
//! No azul types, no network.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::rules::Facts;

/// The file of what was learned, in an account's folder.
pub const FILE: &str = "spam.json";
/// The most addresses that are remembered in each list.
pub const MAX_LEARNED: usize = 5000;
/// Points at which a message is taken for spam, and at or below which it is taken for mail.
const SPAM_AT: i32 = 5;
const HAM_AT: i32 = 0;

/// What the second look says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Spam,
    Ham,
    /// Neither: nothing is suggested.
    Unsure,
}

/// What the second look found. A program says each in the person's language ([`Reason::key`]); this module has no
/// words of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The person said mail of this sender is not spam.
    SenderAllowed,
    /// The person said mail of this sender is spam.
    SenderBlocked,
    /// The server marked the message as spam.
    ServerMarked,
    /// The server's spam score is very high.
    ScoreVeryHigh,
    /// The server's spam score is high.
    ScoreHigh,
    /// The server's spam score is low.
    ScoreLow,
    /// The sender's domain says the message is not from it (DMARC fail).
    DmarcFail,
    /// The sending server may not send for the domain (SPF fail).
    SpfFail,
    /// The signature of the message does not match (DKIM fail).
    DkimFail,
    /// The sender's domain vouches for the message (SPF and DKIM pass).
    DomainVouches,
}

impl Reason {
    /// The key of the sentence that says the reason, in the resources of the program.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Reason::SenderAllowed => "azmail-spam-reason-sender-allowed",
            Reason::SenderBlocked => "azmail-spam-reason-sender-blocked",
            Reason::ServerMarked => "azmail-spam-reason-server-marked",
            Reason::ScoreVeryHigh => "azmail-spam-reason-score-very-high",
            Reason::ScoreHigh => "azmail-spam-reason-score-high",
            Reason::ScoreLow => "azmail-spam-reason-score-low",
            Reason::DmarcFail => "azmail-spam-reason-dmarc-fail",
            Reason::SpfFail => "azmail-spam-reason-spf-fail",
            Reason::DkimFail => "azmail-spam-reason-dkim-fail",
            Reason::DomainVouches => "azmail-spam-reason-domain-vouches",
        }
    }
}

/// A verdict and its reasons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub verdict: Verdict,
    pub points: i32,
    pub reasons: Vec<Reason>,
}

/// A move the second look suggests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suggestion {
    ToJunk,
    ToInbox,
}

/// Senders the person has said are mail (moved out of Junk) and spam (moved into it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learned {
    #[serde(default)]
    pub allow: BTreeSet<String>,
    #[serde(default)]
    pub block: BTreeSet<String>,
}

impl Learned {
    /// The person moved mail of `from` into Junk (`to_junk`) or out of it.
    pub fn moved(&mut self, from: &str, to_junk: bool) {
        let from = from.trim().to_lowercase();
        if from.is_empty() {
            return;
        }
        let (put, take) = if to_junk { (&mut self.block, &mut self.allow) } else { (&mut self.allow, &mut self.block) };
        take.remove(&from);
        if put.len() < MAX_LEARNED || put.contains(&from) {
            put.insert(from);
        }
    }
}

/// The keyword that tells a server the person's verdict: `$junk` for mail moved into Junk, `$notjunk` out of it
/// (RFC 8621 §4.1.3; the same words on IMAP servers that learn from them).
pub fn feedback_keyword(to_junk: bool) -> &'static str {
    if to_junk {
        "$junk"
    } else {
        "$notjunk"
    }
}

fn header<'a>(facts: &'a Facts, name: &str) -> Option<&'a str> {
    facts.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// The result of one check in an `Authentication-Results` header (`spf=pass`, `dmarc=fail`): its word, lower case.
fn auth_result(results: &str, method: &str) -> Option<String> {
    let results = results.to_lowercase();
    // The method is a word of its own: `arc=` is not the end of `dmarc=`.
    let at = results
        .match_indices(&format!("{method}="))
        .map(|(at, _)| at)
        .find(|at| !results[..*at].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric()))?;
    let word: String = results[at + method.len() + 1..]
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    (!word.is_empty()).then_some(word)
}

/// The second look at a message.
pub fn check(facts: &Facts, learned: &Learned) -> Check {
    let mut points = 0i32;
    let mut reasons = Vec::new();
    let mut add = |n: i32, why: Reason| {
        points += n;
        reasons.push(why);
    };
    if learned.allow.contains(&facts.from) {
        add(-10, Reason::SenderAllowed);
    }
    if learned.block.contains(&facts.from) {
        add(10, Reason::SenderBlocked);
    }
    let status_yes = header(facts, "x-spam-status").is_some_and(|v| v.to_lowercase().starts_with("yes"))
        || header(facts, "x-spam-flag").is_some_and(|v| v.eq_ignore_ascii_case("yes"));
    if status_yes {
        add(3, Reason::ServerMarked);
    }
    match facts.spam_score {
        Some(score) if score >= 10.0 => add(3, Reason::ScoreVeryHigh),
        Some(score) if score >= 5.0 => add(2, Reason::ScoreHigh),
        Some(score) if score <= 0.0 => add(-1, Reason::ScoreLow),
        _ => {}
    }
    if let Some(results) = header(facts, "authentication-results") {
        let (spf, dkim, dmarc) = (auth_result(results, "spf"), auth_result(results, "dkim"), auth_result(results, "dmarc"));
        let word = |r: &Option<String>| r.clone().unwrap_or_default();
        if word(&dmarc) == "fail" {
            add(3, Reason::DmarcFail);
        }
        if word(&spf) == "fail" {
            add(2, Reason::SpfFail);
        }
        if word(&dkim) == "fail" {
            add(1, Reason::DkimFail);
        }
        if word(&spf) == "pass" && word(&dkim) == "pass" && word(&dmarc) != "fail" {
            add(-2, Reason::DomainVouches);
        }
    }
    let verdict = if points >= SPAM_AT {
        Verdict::Spam
    } else if points <= HAM_AT {
        Verdict::Ham
    } else {
        Verdict::Unsure
    };
    Check { verdict, points, reasons }
}

/// What looks at a message and says whether it is spam. The headers and the person's moves are one classifier
/// ([`Heuristics`]); a model that runs on this computer can be another, put in its place without a change anywhere
/// else. A classifier only looks: moving is [`suggest`]'s and the person's.
pub trait SpamClassifier {
    /// The verdict for a message, with its reasons.
    fn check(&self, facts: &Facts) -> Check;

    /// The person's verdict on a message they moved into Junk (`is_spam`) or out of it.
    fn learn(&mut self, facts: &Facts, is_spam: bool);
}

/// The classifier of this module: the server's headers, the sender's authentication results and what the person
/// said of the sender before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heuristics {
    pub learned: Learned,
}

impl SpamClassifier for Heuristics {
    fn check(&self, facts: &Facts) -> Check {
        check(facts, &self.learned)
    }

    fn learn(&mut self, facts: &Facts, is_spam: bool) {
        self.learned.moved(&facts.from, is_spam);
    }
}

/// What to suggest for a message in the Inbox (`in_junk` false) or in Junk: spam in the Inbox goes to Junk, mail in
/// Junk goes to the Inbox - only when the look is sure. A message that nothing speaks for either way (no signal at
/// all) is left where the server put it.
pub fn suggest(in_junk: bool, check: &Check) -> Option<Suggestion> {
    match (in_junk, check.verdict) {
        (false, Verdict::Spam) => Some(Suggestion::ToJunk),
        // In Junk, "mail" has to be said by something: no reason at all is the server's word.
        (true, Verdict::Ham) if !check.reasons.is_empty() => Some(Suggestion::ToInbox),
        _ => None,
    }
}

#[cfg(test)]
#[path = "spam_test.rs"]
mod spam_test;

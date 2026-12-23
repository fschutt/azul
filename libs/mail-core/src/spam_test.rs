//! The second look at spam: the signals, the verdict, the suggestion and what is learned.

use super::*;

/// The host the mail is fetched from.
const SERVER: &str = "imap.example.org";

fn mail(from: &str, headers: &[(&str, &str)]) -> Facts {
    let mut f = Facts {
        from: from.to_string(),
        headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        ..Facts::default()
    };
    f.spam_score = f
        .headers
        .iter()
        .find(|(n, _)| n == "x-spam-score")
        .and_then(|(_, v)| v.parse().ok());
    f
}

#[test]
fn a_message_the_domain_disowns_and_the_server_flags_is_spam_with_its_reasons() {
    let c = check(
        &mail(
            "prize@example.net",
            &[("x-spam-status", "Yes, score=7.2"), ("x-spam-score", "7.2"), ("authentication-results", "mx.example.org; spf=fail; dkim=none; dmarc=fail")],
        ),
        &Learned::default(),
        SERVER,
    );
    assert_eq!(c.verdict, Verdict::Spam);
    assert!(c.reasons.contains(&Reason::DmarcFail) && c.reasons.contains(&Reason::ServerMarked), "{c:?}");
    assert_eq!(suggest(false, &c), Some(Suggestion::ToJunk));
    assert_eq!(suggest(true, &c), None, "it is in Junk already");
}

#[test]
fn a_message_the_server_scored_low_is_mail_and_goes_back() {
    let c = check(
        &mail(
            "ben@example.net",
            &[("x-spam-status", "No"), ("x-spam-score", "-1.5"), ("authentication-results", "mx.example.org; spf=pass; dkim=pass; dmarc=pass")],
        ),
        &Learned::default(),
        SERVER,
    );
    assert_eq!(c.verdict, Verdict::Ham);
    assert_eq!(suggest(true, &c), Some(Suggestion::ToInbox));
    assert_eq!(suggest(false, &c), None);
}

#[test]
fn a_message_that_nothing_speaks_for_is_left_where_the_server_put_it() {
    let c = check(&mail("someone@example.net", &[]), &Learned::default(), SERVER);
    assert_eq!((c.verdict, c.points), (Verdict::Ham, 0));
    assert!(c.reasons.is_empty());
    assert_eq!(suggest(true, &c), None, "in Junk with no reason to take it out");
    assert_eq!(suggest(false, &c), None);
}

#[test]
fn a_borderline_message_is_unsure_and_nothing_is_suggested() {
    let c = check(&mail("x@example.net", &[("x-spam-score", "5.5"), ("authentication-results", "mx.example.org; spf=softfail")]), &Learned::default(), SERVER);
    assert_eq!(c.verdict, Verdict::Unsure, "{c:?}");
    assert_eq!((suggest(true, &c), suggest(false, &c)), (None, None));
}

#[test]
fn what_the_person_said_before_wins_over_the_server() {
    let mut learned = Learned::default();
    let flagged = mail("ben@example.net", &[("x-spam-status", "Yes"), ("x-spam-score", "11"), ("authentication-results", "mx.example.org; dmarc=fail")]);
    assert_eq!(check(&flagged, &learned, SERVER).verdict, Verdict::Spam);
    learned.moved("Ben@Example.net", false);
    let c = check(&flagged, &learned, SERVER);
    assert_eq!(c.verdict, Verdict::Ham, "{c:?}");
    assert_eq!(suggest(true, &c), Some(Suggestion::ToInbox));
    // And the other way: a sender moved into Junk is spam, whatever the server thought.
    learned.moved("ben@example.net", true);
    assert!(!learned.allow.contains("ben@example.net") && learned.block.contains("ben@example.net"));
    assert_eq!(check(&mail("ben@example.net", &[]), &learned, SERVER).verdict, Verdict::Spam);
}

#[test]
fn what_is_learned_is_capped_and_an_empty_sender_is_nothing() {
    let mut learned = Learned::default();
    for n in 0..MAX_LEARNED + 5 {
        learned.moved(&format!("s{n}@example.net"), true);
    }
    assert_eq!(learned.block.len(), MAX_LEARNED);
    learned.moved("  ", true);
    assert_eq!(learned.block.len(), MAX_LEARNED);
}

#[test]
fn the_server_is_told_by_the_keywords_of_the_verdict() {
    assert_eq!(feedback_keyword(true), "$junk");
    assert_eq!(feedback_keyword(false), "$notjunk");
}

#[test]
fn an_authentication_result_is_read_by_its_method() {
    let r = "mx.example.org; spf=pass smtp.mailfrom=a@b; dkim=fail header.d=b; dmarc=pass (p=none)";
    assert_eq!(auth_result(r, "spf").as_deref(), Some("pass"));
    assert_eq!(auth_result(r, "dkim").as_deref(), Some("fail"));
    assert_eq!(auth_result(r, "dmarc").as_deref(), Some("pass"));
    assert_eq!(auth_result(r, "arc"), None);
}

#[test]
fn a_classifier_is_behind_a_trait_and_the_heuristics_learn_from_the_persons_moves() {
    fn verdict_of(classifier: &dyn SpamClassifier, facts: &Facts) -> Verdict {
        classifier.check(facts).verdict
    }
    let mut heuristics = Heuristics { server: SERVER.to_string(), ..Heuristics::default() };
    let flagged = mail("ben@example.net", &[("x-spam-status", "Yes"), ("x-spam-score", "11"), ("authentication-results", "mx.example.org; dmarc=fail")]);
    assert_eq!(verdict_of(&heuristics, &flagged), Verdict::Spam);
    heuristics.learn(&flagged, false);
    assert_eq!(verdict_of(&heuristics, &flagged), Verdict::Ham);
    heuristics.learn(&flagged, true);
    assert_eq!(verdict_of(&heuristics, &mail("ben@example.net", &[])), Verdict::Spam);
}

#[test]
fn every_reason_has_a_key_of_its_own() {
    let all = [
        Reason::SenderAllowed,
        Reason::SenderBlocked,
        Reason::ServerMarked,
        Reason::ScoreVeryHigh,
        Reason::ScoreHigh,
        Reason::ScoreLow,
        Reason::DmarcFail,
        Reason::SpfFail,
        Reason::DkimFail,
    ];
    let keys: BTreeSet<&str> = all.iter().map(|r| r.key()).collect();
    assert_eq!(keys.len(), all.len());
    assert!(keys.iter().all(|k| k.starts_with("azmail-spam-reason-")));
}

#[test]
fn what_the_mail_itself_shows_adds_to_the_check() {
    use crate::phish::{Look, Sign, Warning};
    let quiet = || Check { verdict: Verdict::Ham, points: 0, reasons: vec![] };
    assert_eq!(with_signs(quiet(), &Look::default()), quiet());
    let odd = Look { signs: vec![Sign::Wants, Sign::Presses, Sign::BareLink], points: 3, ..Look::default() };
    let check = with_signs(quiet(), &odd);
    assert_eq!((check.verdict, check.points), (Verdict::Unsure, 3));
    assert_eq!(check.reasons, [Reason::Odd(Sign::Wants), Reason::Odd(Sign::BareLink)], "one sentence is said once");
    // the person allowed the sender, and the mail pretends to be somebody all the same
    let allowed = Check { verdict: Verdict::Ham, points: -10, reasons: vec![Reason::SenderAllowed] };
    assert_eq!(with_signs(allowed.clone(), &odd).verdict, Verdict::Ham);
    let pretends = Look { warning: Some(Warning::Program { file: "x".into() }), points: 6, ..Look::default() };
    let check = with_signs(allowed, &pretends);
    assert_eq!(check.verdict, Verdict::Spam);
    assert!(check.reasons.contains(&Reason::Pretends));
}

#[test]
fn only_the_accounts_own_server_is_believed_and_only_its_no() {
    let of = |results: &str, server: &str| check(&mail("ben@example.net", &[("authentication-results", results)]), &Learned::default(), server);
    assert_eq!(of("mx.example.org; dmarc=fail", SERVER).reasons, [Reason::DmarcFail]);
    for (results, server) in [
        ("mx.example.org; spf=pass; dkim=pass; dmarc=pass", SERVER),
        ("mx.stranger.example; dmarc=fail", SERVER),
        ("mx.stranger.example; dmarc=pass", SERVER),
        ("mx.example.org; dmarc=fail", ""),
        ("", SERVER),
    ] {
        assert_eq!(of(results, server).reasons, [], "{results} for {server}");
    }
}

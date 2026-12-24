use std::collections::BTreeSet;

use super::*;
use crate::ws_look::say;

fn reason(why: Cause) -> Reason {
    Reason::new(why, "the sentence of the server")
}

/// One of each: a new cause does not compile without its words, and it is to have words of its own.
fn all() -> Vec<Cause> {
    let net = [Net::Unreachable, Net::NoLink, Net::TimedOut, Net::LinkLost, Net::Unreadable, Net::AskingEnded].map(Cause::Net);
    let rest = [
        Cause::PinBudget, Cause::MemoryFull, Cause::Unsupported, Cause::NeedsDatabase, Cause::NoSite, Cause::VersionMissing, Cause::NoServer, Cause::Preparing, Cause::NotYet, Cause::NotSeen, Cause::NotHeldBack,
        Cause::NotForIt, Cause::NoDatabase, Cause::DatabaseCheck, Cause::StatementsFail, Cause::StatementsUnasked, Cause::SecretsStay, Cause::LogBroken, Cause::TooOld, Cause::Busy, Cause::AccessUnsure,
        Cause::AccessMissing, Cause::MailRefused, Cause::Stranger, Cause::SecretUnset(vec!["DB_PASSWORD".to_string()]), Cause::AppStarts, Cause::AppDown, Cause::NotSetUp,
    ];
    net.into_iter().chain(rest).collect()
}

#[test]
fn a_cause_that_is_known_is_said_in_the_language_of_the_window() {
    let _words = azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de-DE");
    let mut said = BTreeSet::new();
    for one in all() {
        for answer in [Answer::<()>::Refused(reason(one.clone())), Answer::Failed(reason(one.clone())), Answer::NotAsked(reason(one.clone())), Answer::NotKnown(reason(one.clone()))] {
            let words = say(&trouble(&answer).unwrap());
            assert!(!words.contains("the sentence") && !words.starts_with("azworkspace-"), "{one:?}: {words}");
            // Behind another sentence it is the same.
            let missed = say(&Words::new("azworkspace-advdb-missed").arg("servers", "pages-1").arg("why", why(&answer).unwrap()));
            assert_eq!(missed, format!("pages-1 hat die Änderung nicht erhalten: {words}"));
            said.insert(words);
        }
    }
    // Two ways to be out of reach, three to give no answer and two to be too old have the same words.
    assert_eq!(said.len(), all().len() - 4);
}

#[test]
fn a_failure_without_a_known_cause_says_how_it_ended_and_then_the_words_of_the_server() {
    let _words = azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de-DE");
    assert_eq!(say(&trouble(&Answer::<()>::Failed(reason(Cause::HalfApplied))).unwrap()), "Fehlgeschlagen: the sentence of the server");
    let other = || reason(Cause::Unlisted("io".to_string()));
    let left = |part: Left| Answer::Partly { did: (), left: vec![part] };
    for (answer, words) in [
        (Answer::Refused(other()), "Abgelehnt: "),
        (Answer::Failed(other()), "Fehlgeschlagen: "),
        (left(Left::Undone(other())), "Fehlgeschlagen: "),
        (left(Left::Open(other())), "Unbekannt: "),
        (Answer::NoAnswer { sent: Sent::No, reason: other() }, "Nicht erreicht: "),
        (Answer::NoAnswer { sent: Sent::Maybe, reason: other() }, "Unbekannt: "),
        (Answer::NotKnown(other()), "Unbekannt: "),
        (Answer::NotAsked(other()), "Nicht gefragt: "),
    ] {
        assert_eq!(say(&trouble(&answer).unwrap()), format!("{words}the sentence of the server"));
        assert_eq!(why(&answer).unwrap(), "the sentence of the server");
    }
    assert_eq!((trouble(&Answer::Done(())), why(&Answer::Done(()))), (None, None));
}

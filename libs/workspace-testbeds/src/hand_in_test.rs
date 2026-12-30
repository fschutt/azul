use super::*;
use crate::smtp_relay_sim::{Event, Rcpt, SmtpRelaySim};

fn hand(sim: &SmtpRelaySim) -> Handed {
    hand_in_at(("127.0.0.1", sim.port()), "a@example.net", "b@example.org", "Subject: x\n\ntext\n").unwrap()
}

fn open_relay() -> SmtpRelaySim {
    let sim = SmtpRelaySim::start("user", "password");
    sim.require_auth(false);
    sim
}

#[test]
fn a_letter_is_taken_or_the_answer_says_why_not() {
    let sim = open_relay();
    assert_eq!(hand(&sim), Handed::Taken);
    assert!(sim.events().iter().any(|event| matches!(event, Event::Data(_))));

    let sim = open_relay();
    sim.recipients(Rcpt::Refuse(550, "5.1.1 nobody here".to_string()));
    let Handed::Refused(why) = hand(&sim) else { panic!("it was taken") };
    assert!(why.starts_with("550") && why.contains("nobody here"), "{why}");
    assert!(!sim.events().iter().any(|event| matches!(event, Event::Data(_))), "nothing follows a no");
}

#[test]
fn a_line_with_a_dot_does_not_end_the_letter() {
    assert_eq!(lines("a\n.\n..b\r\nc"), "a\r\n..\r\n...b\r\nc\r\n");
}

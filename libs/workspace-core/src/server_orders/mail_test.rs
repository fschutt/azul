use azlin_orders::{OsRng, SecretText, Unsure};
use azlin_root::mail::Mark;

use super::*;
use crate::server_orders::server_orders_test::{key, own, with, Answer};

const ANNA: &str = "anna@example.org";

fn mail(done: Done) -> Answer {
    Ended::Done(azlin_root::Done::Mail(done))
}

fn no(no: No) -> Answer {
    Ended::No(azlin_root::No::Mail(no))
}

fn renewed() -> Renewed {
    Renewed {
        password: SecretText::new("made".into()),
        ways_in: Seen::Known(WaysIn { app_passwords: 2, api_keys: 1, passkeys: 0, kept: 4 }),
        programs: Seen::Known(5),
        notices: Seen::Known(6),
        rules: Seen::Known(0),
        copy: DriveCopy::NoCopy,
    }
}

fn add(address: &str, answers: Vec<Answer>) -> Outcome<Made> {
    with(answers.into_iter().map(own).collect(), |owned, known| owned.add_mailbox(known, address, NewPassword::FromServer, &mut OsRng))
}

fn new_password(answer: Answer) -> Outcome<(Secret, EndedSignIns)> {
    with(vec![own(answer)], |owned, known| owned.new_password(known, ANNA, Others::End, &mut OsRng))
}

fn new_administrator(answer: Answer) -> Outcome<()> {
    with(vec![own(answer)], |owned, known| owned.new_administrator(known, &mut OsRng))
}

#[test]
fn a_new_mailbox_tells_its_password_once() {
    let made = Password::Made { password: SecretText::new("made".into()) };
    assert_eq!(add(ANNA, vec![mail(Done::Added(made))]), Ok(Made::ByTheServer(Secret::new("made"))));
    assert_eq!(add(ANNA, vec![mail(Done::Added(Password::AsTyped))]), Ok(Made::AsTyped));
    // an address that would be something else on the server goes nowhere: no answer is waiting
    for address in ["", "anna", "../anna@example.org", "a b@example.org", "anna@example.org\nx"] {
        assert_eq!(add(address, Vec::new()).unwrap_err().key, "azworkspace-mail-failed", "{address:?}");
    }
}

#[test]
fn a_mailbox_that_is_there_already_gets_a_new_password() {
    let make = |answers: Vec<Answer>| with(answers.into_iter().map(own).collect(), |owned, known| owned.make_mailbox(known, ANNA, &mut OsRng));
    let made = || mail(Done::Added(Password::Made { password: SecretText::new("made".into()) }));
    assert_eq!(make(vec![no(No::NoMailbox), made()]), Ok(Got::Mailbox(Made::ByTheServer(Secret::new("made")))));
    let Ok(Got::NewPassword { password, ended }) = make(vec![mail(Done::Renewed(renewed()))]) else { panic!("it was there") };
    assert_eq!((password, ended.app_passwords), (Secret::new("made"), 2));
    // another reason is not followed by an order that makes one
    assert_eq!(make(vec![no(No::NotAMailbox)]).unwrap_err().key, "azworkspace-password-not-a-mailbox");
    assert_eq!(make(vec![Ended::NotKnown(Unsure::NotSeen)]).unwrap_err().key, UNSURE);
}

#[test]
fn every_no_of_the_mail_server_has_a_sentence() {
    for (why, words) in [
        (No::NotUp, "azworkspace-mail-admin-nobody"),
        (No::OtherProgram, "azworkspace-mail-admin-port"),
        (No::ListenerNotKnown, "azworkspace-mail-admin-unknown"),
        (No::NoDomain, "azworkspace-mail-no-domain"),
        (No::AddressTaken, "azworkspace-mail-address-taken"),
        (No::NoPassword, "azworkspace-mail-password-unfit"),
        (No::NoMailbox, GONE),
        (No::NotAMailbox, "azworkspace-password-not-a-mailbox"),
        (No::NotThere, "azworkspace-mail-no-server"),
        (No::NotStored, "azworkspace-mail-not-stored"),
        (No::Refused, "azworkspace-orders-refused"),
    ] {
        assert_eq!(add(ANNA, vec![no(why)]).unwrap_err().key, words);
        assert_eq!(new_password(no(why)).unwrap_err().key, words);
    }
    assert_eq!(add(ANNA, vec![no(No::NoDomain)]).unwrap_err().get("domain"), Some("example.org"));
}

#[test]
fn a_test_mail_goes_to_an_address_and_its_password_is_shown_nowhere() {
    let password = Secret::new("typed-by-a-person");
    let send = |address: &str, answers: Vec<Answer>| with(answers.into_iter().map(own).collect(), |owned, known| owned.try_mailbox(known, address, &password, &mut OsRng));
    let tried = azlin_root::mail::Tried::Arrived { seconds: 3 };
    assert_eq!(send(ANNA, vec![mail(Done::Tried(tried))]), Ok(TestMail { address: ANNA.to_string(), tried }));
    for address in ["", "no-at-sign", "a@b@c", "anna@", "an na@example.org", "anna@example.org'; rm"] {
        assert_eq!(send(address, Vec::new()).unwrap_err().key, "azworkspace-test-mail-address-bad", "{address:?}");
    }
    let words = send(ANNA, vec![no(No::OtherProgram)]).unwrap_err();
    assert_eq!(words.key, "azworkspace-mail-admin-port");
    assert!(!format!("{words:?}").contains("typed"));
}

#[test]
fn a_new_password_says_what_is_still_open() {
    let (secret, ended) = new_password(mail(Done::Renewed(renewed()))).unwrap();
    assert_eq!(secret.expose(), "made");
    assert_eq!(ended, EndedSignIns { app_passwords: 2, api_keys: 1, passkeys: 0, programs: 5, notices: 6, kept: 4, unsure: false, open: Vec::new() });

    let part = Renewed { ways_in: Seen::NotKnown, programs: Seen::NotKnown, notices: Seen::NotKnown, rules: Seen::NotKnown, copy: DriveCopy::NotWritten, ..renewed() };
    let (secret, ended) = new_password(mail(Done::Renewed(part))).unwrap();
    // the password is told all the same: it is in force
    assert!(secret.expose() == "made" && ended.unsure);
    let open: Vec<&str> = ended.open.iter().map(|words| words.key.as_str()).collect();
    assert_eq!(
        open,
        ["azworkspace-password-keys-open", "azworkspace-password-not-stored", "azworkspace-password-notices-open", "azworkspace-password-programs-open", "azworkspace-password-rules-unknown"]
    );
    let on = new_password(mail(Done::Renewed(Renewed { rules: Seen::Known(2), ..renewed() }))).unwrap().1;
    assert_eq!(on.open[0].get("count"), Some("2"));
}

#[test]
fn a_change_without_an_answer_is_not_called_a_failure() {
    assert_eq!(new_password(Ended::NotKnown(Unsure::NotSeen)).unwrap_err().key, UNSURE);
    assert_eq!(key(add(ANNA, vec![Ended::NotKnown(Unsure::NoAnswer)])), "azworkspace-orders-no-answer");
    // an answer to another question
    assert_eq!(key(new_password(mail(Done::NewAdministrator))), "azworkspace-orders-no-answer");
    assert_eq!(key(new_administrator(Ended::Done(azlin_root::Done::PortClosed))), "azworkspace-orders-no-answer");
}

#[test]
fn a_lock_says_what_the_server_said() {
    let lock = |answer| with(vec![own(answer)], |owned, known| owned.lock_mailbox(known, ANNA, &mut OsRng));
    let locked = Locked {
        mark: Mark::made(&[1; 8]),
        ways_in: Seen::Known(WaysIn { app_passwords: 2, api_keys: 1, passkeys: 0, kept: 0 }),
        programs: Seen::NotKnown,
        notices: Seen::Known(6),
        sends: Seen::Known(1),
        copy: DriveCopy::Written,
    };
    assert_eq!(lock(mail(Done::Locked(locked.clone()))), Ok(locked));
    assert_eq!(lock(no(No::NoMailbox)).unwrap_err().key, GONE);
    assert_eq!(lock(Ended::NotKnown(Unsure::NotSeen)).unwrap_err().key, UNSURE);
    assert_eq!(key(lock(mail(Done::NewAdministrator))), "azworkspace-orders-no-answer");
}

#[test]
fn an_administrator_that_kept_the_old_password_is_told_from_one_with_half_a_change() {
    assert_eq!(new_administrator(mail(Done::NewAdministrator)), Ok(()));
    let stopped = |why, left| new_administrator(Ended::Stopped { why: azlin_root::No::Mail(why), left }).unwrap_err().key;
    assert_eq!(stopped(No::NotLetIn, Left::AsBefore), "azworkspace-access-mail-admin");
    assert_eq!(stopped(No::OldTokens, Left::Changed), "azworkspace-orders-half");
    assert_eq!(stopped(No::NotUp, Left::NotKnown), "azworkspace-orders-half");
}

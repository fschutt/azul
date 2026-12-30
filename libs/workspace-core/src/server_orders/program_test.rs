use azlin_orders::{Ended, OsRng, Unsure};

use super::*;
use crate::server_orders::server_orders_test::{own, with, Answer};

const NEW: Version = Version { major: 1, minor: 4, patch: 0 };

fn order() -> Order {
    let name = |text: &str| crate::server_orders::watch::DnsName::try_from(text.to_string()).unwrap();
    Order::SetUp { version: NEW, domain: name("example.org"), host: name("mail.example.org") }
}

fn give(order: Order, answer: Answer) -> Outcome<Done> {
    with(vec![own(answer)], |owned, known| owned.mail_program(known, order, &[], &mut OsRng))
}

fn mail(done: azlin_root::mail::Done) -> Answer {
    Ended::Done(azlin_root::Done::Mail(done))
}

#[test]
fn an_order_about_the_program_brings_its_answer() {
    assert_eq!(give(Order::Restart, mail(azlin_root::mail::Done::Program(Done::Restarted))), Ok(Done::Restarted));
    // the answer to another question is none
    assert_eq!(give(Order::Restart, mail(azlin_root::mail::Done::NewAdministrator)).unwrap_err().key, "azworkspace-orders-no-answer");
    assert_eq!(give(Order::Restart, Ended::NotKnown(Unsure::NotSeen)).unwrap_err().key, "azworkspace-orders-no-answer");
}

#[test]
fn every_no_about_the_program_has_a_sentence() {
    for (why, key) in [
        (No::Archive, "azworkspace-install-archive"),
        (No::OtherVersion, "azworkspace-mail-program-no-start"),
        (No::DoesNotStart, "azworkspace-mail-program-no-start"),
        (No::NoRoom, "azworkspace-orders-no-room"),
        (No::FolderClosed, "azworkspace-mail-program-opt-closed"),
        (No::OtherRuns(NEW), "azworkspace-mail-program-other"),
        (No::OtherService, "azworkspace-mail-program-not-ours"),
        (No::PortTaken(25), "azworkspace-mail-program-port"),
        (No::PortsNotKnown, "azworkspace-lock-ports-not-known"),
        (No::NotLockedDown, "azworkspace-mail-program-lock-first"),
        (No::FirstStart, "azworkspace-install-recovery"),
        (No::NoDomain, "azworkspace-mail-no-domain"),
        (No::Upgrading, "azworkspace-mail-program-upgrading"),
        (No::NotNewer, "azworkspace-mail-program-not-newer"),
        (No::DataElsewhere, "azworkspace-mail-program-data-elsewhere"),
        (No::OlderThanData(NEW), "azworkspace-mail-program-older-than-mail"),
        (No::DataNotKnown, "azworkspace-mail-program-mail-not-known"),
        (No::NotAtStart, "azworkspace-orders-refused"),
        (No::Setting(Part::Doors), "azworkspace-orders-refused"),
    ] {
        let words = give(order(), Ended::No(azlin_root::No::Mail(azlin_root::mail::No::Program(why)))).unwrap_err();
        assert_eq!(words.key, key, "{why:?}");
    }
    let no_domain = give(order(), Ended::No(azlin_root::No::Mail(azlin_root::mail::No::Program(No::NoDomain)))).unwrap_err();
    assert_eq!(no_domain.get("domain"), Some("example.org"));
}

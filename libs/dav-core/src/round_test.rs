use std::{sync::Arc, time::Duration};

use azul_storage::testing::TempDir;

use super::{pause, round, Problem, Round};
use crate::{
    account::Accounts,
    account::account_test::{added, MemoryRing},
    client::Kind,
    fake::{Fake, Fault, Ways},
    http::Http,
    sync::Options,
    url::Url,
};

fn stop() -> bool {
    false
}

fn title(t: &str) -> String {
    t.to_string()
}

struct Bed {
    _dir: TempDir,
    server: Arc<Fake>,
    accounts: Accounts,
    id: String,
    book: Url,
}

fn bed() -> Bed {
    let dir = TempDir::new("dav-round");
    let server = Arc::new(Fake::new("example.org", "ann@example.org", "pw", Ways::default()));
    let book = server.collection(Kind::Contacts, "book");
    let _ = server.collection(Kind::Events, "home");
    let accounts = Accounts::new(dir.path());
    let id = added(&accounts, &server, &MemoryRing::default()).id;
    Bed { _dir: dir, server, accounts, id, book }
}

fn run(bed: &Bed, password: &str, look: bool) -> Round {
    let http: Arc<dyn Http> = bed.server.clone();
    let options = Options { retry_refused: false, copy_title: &title, stop: &stop };
    round(&bed.accounts, &bed.id, Kind::Contacts, &http, password, look, &options)
}

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nFN:Ann\r\nEND:VCARD\r\n";

#[test]
fn a_round_syncs_the_chosen_books_and_says_when() {
    let bed = bed();
    bed.server.write(&bed.book, "1.vcf", Some(CARD));
    let done = run(&bed, "pw", false);
    assert_eq!(done.first_problem(), None);
    assert!(done.changed());
    let account = done.account.unwrap();
    assert!(account.synced(Kind::Contacts).is_some() && account.synced(Kind::Events).is_none());
    assert!(!run(&bed, "pw", false).changed());
}

#[test]
fn a_new_book_is_offered_and_a_missing_one_keeps_its_entries() {
    let bed = bed();
    bed.server.write(&bed.book, "1.vcf", Some(CARD));
    run(&bed, "pw", false);
    let _ = bed.server.collection(Kind::Contacts, "club");
    let account = run(&bed, "pw", true).account.unwrap();
    let club = account.of(Kind::Contacts).find(|c| c.name == "club").unwrap();
    assert!(!club.chosen);
    bed.server.remove_collection(&bed.book);
    let done = run(&bed, "pw", true);
    assert_eq!(done.first_problem(), Some(&Problem::Gone));
    let account = done.account.unwrap();
    let book = account.of(Kind::Contacts).find(|c| c.name == "book").unwrap();
    assert!(book.gone && book.chosen);
    assert_eq!(bed.accounts.shelf(&bed.id, book).unwrap().load().unwrap().items.len(), 1);
}

#[test]
fn what_went_wrong_is_said_and_one_wrong_password_stops_the_round() {
    let bed = bed();
    let _ = bed.server.requests();
    let done = run(&bed, "wrong", false);
    assert_eq!(done.first_problem(), Some(&Problem::Login));
    assert_eq!(bed.server.requests().len(), 1);
    assert_eq!(done.account.unwrap().synced(Kind::Contacts), None);
    bed.server.fail(&[Fault::Before]);
    assert_eq!(run(&bed, "pw", false).first_problem(), Some(&Problem::Offline));
    bed.server.fail(&[Fault::Status(503)]);
    assert!(run(&bed, "pw", false).first_problem().unwrap().passes());
}

#[test]
fn the_pause_grows_and_ends_at_two_hours() {
    let secs = |n| pause(n, None).as_secs();
    assert_eq!((secs(0), secs(1), secs(2), secs(5)), (60, 60, 120, 960));
    assert_eq!(secs(4_000_000), 7_200);
    assert_eq!(pause(1, Some(Duration::from_secs(300))).as_secs(), 300);
}

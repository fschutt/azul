//! The database of the deliveries, on a real SQLite.

use super::*;
use crate::sqlite_db::Sqlite;
use crate::tests::ready;

const T: i64 = 1_767_100_000;

fn inbox() -> (Inbox<Sqlite>, Sqlite) {
    let db = Sqlite::new();
    let client = Client::new(db.clone(), "http://127.0.0.1:1", None);
    (Inbox::new(client), db)
}

fn delivery(body: &str, signature: &str) -> Delivery {
    Delivery::new(
        "stripe",
        vec![("stripe-signature".to_string(), signature.to_string())],
        body.as_bytes().to_vec(),
        UnixSecs::new(T),
    )
}

fn bodies(inbox: &Inbox<Sqlite>) -> Vec<String> {
    let found = ready(inbox.oldest(10)).unwrap();
    assert!(found.unreadable.is_empty());
    found
        .deliveries
        .iter()
        .map(|d| String::from_utf8(d.body.clone()).unwrap())
        .collect()
}

#[test]
fn a_delivery_comes_back_as_it_was_and_once() {
    let (inbox, _db) = inbox();
    let first = delivery("{\"id\":\"evt_1\"}\u{0}", "t=1,v1=aa");
    assert_eq!(ready(inbox.take(&first)).unwrap(), Taken::Waits);
    assert_eq!(ready(inbox.take(&first)).unwrap(), Taken::Waits);
    assert_eq!(ready(inbox.oldest(10)).unwrap().deliveries, [first.clone()]);
    ready(inbox.note(&[first.id], &[])).unwrap();
    assert!(bodies(&inbox).is_empty());
}

/// Somebody knows what a payment company will send, and sends it first with a signature of his own. The real one has to be
/// read all the same.
#[test]
fn a_forged_one_does_not_take_the_place_of_the_real_one() {
    let (inbox, _db) = inbox();
    for signature in ["t=1,v1=forged", "t=1,v1=real"] {
        let one = delivery("{\"id\":\"evt_1\"}", signature);
        assert_eq!(ready(inbox.take(&one)).unwrap(), Taken::Waits);
    }
    assert_eq!(bodies(&inbox).len(), 2);
}

#[test]
fn one_that_has_to_wait_stands_behind_the_others() {
    let (inbox, _db) = inbox();
    for body in ["a", "b"] {
        ready(inbox.take(&delivery(body, "s"))).unwrap();
    }
    let first = ready(inbox.oldest(1)).unwrap().deliveries.remove(0);
    ready(inbox.note(&[], &[first.id.clone()])).unwrap();
    let order: Vec<String> = ready(inbox.oldest(10))
        .unwrap()
        .deliveries
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(order.len(), 2);
    assert_eq!(order[1], first.id);
}

/// A stranger fills the database. The company hears "not now" and sends again, and one that waits already is told so.
#[test]
fn a_full_database_says_so() {
    for (column, most) in [("count", MOST), ("bytes", 1)] {
        let (inbox, db) = inbox();
        let here = delivery("here", "s");
        ready(inbox.take(&here)).unwrap();
        let bytes = i64::try_from(MOST_BYTES.get()).unwrap();
        db.exec(&format!(
            "with recursive n(i) as (select 1 union all select i + 1 from n where i < {most}) \
             insert into deliveries select 'x' || i, 'stripe', 1, 0, {bytes} / {most}, '[]', '' from n"
        ));
        assert_eq!(
            ready(inbox.take(&delivery("new", "s"))).unwrap(),
            Taken::Full,
            "{column}"
        );
        assert_eq!(ready(inbox.take(&here)).unwrap(), Taken::Waits, "{column}");
    }
}

#[test]
fn a_row_that_cannot_be_read_is_named() {
    let (inbox, db) = inbox();
    ready(inbox.take(&delivery("good", "s"))).unwrap();
    db.exec("insert into deliveries values('bad', 'stripe', 1, 0, 1, 'no list', '')");
    let found = ready(inbox.oldest(10)).unwrap();
    assert_eq!(found.unreadable, ["bad"]);
    assert_eq!(found.deliveries.len(), 1);
}

#[test]
fn a_database_that_does_not_answer_keeps_nothing() {
    let (inbox, db) = inbox();
    db.fail_once("insert into deliveries");
    assert!(ready(inbox.take(&delivery("a", "s"))).is_err());
    assert!(bodies(&inbox).is_empty());
}

#[test]
fn a_log_line_shows_nobody() {
    let one = delivery("{\"email\":\"anna@example.org\"}", "secret");
    let line = format!("{one:?}");
    assert!(!line.contains("anna") && !line.contains("secret"), "{line}");
}

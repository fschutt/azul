//! An order about an account reaches the table, and only the operator's word counts there.

use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::key_trust;
use clap::Parser;

use super::super::map_tests::with_a_published_epoch;
use super::*;

const ANNA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const LINK: &str = "abcdefghijkl";
const DAY: i64 = 86_400;
/// 30 December 2026, 12:00.
const NOON: i64 = 1_798_632_000;

#[derive(Parser)]
struct Line {
    #[command(subcommand)]
    cmd: OrderCmd,
}

/// The order of a command line, typed at noon on 30 December 2026.
fn typed(words: &[&str]) -> Result<Does, String> {
    let line = std::iter::once("azctl").chain(words.iter().copied());
    let line = Line::try_parse_from(line).map_err(|e| e.to_string())?;
    line.cmd.does(NOON).map_err(|e| e.to_string())
}

fn anna() -> AccountId {
    ANNA.parse().expect("an account")
}

async fn ordered(ctl: &Ctl, does: Does) -> anyhow::Result<Action> {
    give(ctl, "trial", anna(), does, true, false).await
}

/// What a server takes out of the table: the orders that count, the oldest first.
async fn counts(ctl: &Ctl) -> Vec<Said> {
    let trust = own_trust(ctl, "trial").await.expect("the map keys");
    let sql = "select text from account_orders order by number";
    let rows = ctl.client.query(sql, vec![]).await.expect("a read");
    let texts: Vec<String> = rows.iter().map(|row| row.str("text")).collect();
    let texts = texts.iter().map(String::as_str);
    let found = azlin_oprows::to_send(texts, &trust, now(), |_| Ok::<u64, ()>(0));
    let send = found.expect("no registry to ask").send;
    send.iter().map(|order| *order.claims()).collect()
}

async fn put(ctl: &Ctl, number: i64, text: &str) {
    let row = args![ANNA, number, text, 0_i64];
    ctl.client.execute(ADD, row).await.expect("a row");
}

#[test]
fn an_order_stands_in_the_table_and_the_operator_signed_it() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let plan = give(&ctl, "trial", anna(), Does::Lock, true, true).await;
        let plan = plan.expect("a plan");
        assert!(plan.is_destructive() && !plan.done);
        assert!(plan.text().contains("still reads"), "{}", plan.text());
        assert!(counts(&ctl).await.is_empty(), "a plan writes no row");

        let before = now();
        let link = about_link(LINK, LinkIs::Blocked).expect("a link");
        let all = [Does::Lock, Does::Close, link, Does::Unlock];
        for does in all {
            ordered(&ctl, does).await.expect("ordered");
        }
        let found = counts(&ctl).await;
        let does: Vec<Does> = found.iter().map(|said| said.does).collect();
        assert_eq!(does, all, "in the order in which they were given");
        assert!(found.iter().all(|said| said.account == anna()));
        let first = i64::try_from(found[0].number.get()).unwrap();
        assert!(first >= before, "the number is the second: {first}");
    });
}

/// The control database came back from the copy of yesterday, and the order of today is not in it. RED when the next order gets a number
/// that the storage has heard: then it does nothing, and nobody hears of it.
#[test]
fn the_next_order_counts_also_when_the_table_forgot_the_last_one() {
    let said = |number: u64| Said {
        account: anna(),
        number: NonZeroU64::new(number).unwrap(),
        day: day_of(NOON).unwrap(),
        does: Does::Lock,
    };
    let after = |numbers: &[u64], now: i64| {
        let earlier = Earlier {
            orders: numbers.iter().map(|number| said(*number)).collect(),
            not_ours: 0,
        };
        earlier.next(now).map(NonZeroU64::get)
    };
    let second = u64::try_from(NOON).unwrap();
    // today's order is lost, and with it its number
    assert_eq!(after(&[], NOON).unwrap(), second);
    assert_eq!(after(&[second - 90_000], NOON).unwrap(), second);
    // two in one second, and a clock that was set back
    assert_eq!(after(&[second], NOON).unwrap(), second + 1);
    assert_eq!(after(&[second], NOON - DAY).unwrap(), second + 1);
    assert_eq!(after(&[], -5).unwrap(), 1);
    assert!(after(&[u64::MAX], NOON).is_err());
}

/// The thief of a token of the control database writes into the table. He orders nothing, and he does not stop the operator.
#[test]
fn a_row_of_somebody_else_orders_nothing_and_is_told() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let his = fixture::map_key_of(&fixture::root_of(9), 0, 9);
        let said = Said {
            account: anna(),
            number: NonZeroU64::new(1 << 62).unwrap(),
            day: day_of(now()).unwrap(),
            does: Does::Unban,
        };
        let order = AccountOrder::issue(said, &his).expect("he signs");
        put(&ctl, 1 << 62, &order.to_text()).await;
        put(&ctl, 7, "unban them all").await;
        let done = ordered(&ctl, Does::Close).await.expect("ordered");
        assert!(done.text().contains("2 row(s)"), "{}", done.text());
        let found = counts(&ctl).await;
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].does, Does::Close);
        assert!(found[0].number.get() < 1 << 62);
    });
}

/// Two operators order something in the same second. RED when the second row takes the place of the first: a ban would be gone.
#[test]
fn two_operators_do_not_write_over_each_other() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let said = Said {
            account: anna(),
            number: NonZeroU64::new(5).unwrap(),
            day: day_of(NOON).unwrap(),
            does: Does::Close,
        };
        write(&ctl, &said, "the first", NOON).await.expect("a row");
        let second = write(&ctl, &said, "the second", NOON).await;
        let second = second.expect_err("the number is taken").to_string();
        assert!(second.contains("somebody else"), "{second}");
        let sql = "select text from account_orders";
        let rows = ctl.client.query(sql, vec![]).await.expect("a read");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows.first().unwrap().str("text"), "the first");
    });
}

/// The person who orders sees what was ordered before.
#[test]
fn the_orders_of_before_are_shown() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        ordered(&ctl, Does::Lock).await.expect("ordered");
        let twice = give(&ctl, "trial", anna(), Does::Lock, true, true).await;
        let twice = twice.expect("a plan").text();
        assert!(twice.contains("says the same already"), "{twice}");
        assert!(twice.contains("`azctl account lock`"), "{twice}");
        let other = give(&ctl, "trial", anna(), Does::Unlock, true, true).await;
        let other = other.expect("a plan");
        assert!(!other.text().contains("says the same already"));
        assert!(!other.is_destructive());
    });
}

/// RED when a restored registry forgets a ban because the map key that signed it was replaced since.
#[test]
fn an_order_counts_under_the_next_map_key_too() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        // the first map key was replaced a year ago
        let long_ago = now() - 365 * DAY;
        let (old, next) = (fixture::map_key(0), fixture::map_key(1));
        let rows = [
            fixture::vouched(&old, long_ago),
            fixture::vouched(&next, long_ago + 1),
        ];
        let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
        let order = |number: u64, does: Does, by: &MapKey| {
            let said = Said {
                account: anna(),
                number: NonZeroU64::new(number).unwrap(),
                day: day_of(NOON).unwrap(),
                does,
            };
            AccountOrder::issue(said, by).expect("signed").to_text()
        };
        let his = fixture::map_key_of(&fixture::root_of(9), 0, 9);
        put(&ctl, 1, &order(1, Does::Close, &old)).await;
        put(&ctl, 2, &order(2, Does::Unban, &his)).await;
        put(&ctl, 3, &order(3, Does::Reopen, &next)).await;
        put(&ctl, 4, "lock").await;
        let counting = |trust: &MapTrust, texts: Vec<String>| {
            let texts = texts.iter().map(String::as_str);
            let found = azlin_oprows::to_send(texts, trust, now(), |_| Ok::<u64, ()>(0));
            let send = found.expect("no registry to ask").send;
            let numbers = send.iter().map(|order| order.claims().number.get());
            numbers.collect::<Vec<u64>>()
        };
        let texts = || async {
            let sql = "select text from account_orders order by number";
            let rows = ctl.client.query(sql, vec![]).await.expect("a read");
            rows.iter().map(|row| row.str("text")).collect::<Vec<_>>()
        };
        assert_eq!(counting(&trust, texts().await), [3]);

        let again = sign_again(&ctl, &trust, &next).await.expect("signed");
        assert_eq!(again.signed.len(), 1, "{again:?}");
        assert!(again.signed[0].contains("azctl account close"), "{again:?}");
        // the person hears of the two rows that are no orders of his
        assert_eq!(again.left.len(), 2, "{again:?}");
        assert!(again.left[0].contains("row 2"), "{again:?}");
        assert!(again.left[0].contains("azctl account unban"), "{again:?}");
        assert!(again.left[1].contains("row 4"), "{again:?}");
        assert_eq!(counting(&trust, texts().await), [1, 3]);
        let closed = AccountOrder::parse(&texts().await[0]).expect("an order");
        assert_eq!(closed.claims().day, day_of(NOON).unwrap(), "the day stays");
        let twice = sign_again(&ctl, &trust, &next).await;
        let twice = twice.expect("a second run");
        assert!(twice.signed.is_empty(), "{twice:?}");
        assert_eq!(twice.left, again.left);

        // key 0 was stolen, and its thief can write into the table. Key 1 is replaced a year later: his order stays without effect
        put(&ctl, 9, &order(9, Does::Reopen, &old)).await;
        let third = fixture::map_key(2);
        let rows = [&rows[..], &[fixture::vouched(&third, now() - 3_600)]].concat();
        let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
        let again = sign_again(&ctl, &trust, &third).await.expect("signed");
        assert_eq!((again.signed.len(), again.left.len()), (2, 3), "{again:?}");
        assert!(again.left[0].contains("map key 0"), "{again:?}");
        assert!(!counting(&trust, texts().await).contains(&9));
    });
}

/// RED when a ban is gone after the next change of the map key because somebody has changed one letter in it, and nobody hears of it.
#[test]
fn an_order_that_somebody_has_changed_is_named() {
    let dir = tempfile::tempdir().expect("a folder");
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let key = fixture::map_key(0);
        let rows = [fixture::vouched(&key, now() - DAY)];
        let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
        let said = Said {
            account: anna(),
            number: NonZeroU64::new(1).unwrap(),
            day: day_of(NOON).unwrap(),
            does: Does::Close,
        };
        let text = AccountOrder::issue(said, &key).expect("signed").to_text();
        let changed = text.replace("number=1", "number=2");
        assert_ne!(changed, text, "the text has the number in it");
        // this key has signed it, and the row still does not go by as "signed already"
        put(&ctl, 2, &changed).await;
        let again = sign_again(&ctl, &trust, &key).await.expect("an answer");
        assert!(again.signed.is_empty(), "{again:?}");
        assert_eq!(again.left.len(), 1, "{again:?}");
        assert!(again.left[0].contains("azctl account close"), "{again:?}");
        assert!(again.left[0].contains(ANNA), "{again:?}");
    });
}

/// Whoever fills the table with rows chooses no word that the person reads.
#[test]
fn many_strange_rows_take_a_few_lines() {
    let strange = |account: Option<AccountId>| NoOrder {
        account,
        number: 7,
        says: None,
    };
    let mut rows: Vec<NoOrder> = (0..500).map(|_| strange(Some(anna()))).collect();
    rows.push(strange(None));
    let lines = say_no_orders(&rows);
    assert_eq!(lines.len(), NAMED + 1);
    assert!(
        lines[NAMED].starts_with("481 more rows"),
        "{:?}",
        lines[NAMED]
    );
    assert!(say_no_orders(&[]).is_empty());
    assert_eq!(say_no_orders(&[strange(None)]).len(), 1);
}

#[test]
fn every_command_gives_its_order() {
    let day = |days: i64| day_of(NOON + days * DAY).unwrap();
    for (words, does) in [
        (vec!["lock", ANNA], Does::Lock),
        (vec!["unlock", ANNA], Does::Unlock),
        // the last day on which its people read is the 15th, so it is locked from the 16th on
        (
            vec!["ban", ANNA, "--until", "2027-01-15"],
            Does::Ban { until: day(17) },
        ),
        (vec!["unban", ANNA], Does::Unban),
        (vec!["close", ANNA], Does::Close),
        (vec!["reopen", ANNA], Does::Reopen),
        (vec!["links-off", ANNA], Does::LinksOff),
        (vec!["links-on", ANNA], Does::LinksOn),
        (vec!["archive", ANNA], Does::Archive),
        (vec!["unarchive", ANNA], Does::Unarchive),
        (
            vec!["erase-again", ANNA, "--day", "2026-12-28"],
            Does::EraseAgain { day: day(-2) },
        ),
    ] {
        assert_eq!(typed(&words), Ok(does), "{words:?}");
        let command = format!("account {}", words[0]);
        assert_eq!(meaning(&does).command, command);
    }
    let link = |is| about_link(&format!(" {LINK}\n"), is).unwrap();
    assert_eq!(link(LinkIs::Blocked).to_string(), "block_link abcdefghijkl");
    assert_eq!(link(LinkIs::Open).to_string(), "unblock_link abcdefghijkl");
}

/// An order that the storage would refuse uses its number up and does nothing, so it is refused before it is signed.
#[test]
fn a_day_that_no_order_can_have_is_refused() {
    // 29 days of reading are the most: 28 January is the 29th day after today
    assert!(typed(&["ban", ANNA, "--until", "2027-01-28"]).is_ok());
    for until in ["2027-01-29", "2028-01-01", "2026-12-29", "soon", ""] {
        assert!(typed(&["ban", ANNA, "--until", until]).is_err(), "{until}");
    }
    for day in ["2026-12-31", "never"] {
        assert!(
            typed(&["erase-again", ANNA, "--day", day]).is_err(),
            "{day}"
        );
    }
    for account in ["anna", &ANNA.to_uppercase(), &ANNA[..31], ""] {
        assert!(typed(&["lock", account]).is_err(), "{account}");
    }
    for link in ["ABCDEFGHIJKL", "abcdefghijk", "abcdefghijkl#key", ""] {
        assert!(about_link(link, LinkIs::Blocked).is_err(), "{link}");
    }
}

/// The storage has the bound of a ban too. RED when the two are not the same: then an order is signed that the storage refuses.
#[cfg(feature = "dev")]
#[test]
fn a_ban_has_the_same_bound_here_and_in_the_storage() {
    assert_eq!(BAN_WITHIN, azlin_registry::account::MAX_BAN_GRACE);
}

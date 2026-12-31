use super::*;
use crate::ctl::payments::{end_as_shown, ends, money_left};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;

const DAY: i64 = 86_400;

fn vars() -> [(&'static str, String); 1] {
    let master = MasterKey::new(0, [7; 32]);
    [(
        "AZLIN_SECRET_TRIAL_TOKEN_MASTER",
        master.entry().to_string(),
    )]
}

const ANNA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

fn month() -> MonthNumber {
    "0c".repeat(32).parse().unwrap()
}

/// Anna's account on a storage, with 40 days of 100 GB that she paid for, and the order of a month that she put there. The row and its
/// seal are written here by hand, as a payment service writes them.
async fn customer_with_an_account(ctl: &Ctl, now: i64) {
    ctl.apply_schema().await.unwrap();
    crate::ctl::faulty_db_tests::sign_rows(ctl).await;
    let today = now.div_euclid(DAY);
    let until = today + 40;
    let msg = rowsig::Msg::new("paid_accounts")
        .text(ANNA)
        .int(1)
        .opt_text(Some("100GB"))
        .opt_int(Some(until))
        .int(1)
        .opt_int(Some(today))
        .int(1)
        .text("")
        .text("")
        .int(0)
        .bytes();
    let mac = rowsig::row_mac(&ctl.token_master().unwrap(), &msg);
    let year: i64 = azlin_proto::time::ymd(now)[..4].parse().unwrap();
    let name = format!("azlin-period-v1:100GB:{year}:{}", month().as_str());
    let name = blake3::hash(name.as_bytes()).to_hex();
    for sql in [
        format!("insert into paid_accounts(account, rev, tier, period_until, version, last_issued, handed_over, seen, pending, gifts, mac) values('{ANNA}', 1, '100GB', {until}, 1, {today}, 1, '', '', 0, '{mac}')"),
        format!("insert into period_tokens(nonce_hash, tier, drive) values('{name}', '100GB', 'account:{ANNA}')"),
        format!("insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, provider, vat_country, tokens_issued) values('ck_2', '100GB', 'card', 1, 720, 'approved', {now}, {now}, 'EUR', 'stripe', 'DE', 1)"),
        format!("insert into payment_events(id, at, checkout_id, kind, amount_cents) values(9, {now}, 'ck_2', 'paid', 720)"),
    ] {
        ctl.client.execute(&sql, vec![]).await.unwrap();
    }
}

/// Anna sends the number of her order and the number of the month that her app put on her account. The operator sees what goes back,
/// and the refund takes the days off the account. RED when the money goes back and the account keeps the month.
#[test]
fn the_number_of_a_month_ends_the_order_on_the_account_that_has_it() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), |ctl| async move {
        let now = azinit::util::now();
        customer_with_an_account(&ctl, now).await;
        let months = [month()];
        let said = Said::of(false, &months);
        let d = doc(&ctl, said, " ck_2\n").await.expect("the case");
        assert_eq!(d.settled.back_hours, 720);
        let number = month();
        let command = format!("azctl payments refund 9 --month {}", number.as_str());
        assert_eq!(d.commands, [command]);
        let shown = text(&d);
        for part in [
            "card through stripe, which knows the name; country DE",
            "can go back EUR",
            "30 day(s) go off the account",
        ] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        // the operator needs no name of an account for it
        assert!(!shown.contains(ANNA), "{shown}");

        let e = ends(&ctl, "ck_2", true, said).await.unwrap();
        let e = e.expect("it ends");
        let plan = steps("ck_2", &e.at, &e.settled).join(" ");
        assert!(plan.contains("take 30 day(s) off the account"), "{plan}");
        end_as_shown(&ctl, "ck_2", &e, None, |due| due)
            .await
            .expect("as shown");
        let sql = "select period_until, version, handed_over from paid_accounts";
        let rows = ctl.client.query(sql, vec![]).await.unwrap();
        let r = rows.first().unwrap();
        assert_eq!(r.i64("period_until"), now.div_euclid(DAY) + 10);
        // `azctl pay deliver` brings the storage the new end
        assert!(r.i64("version") > r.i64("handed_over"));

        // run again, with the month or without it: the same sum, and no other day goes
        for said in [said, Said::Nothing] {
            let again = ends(&ctl, "ck_2", true, said).await.unwrap();
            let again = again.expect("ended before");
            assert_eq!(again.settled.due_cents, 720);
            let plan = steps("ck_2", &again.at, &again.settled).join(" ");
            assert!(plan.contains("already"), "{plan}");
        }
    });
}

/// Anna has no number. Everything that the order gave counts as used, unless the operator writes a sum himself. A refund of all of it asks
/// first where the months are, and a part of the money leaves the order running.
#[test]
fn without_a_number_the_months_count_as_used() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), |ctl| async move {
        customer_with_an_account(&ctl, azinit::util::now()).await;
        let d = doc(&ctl, Said::Nobody, "ck_2").await.expect("the case");
        assert_eq!((d.settled.due_cents, d.commands.len()), (0, 0));
        // looking changed nothing
        assert_eq!(d.order.status, "approved");

        let part = ends(&ctl, "ck_2", false, Said::Nothing).await.unwrap();
        assert!(part.is_none());
        let unsaid = ends(&ctl, "ck_2", true, Said::Nothing).await;
        let unsaid = unsaid.err().expect("where?");
        assert!(unsaid.to_string().contains("--no-month"), "{unsaid}");
        let e = ends(&ctl, "ck_2", true, Said::Nobody).await.unwrap();
        let e = e.expect("it ends");
        assert!(e.more_than_due(Some(1), "EUR").is_some());
        assert!(steps("ck_2", &e.at, &e.settled)
            .join(" ")
            .contains("count as used"));
    });
}

/// While the operator reads what goes back, another month is handed out, or the bank takes the money back. The order ends, and no money
/// is sent for a sum that is not true any more. RED when the operator sends the old sum.
#[test]
fn a_sum_that_changed_while_the_operator_read_is_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), |ctl| async move {
        let now = azinit::util::now();
        customer_with_an_account(&ctl, now).await;
        let months = [month()];
        let said = Said::Months(&months);
        let e = ends(&ctl, "ck_2", true, said).await.unwrap();
        let e = e.expect("it ends");
        assert_eq!(e.settled.due_cents, 720);
        let sql = "update checkouts set tokens_issued = 2, months = 2";
        ctl.client.execute(sql, vec![]).await.unwrap();
        let other = end_as_shown(&ctl, "ck_2", &e, None, |due| due).await;
        let other = other.expect_err("another sum");
        assert!(
            other.to_string().contains("no money was asked for"),
            "{other}"
        );

        // it is on the list until the money is back, and run again it is the new sum without a number of a month
        let open = open_doc(&ctl).await.unwrap();
        let due = open.open[0].agreed_cents;
        assert!(open_text(&open).contains("ck_2") && due < 720, "{due}");
        let again = ends(&ctl, "ck_2", true, Said::Nothing).await.unwrap();
        let again = again.expect("ended before");
        assert_eq!(again.settled.due_cents, due);
        assert!(again.more_than_due(Some(due), "EUR").is_none());
        assert!(again.more_than_due(Some(due + 1), "EUR").is_some());
        end_as_shown(&ctl, "ck_2", &again, None, |due| due)
            .await
            .expect("as shown");

        assert_eq!(money_left(&ctl, "ck_2").await.unwrap(), 720);
        let sql = format!("insert into payment_events(id, at, checkout_id, kind, amount_cents) values(8, {now}, 'ck_2', 'chargeback', 720)");
        ctl.client.execute(&sql, vec![]).await.unwrap();
        for asked in [None, Some(100)] {
            let moved = end_as_shown(&ctl, "ck_2", &again, asked, |due| due).await;
            let moved = moved.expect_err("the money went back");
            assert!(
                moved.to_string().contains("no money was asked for"),
                "{moved}"
            );
        }
        assert_eq!(money_left(&ctl, "ck_2").await.unwrap(), 0);
    });
}

/// The number of a month that is on no account ends nothing.
#[test]
fn a_made_up_number_of_a_month_ends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), |ctl| async move {
        customer_with_an_account(&ctl, azinit::util::now()).await;
        let made_up = ["0d".repeat(32).parse::<MonthNumber>().unwrap()];
        let refused = ends(&ctl, "ck_2", true, Said::Months(&made_up)).await;
        let refused = refused.err().expect("no such month");
        assert_eq!(out::kind_of(&refused), out::NOT_FOUND, "{refused}");
        let sql = "select status from checkouts";
        let rows = ctl.client.query(sql, vec![]).await.unwrap();
        assert_eq!(rows.first().unwrap().str("status"), "approved");
    });
}

#[test]
fn the_two_options_say_where_the_months_are() {
    let months = [month()];
    assert_eq!(Said::of(false, &[]), Said::Nothing);
    assert_eq!(Said::of(true, &[]), Said::Nobody);
    assert_eq!(Said::of(false, &months), Said::Months(&months));
    assert_eq!(Said::Nobody.options(), " --no-month");
    let two = [month(), month()];
    let number = month();
    let number = number.as_str();
    assert_eq!(
        Said::Months(&two).options(),
        format!(" --month {number} --month {number}")
    );
}

#[test]
fn who_paid_without_a_name_is_said_to_be_unknown() {
    assert!(payer("cash", Some("cash"), None, None).contains("nobody here knows"));
    assert!(payer("voucher", None, None, None).contains("nobody here knows"));
    let card = payer("card", Some("stripe"), Some("DE"), Some("DE123"));
    assert!(card.contains("stripe") && card.contains("DE123"), "{card}");
}

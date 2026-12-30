use super::*;
use crate::ctl::payments::{end_as_shown, ends, money_left};
use azlin_proto::keys::BoxKey;
use azlin_proto::master::MasterKey;

const DAY: i64 = 86_400;
const KEY: &str = "tXH0n1K7xQ0m7n4l8t0q2m3v4b5c6d7e8f9g0h1i2j4=";

fn vars() -> [(&'static str, String); 1] {
    let master = MasterKey::new(0, [7; 32]);
    [(
        "AZLIN_SECRET_TRIAL_TOKEN_MASTER",
        master.entry().to_string(),
    )]
}

/// A drive of the block b1 whose key the keychain holds, made ten days ago, something in it since its second hour, its
/// account key registered by a device, and an order of a month that came with it.
async fn customer(ctl: &Ctl, now: i64) {
    ctl.apply_schema().await.unwrap();
    let master = ctl.token_master().unwrap();
    let block = BoxKey::generate();
    super::super::keychain::set(
        &super::super::config::secret_name(&ctl.env, "block/b1/box-secret"),
        &block.to_b64(),
    )
    .unwrap();
    let day = |t: i64| azlin_proto::time::day_start(t);
    let mut sql = vec![
        format!("insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', '{}', 2, 1, 'local', 1)", block.public_b64()),
        format!("insert into buckets(name, block_id, quota_bytes, created_at) values('b-a', 1, 100, {now})"),
        format!("insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_a', 'b-a', 1, '100GB', 100, 'active', {}, {})", day(now) + 58 * DAY, day(now) - 10 * DAY),
        "insert into drive_time(drive) values('d_a')".to_string(),
        format!("insert into drive_tokens(family, drive, member, current_hash, created_at) values('f_a', 'd_a', 'pickup-1', 'x', {now})"),
        format!("insert into device_keys(id, drive, family, pubkey, created_at, mac) values('dk_1', 'd_a', 'f_a', '{KEY}', {now}, '{}')", key_mac(&master, "d_a")),
        format!("insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, provider, vat_country, tokens_issued) values('ck_1', '100GB', 'card', 1, 720, 'approved', {0}, {0}, 'EUR', 'stripe', 'DE', 1)", day(now) - 10 * DAY),
        format!("insert into payment_events(id, at, checkout_id, kind, amount_cents) values(7, {}, 'ck_1', 'paid', 720)", day(now) - 10 * DAY),
    ];
    for d in 0..=10 {
        let at = day(now) - (10 - d) * DAY;
        sql.push(format!(
            "insert into bucket_fill(block_id, bucket, at, sealed) values(1, '', {at}, '')"
        ));
        let sealed = azlin_proto::keys::seal_to_b64(&block.public_b64(), b"5000").unwrap();
        let first = if d == 0 { at + 3_600 } else { at };
        sql.push(format!("insert into bucket_fill(block_id, bucket, at, sealed) values(1, 'b-a', {first}, '{sealed}')"));
    }
    // a node whose clock runs ahead by days: its look says nothing about today
    let ahead = day(now) + 9 * DAY;
    sql.push(format!("insert into bucket_fill(block_id, bucket, at, sealed, received_at) values(1, '', {ahead}, '', {now})"));
    sql.push(format!("insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {ahead}, 1, 1, 1, {now})"));
    for s in sql {
        ctl.client.execute(&s, vec![]).await.unwrap();
    }
    crate::ctl::faulty_db_tests::sign_rows(ctl).await;
}

fn key_mac(master: &MasterKey, drive: &str) -> String {
    rowsig::row_mac(
        master,
        &azlin_token::archive::device_key_msg("dk_1", drive, "f_a", KEY),
    )
}

/// The key a customer sends finds his drive, with its hours and bytes; the number of his order the rest; and the command
/// that is named ends the order on that drive.
#[test]
fn the_account_key_and_the_order_show_the_case() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), |ctl| async move {
        let now = azinit::util::now();
        customer(&ctl, now).await;
        let typed = format!(" {KEY}\n");
        let d = doc(&ctl, Said::of(Some(&typed), &[]), Some("ck_1"))
            .await
            .expect("the case");
        let drive = d.account.clone().expect("a drive");
        assert_eq!((drive.drive.as_str(), drive.hours_unknown), ("d_a", 0));
        let hours = (now - azlin_proto::time::day_start(now)).div_euclid(3_600) + 1 + 239;
        assert!(
            (i64::from(drive.hours_stored) - hours).abs() <= 1,
            "{drive:?}"
        );
        assert_eq!(drive.days.len(), 11);
        assert_eq!(drive.days[0].bytes.get(), 5_000);
        assert!(drive.first_upload.is_some() && drive.end.is_none());
        let settled = d.settled.clone().expect("what it comes to");
        assert_eq!(
            settled.back_hours, 720,
            "its month lies behind the free one"
        );
        assert_eq!(settled.due_cents, 720 - settled.used_hours);
        assert_eq!(
            d.commands,
            [format!("azctl payments refund 7 --account {KEY}")]
        );
        let said = text(&d);
        for part in [
            "card through stripe, which knows the name; country DE",
            "4.9 KiB",
            "ck_1",
            "can go back EUR",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        // looking changed nothing
        let status = ctl
            .client
            .query("select status from checkouts", vec![])
            .await
            .unwrap();
        assert_eq!(status.first().unwrap().str("status"), "approved");
        // without the order only the account
        assert!(doc(&ctl, Said::Key(KEY), None)
            .await
            .unwrap()
            .order
            .is_none());

        // a refund of all of it says where the months end, a part leaves the order running
        assert!(ends(&ctl, "ck_1", false, Said::Nothing)
            .await
            .unwrap()
            .is_none());
        let unsaid = ends(&ctl, "ck_1", true, Said::Nothing)
            .await
            .err()
            .expect("where?");
        assert!(unsaid.to_string().contains("--account"), "{unsaid}");
        let e = ends(&ctl, "ck_1", true, Said::Key(KEY))
            .await
            .unwrap()
            .expect("it ends");
        let said = steps("ck_1", &e.at, &e.settled).join(" ");
        assert!(
            said.contains("drive d_a") && said.contains("read-only from now on"),
            "{said}"
        );
        // while the operator reads that, another month of it is handed out: no money for a plan that is not true any more
        ctl.client
            .execute("update checkouts set tokens_issued = 2, months = 2", vec![])
            .await
            .unwrap();
        let other = end_as_shown(&ctl, "ck_1", &e, None, |due| due)
            .await
            .expect_err("another sum");
        assert!(
            other.to_string().contains("no money was asked for"),
            "{other}"
        );
        let after = doc(&ctl, Said::Key(KEY), Some("ck_1")).await.unwrap();
        assert_eq!(after.account.clone().unwrap().status, "read_only");
        let due = after.settled.unwrap().due_cents;
        assert!(due < e.settled.due_cents, "{due}");
        // it is on the list until the money is back, and run again it needs no account and is the same sum
        let open = open_doc(&ctl).await.unwrap();
        assert!(open_text(&open).contains("ck_1") && open.open[0].agreed_cents == due);
        let again = ends(&ctl, "ck_1", true, Said::Nothing)
            .await
            .unwrap()
            .expect("ended before");
        assert_eq!(again.settled.due_cents, due);
        end_as_shown(&ctl, "ck_1", &again, None, |due| due)
            .await
            .expect("as shown");
        // the bank takes the money back while the operator reads the plan: it is not sent a second time, not by hand either
        let left = money_left(&ctl, "ck_1").await.unwrap();
        assert_eq!(left, 720);
        ctl.client
            .execute(
                &format!("insert into payment_events(id, at, checkout_id, kind, amount_cents) values(8, {now}, 'ck_1', 'chargeback', 720)"),
                vec![],
            )
            .await
            .unwrap();
        for asked in [None, Some(100)] {
            let moved = end_as_shown(&ctl, "ck_1", &again, asked, |due| due)
                .await
                .expect_err("the money went back");
            assert!(
                moved.to_string().contains("no money was asked for"),
                "{moved}"
            );
        }
        assert_eq!(money_left(&ctl, "ck_1").await.unwrap(), 0);
        assert!(again.more_than_due(Some(due), "EUR").is_none());
        assert!(again.more_than_due(Some(due + 1), "EUR").is_some());
    });
}

/// A key finds nothing once its device was removed, and a row that nobody of ours wrote is no key. A member of a drive that
/// somebody else bought gives nobody's time away, and the id of a drive is no key.
#[test]
fn a_key_of_a_removed_device_or_a_made_up_row_finds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), |ctl| async move {
        customer(&ctl, azinit::util::now()).await;
        assert_eq!(find(&ctl, KEY).await.unwrap(), "d_a");
        assert!(find(&ctl, "d_a").await.is_err());
        let member = "update drive_tokens set member = 'phone'";
        ctl.client.execute(member, vec![]).await.unwrap();
        let theirs = find(&ctl, KEY).await.expect_err("a member's");
        assert!(
            theirs.to_string().contains("somebody else bought"),
            "{theirs}"
        );
        let owner = "update drive_tokens set member = 'owner'";
        ctl.client.execute(owner, vec![]).await.unwrap();
        assert!(find(&ctl, "somebody").await.is_err());
        ctl.client
            .execute("update drive_tokens set revoked_at = 1", vec![])
            .await
            .unwrap();
        let gone = find(&ctl, KEY).await.expect_err("removed");
        assert!(gone.to_string().contains("removed"), "{gone}");
        ctl.client
            .execute("update drive_tokens set revoked_at = null", vec![])
            .await
            .unwrap();
        ctl.client
            .execute("update device_keys set mac = 'somebody'", vec![])
            .await
            .unwrap();
        let forged = find(&ctl, KEY).await.expect_err("not ours");
        assert!(
            forged.to_string().contains("not one our server wrote"),
            "{forged}"
        );
    });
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
        format!("insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, provider, vat_country, tokens_only, tokens_issued) values('ck_2', '100GB', 'card', 1, 720, 'approved', {now}, {now}, 'EUR', 'stripe', 'DE', 1, 1)"),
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
        let said = Said::of(None, &months);
        let d = doc(&ctl, said, Some("ck_2")).await.expect("the case");
        assert!(d.account.is_none(), "{:?}", d.account);
        assert_eq!(d.settled.clone().expect("a sum").back_hours, 720);
        let number = month();
        let command = format!("azctl payments refund 9 --month {}", number.as_str());
        assert_eq!(d.commands, [command]);
        let shown = text(&d);
        assert!(shown.contains("30 day(s) go off the account"), "{shown}");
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

/// The number of a month that is on no account ends nothing, and an account key is no number.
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
    assert!(KEY.parse::<MonthNumber>().is_err());
}

#[test]
fn the_two_options_say_where_the_months_are() {
    let months = [month()];
    assert_eq!(Said::of(None, &[]), Said::Nothing);
    assert_eq!(Said::of(Some(" none "), &[]), Said::Nobody);
    assert_eq!(Said::of(Some(KEY), &[]), Said::Key(KEY));
    assert_eq!(Said::of(None, &months), Said::Months(&months));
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

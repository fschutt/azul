//! What an account gets for a token and a voucher, on a real SQLite with the schema files.

use azlin_proto::units::UnixSecs;
use azlin_regbase::RegionId;
use serde_json::json;

use super::*;
use crate::drives::pending_tests::{body_of, T};
use crate::guards_sqlite_tests::period_token;
use crate::money_seal::{reseal, voucher_msg};
use crate::sqlite_db::{master_of_these_tests, sqlite_service, Sqlite};
use crate::tests::ready;

const DAY: i64 = 86_400;
const ANNA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const BERT: &str = "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b";

fn now() -> UnixSecs<WorkerClock> {
    UnixSecs::new(T)
}

fn plans() -> Plans {
    Plans {
        regions: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
    }
}

/// The day of the test, as the number of days since 1970.
fn this_day() -> i64 {
    T.div_euclid(DAY)
}

/// The answer as `(status, days from today that are paid for, plan)`, or the word of the refusal.
fn read_answer(answer: ApiResult) -> Result<(i64, String), String> {
    let r = answer.unwrap_or_else(|refused| refused);
    let body = body_of(&r);
    if r.status != 200 {
        return Err(body["error"].as_str().unwrap_or("no word").to_string());
    }
    let answer: RedeemAnswer = serde_json::from_value(body).unwrap();
    Ok((
        answer.period_until.unix().div_euclid(DAY) - this_day(),
        answer.tier.unwrap_or_default(),
    ))
}

fn show(svc: &Service<Sqlite>, account: &str, token: &Value) -> Result<(i64, String), String> {
    let mut body = token.clone();
    body["account"] = json!(account);
    read_answer(ready(redeem(svc, &plans(), &body, now())))
}

fn show_and_change(
    svc: &Service<Sqlite>,
    account: &str,
    token: &Value,
) -> Result<(i64, String), String> {
    let mut body = token.clone();
    body["change_tier"] = json!(true);
    show(svc, account, &body)
}

/// A voucher of `months` months of `tier`, as the operator makes one. Its code.
fn new_voucher(db: &Sqlite, tier: &str, months: i64) -> String {
    let code = voucher_code::generate();
    let hash = voucher_code::hash(&voucher_code::normalize(&code).expect("a code"));
    let mac = money_seal::seal(
        &master_of_these_tests(),
        &voucher_msg(&hash, Some(tier), Some(months), Some(0)),
    );
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel, mac) values('{hash}', '{tier}', {months}, 0, 'site', '{mac}')"
    ));
    code
}

fn type_in(svc: &Service<Sqlite>, account: &str, code: &str) -> Result<(i64, String), String> {
    let body = json!({"account": account, "code": code});
    read_answer(ready(voucher(svc, &plans(), &body, now())))
}

fn versions_owed(svc: &Service<Sqlite>) -> Vec<(String, u64)> {
    let drafts = ready(owed(svc, &plans(), None, 100, now()))
        .expect("the list")
        .drafts;
    drafts
        .iter()
        .map(|draft| (draft.account.to_string(), draft.version))
        .collect()
}

#[test]
fn a_token_gives_an_account_its_month_once() {
    let (svc, db) = sqlite_service();
    let token = period_token(&db);

    // the rest of today and 30 days
    assert_eq!(show(&svc, ANNA, &token), Ok((31, "100GB".into())));
    // the answer was lost, the app asks again
    assert_eq!(show(&svc, ANNA, &token), Ok((31, "100GB".into())));
    assert_eq!(show(&svc, BERT, &token), Err("token_used".into()));

    assert_eq!(db.count("from paid_accounts"), 1);
    assert_eq!(db.count("from period_tokens"), 1);
    // the next month begins where the first one ends
    let second = period_token(&db);
    assert_eq!(show(&svc, ANNA, &second), Ok((61, "100GB".into())));
}

#[test]
fn nothing_of_a_person_or_a_payment_stands_beside_the_account() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    let columns = db.column("select name from pragma_table_info('paid_accounts')");
    let columns: Vec<String> = columns.into_iter().flatten().collect();
    assert!(columns.contains(&"account".to_string()));
    for word in [
        "checkout", "payer", "email", "country", "amount", "provider",
    ] {
        assert!(
            columns.iter().all(|column| !column.contains(word)),
            "paid_accounts has a column {word}"
        );
    }
    // the day is as fine as it gets: no row says at which second it was redeemed
    let last = db.column("select last_issued from paid_accounts");
    assert_eq!(last[0], Some(this_day().to_string()));
}

#[test]
fn a_month_of_a_small_plan_is_worth_three_days_of_a_big_one() {
    let (svc, db) = sqlite_service();
    let code = new_voucher(&db, "1TB", 1);
    assert_eq!(type_in(&svc, ANNA, &code), Ok((31, "1TB".into())));

    // without the word that the plan changes, the account keeps its plan
    let token = period_token(&db);
    assert_eq!(show(&svc, ANNA, &token), Ok((34, "1TB".into())));

    // with it, the 34 days are 340 days of a tenth of the size
    let token = period_token(&db);
    assert_eq!(
        show_and_change(&svc, ANNA, &token),
        Ok((370, "100GB".into()))
    );
}

#[test]
fn a_big_plan_for_a_month_does_not_make_a_year_of_a_small_one_big() {
    let (svc, db) = sqlite_service();
    let year = new_voucher(&db, "100GB", 12);
    assert_eq!(type_in(&svc, ANNA, &year), Ok((361, "100GB".into())));

    let before = AccountState {
        tier: Some(TierId::new("100GB").unwrap()),
        period_until: Some(Day::new(u32::try_from(this_day()).unwrap() + 361)),
        version: 1,
        last_issued: Some(Day::new(u32::try_from(this_day()).unwrap())),
        ..AccountState::new()
    };
    let big = TierId::new("1TB").unwrap();
    let day = Day::new(u32::try_from(this_day()).unwrap());
    let gift = ready(gift(&svc, Some(&before), &big, 30, true, day, now())).unwrap();
    assert_eq!(gift.tier, big);
    assert_eq!(gift.days, Days::new(30));
    // 361 days of 100 GB are 36 days of 1 TB
    assert_eq!(gift.rest, Rest::Worth(Days::new(36)));
}

#[test]
fn a_voucher_is_for_one_account() {
    let (svc, db) = sqlite_service();
    let code = new_voucher(&db, "500GB", 2);
    assert_eq!(type_in(&svc, ANNA, &code), Ok((61, "500GB".into())));
    assert_eq!(type_in(&svc, ANNA, &code), Ok((61, "500GB".into())));
    assert_eq!(type_in(&svc, BERT, &code), Err("voucher_invalid".into()));

    // whoever can write one of the two databases makes it unspent there: the other one knows it
    db.exec("update vouchers set redeemed = 0");
    assert_eq!(type_in(&svc, BERT, &code), Err("voucher_invalid".into()));
}

#[test]
fn a_database_that_fails_in_the_middle_keeps_the_token() {
    let (svc, db) = sqlite_service();
    let token = period_token(&db);
    db.fail_once("insert into period_tokens");
    assert!(show(&svc, ANNA, &token).is_err());
    assert_eq!(db.count("from paid_accounts"), 0, "no month without a note");
    assert_eq!(show(&svc, ANNA, &token), Ok((31, "100GB".into())));
}

#[test]
fn an_answer_that_is_lost_does_not_cost_a_second_token() {
    let (svc, db) = sqlite_service();
    let token = period_token(&db);
    db.lose_answer_once("insert into period_tokens");
    // the month is in the database, and the server finds its own note there
    assert_eq!(show(&svc, ANNA, &token), Ok((31, "100GB".into())));
    assert_eq!(db.count("from period_tokens"), 1);
}

/// Somebody has the database of the accounts, and not the seal key of the server.
#[test]
fn a_row_that_this_server_did_not_write_gives_no_storage() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    svc.cfg.lock().unwrap().unsealed_rows_count = false;
    let good = db.column("select mac from paid_accounts");

    for change in [
        "tier = '5TB'",
        "period_until = period_until + 3000",
        "version = 9",
        "seen = ''",
        "account = '0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b'",
        "mac = ''",
    ] {
        db.exec("create table kept as select * from paid_accounts");
        db.exec(&format!("update paid_accounts set {change}"));
        let list = ready(owed(&svc, &plans(), None, 100, now()));
        assert_eq!(list.expect_err(change).status, 500, "{change}");
        db.exec("delete from paid_accounts");
        db.exec("insert into paid_accounts select * from kept");
        db.exec("drop table kept");
    }
    assert_eq!(db.column("select mac from paid_accounts"), good);
    assert_eq!(versions_owed(&svc), [(ANNA.to_string(), 1)]);
}

/// The same person puts back what was there before he redeemed his token, to redeem it again.
#[test]
fn a_database_put_back_does_not_give_a_token_a_second_month() {
    let (svc, db) = sqlite_service();
    let token = period_token(&db);
    show(&svc, ANNA, &token).unwrap();
    db.exec("delete from period_tokens");
    db.exec("delete from paid_accounts");
    assert_eq!(show(&svc, ANNA, &token), Err("token_used".into()));
    assert_eq!(db.count("from paid_accounts"), 0);
}

#[test]
fn what_the_storage_has_is_not_brought_again() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    show(&svc, BERT, &period_token(&db)).unwrap();
    let both = [(ANNA.to_string(), 1), (BERT.to_string(), 1)];
    assert_eq!(versions_owed(&svc), both);
    // nobody brought them: the next list has the same content
    let first = ready(owed(&svc, &plans(), None, 100, now())).unwrap();
    assert_eq!(
        ready(owed(&svc, &plans(), None, 100, now())).unwrap(),
        first
    );

    let anna: AccountId = ANNA.parse().unwrap();
    let has = |version| ready(delivered(&svc, &plans(), &anna, version, now()));
    has(Delivered::Has { version: 1 }).expect("noted");
    assert_eq!(versions_owed(&svc), [(BERT.to_string(), 1)]);

    // another month is another version
    show(&svc, ANNA, &period_token(&db)).unwrap();
    assert_eq!(versions_owed(&svc)[0], (ANNA.to_string(), 2));
    // a word about the old one changes nothing
    has(Delivered::Has { version: 1 }).expect("noted");
    assert_eq!(versions_owed(&svc)[0], (ANNA.to_string(), 2));
    // and one about a version that nobody made is refused
    let never = has(Delivered::Has { version: 3 });
    assert_eq!(never.expect_err("a version of its own").status, 409);
}

/// RED when an entitlement for a deleted account is brought every minute for ever, or when it is dropped and nobody hears that
/// somebody pays for nothing.
#[test]
fn what_no_account_will_ever_have_is_told_once() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    let anna: AccountId = ANNA.parse().unwrap();
    let never = |version| {
        let why = WhyNever::Erased;
        let never = Delivered::Never { version, why };
        ready(delivered(&svc, &plans(), &anna, never, now()))
    };
    let told = || db.count("from node_events where kind = 'token_tick'");
    never(1).expect("noted");
    assert!(versions_owed(&svc).is_empty());
    assert_eq!(told(), 1);
    // the answer of the function got lost, and azctl says it again
    never(1).expect("noted");
    assert_eq!(told(), 1);
    // a version that nobody made is no news
    assert_eq!(never(9).expect_err("a version of its own").status, 409);
    assert_eq!(told(), 1);
    // the next month is paid for as well
    show(&svc, ANNA, &period_token(&db)).unwrap();
    assert_eq!(versions_owed(&svc), [(ANNA.to_string(), 2)]);
    never(2).expect("noted");
    assert_eq!(told(), 2);
    // the server was wrong, and the operator has all of them signed again
    ready(again(&svc, &plans(), None, 10, now())).expect("it answers");
    assert_eq!(versions_owed(&svc), [(ANNA.to_string(), 3)]);
}

/// RED when a single server can say a number behind which no version comes. Anna could never get a plan again.
#[test]
fn a_server_cannot_use_up_the_numbers_of_an_account() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    let anna: AccountId = ANNA.parse().unwrap();
    let says = |newest| {
        let newest = Delivered::HasAnother { newest };
        ready(delivered(&svc, &plans(), &anna, newest, now()))
    };
    for newest in [u64::MAX, u64::MAX - 1, LOST_MOST + 2] {
        assert_eq!(says(newest).expect_err("too high").status, 409);
    }
    assert_eq!(versions_owed(&svc), [(ANNA.to_string(), 1)]);
    says(LOST_MOST + 1).expect("an old backup");
    assert_eq!(versions_owed(&svc), [(ANNA.to_string(), LOST_MOST + 2)]);
}

/// The database of the payments came back from a backup of last week. The storage has a higher version than it.
#[test]
fn after_an_old_backup_the_next_version_is_above_the_one_of_the_storage() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    let anna: AccountId = ANNA.parse().unwrap();
    let newest = Delivered::HasAnother { newest: 7 };
    ready(delivered(&svc, &plans(), &anna, newest, now())).expect("noted");
    assert_eq!(versions_owed(&svc), [(ANNA.to_string(), 8)]);
}

#[test]
fn a_request_without_an_account_is_refused_before_the_token_is_spent() {
    let (svc, db) = sqlite_service();
    let token = period_token(&db);
    for name in ["", "anna", "0A0A0A0A0A0A0A0A0A0A0A0A0A0A0A0A"] {
        assert_eq!(show(&svc, name, &token), Err("bad_request".into()));
    }
    assert_eq!(db.count("from spent_tokens"), 0);
    let nobody = read_answer(ready(look(&svc, &json!({"account": ANNA}), now())));
    assert_eq!(nobody, Err("no_such_account".into()));
}

#[test]
fn a_new_seal_key_seals_the_accounts_again() {
    let (svc, db) = sqlite_service();
    show(&svc, ANNA, &period_token(&db)).unwrap();
    let next = azlin_proto::master::MasterKey::new(1, [8; 32]);
    let held = [master_of_these_tests()];
    ready(reseal(&svc.db, &svc.db, &held, &next)).expect("it answers");
    let mac = db.column("select mac from paid_accounts")[0].clone();
    assert!(mac.unwrap().starts_with("g1:"));
}

/// Anna's app brings the entitlement itself, in the second in which she paid.
#[test]
fn whoever_paid_gets_the_entitlement_at_once() {
    let (svc, db) = sqlite_service();
    let account: AccountId = ANNA.parse().unwrap();
    let mine = || ready(owed_to(&svc, &plans(), &account, now())).unwrap();
    assert_eq!(mine(), None, "nobody paid yet");
    show(&svc, ANNA, &period_token(&db)).unwrap();
    let first = mine().expect("an entitlement");
    assert_eq!(first.version, 1);
    assert_eq!(mine(), Some(first.clone()), "asked again, the same one");
    let all = ready(owed(&svc, &plans(), None, 10, now())).unwrap().drafts;
    assert_eq!(all, [first], "and the timer brings the same one");
    let has = Delivered::Has { version: 1 };
    ready(delivered(&svc, &plans(), &account, has, now())).unwrap();
    assert_eq!(mine(), None, "the storage has it");
}

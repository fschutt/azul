//! Ending an order on a real SQLite, its months handed out and redeemed through the server's own routes. The question of
//! every test: does somebody who buys, uses and asks for his money back get an hour he did not pay for, or lose a file?

use std::sync::{Arc, Mutex};

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use azlin_proto::fill::{look, Fill, Seen};
use azlin_proto::rowsig::FamilyRow;
use serde_json::{json, Value};

use super::*;
use crate::blind::{client_blind, client_finalize, Issuer};
use crate::payments::{restore_reversal, Dated, Fx, Restored};
use crate::providers::{Mode, Providers, Secrets};
use crate::sqlite_db::Sqlite;
use crate::tests::{post, ready};
use crate::Request;

/// 2026-10-06, a day's start: the day of the orders.
const T: i64 = 1_791_244_800;
const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;
const MONTH: i64 = 30 * DAY;
/// 7.20 for 720 hours: a cent an hour.
const PRICE: i64 = 720;

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

struct World {
    svc: Service<Sqlite>,
    db: Sqlite,
    pem: String,
}

fn world() -> World {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    let issuer = ISSUER.get_or_init(|| Issuer::generate_dev().expect("an issuer key"));
    let pem = issuer.public_pem().expect("a pem");
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().year = 2026;
    let held = Issuer::from_pem(&issuer.to_pem().expect("a pem")).expect("the key again");
    let big = Issuer::from_pem(&issuer.to_pem().expect("a pem")).expect("the key again");
    {
        let mut state = svc.state.lock().unwrap();
        state.issuer_keys.insert("100GB/2026".into(), held);
        state.issuer_keys.insert("1TB/2026".into(), big);
    }
    db.exec(&format!(
        "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', '{}', 2, 1, 'local', 1)",
        azlin_proto::keys::BoxKey::generate().public_b64()
    ));
    db.sign_rows();
    World { svc, db, pem }
}

/// An order that was paid.
struct Bought {
    id: String,
    key: String,
    tier: &'static str,
}

impl World {
    /// The drive `name`, made on the day `made`, as the pool makes it: with its free month.
    fn drive(&self, name: &str, made: i64) {
        self.drive_until(name, made, pool::pool_period_until(made.div_euclid(DAY)));
    }

    fn drive_until(&self, name: &str, made: i64, until: i64) {
        use azlin_proto::control::{Bucket, ReadOnlyWhy};
        self.db.stmt(&rowsig::bucket_insert(
            &master(),
            &Bucket {
                name: name.replace('_', "-"),
                block_id: 1,
                quota_bytes: azlin_proto::units::ByteSize::gib(1),
                read_only: false,
                canary: false,
                created_at: made,
                deleted_at: None,
                retention_days: azlin_proto::units::Days::new(14),
                lockdown_until: None,
                ban_until: None,
                read_only_reason: ReadOnlyWhy::Unpaid,
            },
        ));
        self.db.exec(&format!(
            "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('{name}', '{}', 1, '100GB', {}, 'active', {until}, {made})",
            name.replace('_', "-"),
            1i64 << 30
        ));
        self.device(name, made);
        self.db.exec(&format!(
            "insert into drive_time(drive) values('{name}'); \
             insert into drive_members(drive, member, role, added_at) values('{name}', 'owner', 'owner', {made})"
        ));
    }

    /// The device of `drive` was here at `at`: its row as the server seals it.
    fn device(&self, drive: &str, at: i64) {
        self.db
            .exec(&format!("delete from drive_tokens where drive = '{drive}'"));
        self.db.stmt(&azlin_proto::private::rows::family_insert(
            &master(),
            &FamilyRow {
                family: format!("f_{drive}"),
                drive: drive.into(),
                member: "owner".into(),
                current_hash: crate::token_hash(&format!("dt_f_{drive}.0.secret")),
                generation: 0,
                used_hashes: String::new(),
                created_at: at,
                last_used_at: Some(at),
                revoked_at: None,
                current_used: true,
            },
        ));
    }

    /// An order of `months`, paid at `at`; `with_drive`: a drive with a free month came with it.
    fn buy(&self, id: &str, months: i64, with_drive: bool, at: i64) -> Bought {
        let (key, hash) = crate::payments::new_issue_key();
        let price = PRICE * months;
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, issue_key_hash, tokens_only) \
             values('{id}', '100GB', 'card', {months}, {price}, 'approved', {at}, {at}, 'EUR', '{hash}', {}); \
             insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({at}, '{id}', 'paid', {price}, 'DE')",
            i64::from(!with_drive)
        ));
        Bought {
            id: id.into(),
            key,
            tier: "100GB",
        }
    }

    /// The next month of `order`, as the app asks for it; the token, or the refusal.
    fn month(&self, order: &Bought, now: i64) -> Result<Value, String> {
        let tier = order.tier;
        let (tok, blinded) = client_blind(&self.pem, tier, 2026).expect("blinded");
        let body = json!({"checkout_id": order.id, "issue_key": order.key, "key_id": format!("{tier}/2026"), "blinded": [blinded]});
        let r = ready(
            self.svc
                .handle(post("/v1/tokens/issue", &body.to_string()), now),
        );
        let said: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        if r.status != 200 {
            return Err(said["error"].as_str().unwrap_or("?").to_string());
        }
        let blind = said["blind_signatures"][0].as_str().expect("a signature");
        let (sig, randomizer) =
            client_finalize(&self.pem, tier, 2026, &tok, blind).expect("finalized");
        Ok(
            json!({"tier": tier, "year": 2026, "nonce": tok.nonce_hex, "signature": sig, "randomizer": randomizer}),
        )
    }

    /// The status of what the drive's device sent; a server's own fault says what it was.
    fn send(&self, drive: &str, path: &str, body: &Value, now: i64) -> u16 {
        let req = Request {
            headers: vec![(
                "authorization".into(),
                format!("Bearer dt_f_{drive}.0.secret"),
            )],
            ..post(path, &body.to_string())
        };
        let r = ready(self.svc.handle(req, now));
        assert!(
            r.status < 500,
            "{path}: {}",
            String::from_utf8_lossy(&r.body)
        );
        r.status
    }

    fn redeem(&self, drive: &str, token: &Value, now: i64) -> u16 {
        self.send(drive, &format!("/v1/drives/{drive}/redeem"), token, now)
    }

    /// An order of the size 1TB instead.
    fn big(&self, mut order: Bought) -> Bought {
        order.tier = "1TB";
        self.db.exec(&format!(
            "update checkouts set tier = '1TB' where id = '{}'",
            order.id
        ));
        order
    }

    /// A month of `order` on `drive`.
    fn put(&self, order: &Bought, drive: &str, now: i64) {
        let token = self.month(order, now).expect("a month");
        assert_eq!(self.redeem(drive, &token, now), 200);
    }

    /// A voucher of `months` on `drive`.
    fn gift(&self, drive: &str, months: i64, now: i64) {
        let code = azlin_proto::voucher::generate();
        let plain = azlin_proto::voucher::normalize(&code).expect("a code");
        let hash = azlin_proto::voucher::hash(&plain);
        self.db.exec(&format!(
            "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{hash}', '100GB', {months}, 0, 'site')"
        ));
        let body = json!({"code": code, "drive_id": drive});
        assert_eq!(self.send(drive, "/v1/vouchers/redeem", &body, now), 200);
    }

    fn end(
        &self,
        order: &str,
        drive: Option<&str>,
        fill: &Fill,
        now: i64,
    ) -> Result<Settled, Refused> {
        let held = [master()];
        ready(end(
            self.books(),
            DriveMacs::new(&held, false),
            order,
            drive.map_or(On::Nobody, On::Drive),
            fill,
            None,
            Now::new(now),
        ))
    }

    fn books(&self) -> Books<'_, Sqlite> {
        let dbs = &self.svc.dbs;
        Books {
            biz: &dbs.biz,
            accounts: &dbs.accounts,
            ctl: &dbs.ctl,
        }
    }

    fn ended(&self, order: &str, drive: Option<&str>, fill: &Fill, now: i64) -> Settled {
        self.end(order, drive, fill, now).expect("ended")
    }

    /// The status of `drive` and until when it is paid.
    fn state(&self, drive: &str) -> (String, i64) {
        let of = |c: &str| {
            self.db
                .column(&format!("select {c} from drives where id = '{drive}'"))[0]
                .clone()
                .unwrap()
        };
        (of("status"), of("period_until").parse().unwrap())
    }

    fn order_status(&self, id: &str) -> String {
        self.db
            .column(&format!("select status from checkouts where id = '{id}'"))[0]
            .clone()
            .unwrap()
    }
}

/// A drive that a leader looked at every hour until `now`, with something in it from `from` on.
fn stored(from: i64, now: i64) -> Fill {
    let mut seen = Seen::default();
    let (mut looks, mut rows) = (Vec::new(), Vec::new());
    let mut t = from.min(T) - DAY;
    while t < now {
        let holds = u64::from(t >= from) * 1_000;
        let l = look(&[("b".to_string(), holds)].into(), &seen, UnixSecs::new(t));
        looks.extend(l.complete.then_some(l.at));
        rows.extend(l.rows.iter().map(|(_, n)| (l.at, *n)));
        seen = l.seen;
        t += HOUR;
    }
    Fill::new(looks, rows).looked(UnixSecs::new(t - HOUR))
}

/// Buy, use it for ten days, give it back, and again: each round costs its ten days. The free first month of the drive
/// that came with it is for somebody who stays.
#[test]
fn whoever_buys_and_gives_back_again_and_again_pays_for_every_hour() {
    let w = world();
    let mut now = T;
    for round in 0..3 {
        let (id, drive) = (format!("ck_{round}"), format!("d_{round}"));
        w.drive(&drive, now);
        let order = w.buy(&id, 1, true, now);
        w.put(&order, &drive, now);
        let fill = stored(now, now + 10 * DAY);
        now += 10 * DAY;
        let s = w.ended(&id, Some(&drive), &fill, now);
        assert_eq!((s.used_hours, s.back_hours), (240, 720), "round {round}");
        assert_eq!((s.value_cents, s.due_cents), (240, 480));
        // no time is left on the drive, not the free month's either, and nobody writes into it from now on
        assert_eq!(w.state(&drive), ("read_only".into(), now));
        assert_eq!(w.month(&order, now), Err("not_paid".into()));
        // the tick tells the nodes, and leaves the drive as it is
        assert!(ready(drives::read_only_lapsed(&w.svc, now + HOUR)).is_ok());
        assert_eq!(w.state(&drive), ("read_only".into(), now));
        let held = format!("from buckets where name = 'd-{round}' and read_only = 1");
        assert_eq!(w.db.count(&held), 1, "round {round}");
    }
    assert_eq!(w.db.count("from buckets where deleted_at is not null"), 0);
}

/// An hour is an hour: whoever gives back at once pays for the hour that began, and whoever stored nothing for none.
#[test]
fn a_begun_hour_is_paid_and_an_empty_drive_costs_nothing() {
    for (used, cents) in [(1, 1), (HOUR, 1), (HOUR + 1, 2)] {
        let w = world();
        w.drive("d_a", T);
        let order = w.buy("ck_1", 1, true, T);
        w.put(&order, "d_a", T);
        let s = w.ended("ck_1", Some("d_a"), &stored(T, T + used), T + used);
        assert_eq!(
            (s.value_cents, s.due_cents),
            (cents, PRICE - cents),
            "{used}"
        );
    }
    let w = world();
    w.drive("d_a", T);
    let order = w.buy("ck_1", 1, true, T);
    w.put(&order, "d_a", T);
    let now = T + 20 * DAY;
    let s = w.ended("ck_1", Some("d_a"), &stored(now, now), now);
    assert_eq!((s.used_hours, s.due_cents), (0, PRICE));
    // part of a cent counts as one
    let mut order = ready(super::order(w.books(), "ck_1"))
        .expect("the books")
        .expect("the order");
    (order.price, order.paid) = (100, 100);
    let place = Place {
        tier: "100GB".into(),
        status: "active".into(),
        until: Now::new(pool::pool_period_until(T / DAY) + MONTH),
        made: Now::new(T),
        seen: Now::new(T),
        given_until: Now::default(),
        free_until: None,
        began: Now::default(),
        ended: false,
    };
    let s = settle(&order, Some(&place), &stored(T, T + 1), Now::new(T + 1));
    assert_eq!((s.used_hours, s.value_cents, s.due_cents), (1, 1, 99));
    // a second payment of the same order is no price: it goes back whole
    order.paid = 200;
    assert_eq!(
        settle(&order, Some(&place), &stored(T, T + 1), Now::new(T + 1)).due_cents,
        199
    );
}

/// Two accounts redeem the month of one order: one of them gets it. Whoever then names the other one gets nothing back
/// for it, and naming the right one takes it away there.
#[test]
fn a_month_that_two_accounts_want_is_one_month_and_goes_back_once() {
    let now = T + 5 * DAY;
    let set = || {
        let w = world();
        for d in ["d_a", "d_b"] {
            w.drive_until(d, T - 400 * DAY, T + 10 * DAY);
        }
        let order = w.buy("ck_1", 1, false, T);
        let token = w.month(&order, T).unwrap();
        assert_eq!(w.redeem("d_a", &token, T), 200);
        assert_eq!(w.redeem("d_b", &token, T), 409);
        w
    };
    let fill = stored(T, now);
    let w = set();
    // b has ten days of its own: they are taken for what the order gave, so nobody has more than was paid
    let s = w.ended("ck_1", Some("d_b"), &fill, now);
    assert_eq!((s.back_hours, s.used_hours), (5 * 24, 25 * 24));
    assert_eq!(w.state("d_b"), ("read_only".into(), now));
    assert_eq!(w.state("d_a"), ("active".into(), T + 40 * DAY));
    // the right one: all of it is there still
    let w = set();
    let s = w.ended("ck_1", Some("d_a"), &fill, now);
    assert_eq!((s.back_hours, s.used_hours, s.due_cents), (720, 0, PRICE));
    assert_eq!(w.state("d_a"), ("active".into(), T + 10 * DAY));
    // nobody can say where it is: used
    let w = set();
    assert_eq!(w.ended("ck_1", None, &fill, now).due_cents, 0);
}

/// A gift code is time that nobody paid us for here: it is no money, and it stays.
#[test]
fn time_from_a_gift_code_never_becomes_money() {
    let w = world();
    let old = T - 400 * DAY;
    w.drive_until("d_a", old, T + DAY);
    w.drive_until("d_b", old, T + DAY);
    w.gift("d_a", 12, T);
    let gifted = w.state("d_a").1;
    let order = w.buy("ck_1", 1, false, T);
    // the month goes to b, and a with its gift is named
    w.put(&order, "d_b", T);
    let now = T + 3 * DAY;
    let s = w.ended("ck_1", Some("d_a"), &stored(T, now), now);
    assert_eq!((s.back_hours, s.due_cents), (0, 0));
    assert_eq!(w.state("d_a"), ("active".into(), gifted));
    // a month behind the gift goes back, the gift does not
    let second = w.buy("ck_2", 1, false, T);
    w.put(&second, "d_a", T);
    assert_eq!(w.state("d_a").1, gifted + MONTH);
    let s = w.ended("ck_2", Some("d_a"), &stored(T, now), now);
    assert_eq!((s.back_hours, s.due_cents), (720, PRICE));
    assert_eq!(w.state("d_a"), ("active".into(), gifted));
    // a month in front of a gift: nobody can say whose days are left, so none go back
    let third = w.buy("ck_3", 1, false, T);
    w.put(&third, "d_b", T);
    w.gift("d_b", 1, T);
    assert_eq!(
        w.ended("ck_3", Some("d_b"), &stored(T, now), now).due_cents,
        0
    );
}

/// The row that says which part of a drive's time was a gift is gone. Read as "none of it", the twelve months of the gift
/// code would be paid out as money. So the order stays as it is, and the operator reads why.
#[test]
fn a_missing_drive_time_is_not_known_and_never_zero() {
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T + DAY);
    w.gift("d_a", 12, T);
    let order = w.buy("ck_1", 1, false, T);
    w.put(&order, "d_a", T);
    let (now, before) = (T + 3 * DAY, w.state("d_a"));
    w.db.exec("delete from drive_time where drive = 'd_a'");
    let refused = w.end("ck_1", Some("d_a"), &stored(T, now), now);
    assert!(matches!(refused, Err(Refused::TimeNotKnown)), "{refused:?}");
    assert_eq!(w.state("d_a"), before, "the drive keeps its time");
    assert_eq!(w.order_status("ck_1"), "approved");
    let back = "from payment_events where kind != 'paid'";
    assert_eq!(w.db.count(back), 0, "nothing is paid back");
    assert_eq!(w.db.count("from drive_time"), 0, "nor is the row made up");
}

/// Money back in the middle of a renewal: a month that is under way is given or taken, never both.
#[test]
fn an_order_that_ends_while_its_month_is_under_way_gives_no_free_month() {
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T + DAY);
    let order = w.buy("ck_1", 12, false, T);
    // the end comes between the server's look at the order and its count of the month
    w.db.interleave(
        "update checkouts set tokens_issued",
        "update checkouts set status = 'reversed' where id = 'ck_1'",
    );
    assert_eq!(w.month(&order, T), Err("try_again".into()));
    assert_eq!(w.db.count("from token_issues"), 0, "nothing was handed out");
    assert_eq!(w.month(&order, T), Err("not_paid".into()));

    // the month was handed out and is not on the drive yet: it counts as used, and may still be put there
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T);
    let order = w.buy("ck_1", 12, false, T);
    let token = w.month(&order, T).unwrap();
    let s = w.ended("ck_1", Some("d_a"), &stored(T, T + HOUR), T + HOUR);
    assert_eq!((s.used_hours, s.due_cents), (720, 11 * PRICE));
    assert_eq!(w.redeem("d_a", &token, T + HOUR), 200);
    // the months that were not handed out come no more
    assert_eq!(w.month(&order, T + 31 * DAY), Err("not_paid".into()));

    // a month is counted while the end begins: the end stops the months first and sees it
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T);
    w.buy("ck_1", 12, false, T);
    w.db.interleave(
        "insert into issued_months(ticket, issued, stopped)",
        "update checkouts set tokens_issued = 1 where id = 'ck_1'",
    );
    assert_eq!(
        w.ended("ck_1", Some("d_a"), &stored(T, T), T).used_hours,
        720
    );
    // and the other way round: the months were stopped before the server counts this one
    let w = world();
    let order = w.buy("ck_1", 12, false, T);
    let stop = format!(
        "insert into issued_months(ticket, issued, stopped) values('{}', 0, 1)",
        money_seal::ticket("ck_1")
    );
    w.db.interleave(
        "insert into issued_months(ticket, issued, last_request",
        &stop,
    );
    assert_eq!(w.month(&order, T), Err("try_again".into()));
    assert_eq!(w.month(&order, T), Err("not_paid".into()));

    // the renewal ends and the earlier order runs on: only one month leaves the drive
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T);
    let first = w.buy("ck_1", 2, false, T);
    w.put(&first, "d_a", T);
    let renewal = w.buy("ck_2", 1, false, T + 20 * DAY);
    w.put(&renewal, "d_a", T + 20 * DAY);
    let (_, until) = w.state("d_a");
    let now = T + 25 * DAY;
    let s = w.ended("ck_2", Some("d_a"), &stored(T, now), now);
    assert_eq!((s.used_hours, s.due_cents), (0, PRICE));
    assert_eq!(w.state("d_a"), ("active".into(), until - MONTH));
    w.put(&first, "d_a", T + 30 * DAY);
}

/// The clock of whoever types the command is behind: what was used stays used.
#[test]
fn a_clock_that_was_set_back_gives_nothing_back() {
    let set = || {
        let w = world();
        w.drive_until("d_a", T - 400 * DAY, T);
        let order = w.buy("ck_1", 1, false, T);
        w.put(&order, "d_a", T);
        w
    };
    let now = T + 25 * DAY;
    let fill = stored(T, now);
    let right = set().ended("ck_1", Some("d_a"), &fill, now);
    for back in [HOUR, 20 * DAY, 25 * DAY, 400 * DAY] {
        let w = set();
        let s = w.ended("ck_1", Some("d_a"), &fill, now - back);
        // the last look was at most an hour before the end
        assert!(s.used_hours >= right.used_hours - 1, "{back}: {s:?}");
        assert_eq!(w.state("d_a").0, "read_only", "{back}");
    }
    // nobody looked, and a device of the drive was here on day 24
    let w = set();
    w.db.exec(&format!(
        "update drive_tokens set last_used_at = {}",
        T + 24 * DAY
    ));
    let s = w.ended("ck_1", Some("d_a"), &Fill::default(), T - 400 * DAY);
    assert_eq!((s.back_hours, s.used_hours), (7 * 24, 24 * 24));
}

/// One drive stands for one order: an empty one that is named again and again would hide the free months of the others.
#[test]
fn an_empty_drive_hides_the_free_month_of_one_order_only() {
    let w = world();
    for d in ["d_empty", "d_full"] {
        w.drive(d, T);
    }
    w.buy("ck_1", 1, true, T);
    w.buy("ck_2", 1, true, T);
    let now = T + 20 * DAY;
    let empty = stored(now, now);
    assert_eq!(
        w.ended("ck_1", Some("d_empty"), &empty, now).due_cents,
        PRICE
    );
    // its free month ended with the order
    assert_eq!(w.state("d_empty"), ("read_only".into(), now));
    let s = w.ended("ck_2", Some("d_empty"), &empty, now);
    assert_eq!((s.used_hours, s.due_cents), (720, 0));
    // a drive from another time is not the one that came with an order, and no drive is none
    for named in [Some("d_old"), None] {
        let w = world();
        w.drive_until("d_old", T - 100 * DAY, T + 60 * DAY);
        w.buy("ck_1", 1, true, T);
        assert_eq!(
            w.ended("ck_1", named, &empty, now).due_cents,
            0,
            "{named:?}"
        );
    }
    // hours nobody looked at count
    let w = world();
    w.drive("d_a", T);
    w.buy("ck_1", 1, true, T);
    assert_eq!(
        w.ended("ck_1", Some("d_a"), &Fill::default(), now)
            .due_cents,
        240
    );
}

/// Cut, repeated, or its answer lost: the order ends once, and it is told the same again.
#[test]
fn an_order_ends_once_and_says_the_same_again() {
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T);
    let order = w.buy("ck_1", 1, false, T);
    w.put(&order, "d_a", T);
    let other = w.buy("ck_2", 1, false, T);
    w.put(&other, "d_a", T);
    let now = T + 10 * DAY;
    let fill = stored(T, now);
    // cut before and after each of its steps, and run again: the month leaves the drive once
    let until = w.state("d_a").1 - MONTH;
    for step in [
        "or ignore into ended_orders",
        "insert into issued_months",
        "insert into entitlement_marks",
        "update ended_orders set done",
    ] {
        w.db.drop_request_once(step);
        assert!(w.end("ck_1", Some("d_a"), &fill, now).is_err(), "{step}");
        w.db.lose_answer_once(step);
        assert!(w.end("ck_1", Some("d_a"), &fill, now).is_err(), "{step}");
        if !step.starts_with("or ignore") {
            assert_eq!(w.month(&order, now), Err("not_paid".into()), "{step}");
        }
    }
    w.db.assert_spent();
    let first = w.ended("ck_1", Some("d_a"), &fill, now);
    // the drive had no time: the day the month was put there is not in the month
    assert_eq!((first.used_hours, first.back_hours), (24, 720));
    assert_eq!(w.state("d_a"), ("active".into(), until));
    let until = w.state("d_a");
    let later = w.ended("ck_1", None, &Fill::default(), now + 9 * DAY);
    assert_eq!(
        (first.value_cents, first.due_cents),
        (later.value_cents, later.due_cents)
    );
    assert_eq!(w.state("d_a"), until, "the other month stays");
    // what was asked of the provider is not due a second time while its answer is on the way
    w.db.exec(&format!(
        "insert into refund_requests(checkout_id, payment, cents, day) values('ck_1', 'pi_1', {}, 0)",
        first.due_cents
    ));
    assert_eq!(w.ended("ck_1", None, &fill, now).due_cents, 0);
    // a refund that arrived is not due again, one that failed is, and the order stays ended
    let refund = |cents| {
        ready(crate::payments::record_reversal(
            &w.svc,
            "ck_1",
            "refund",
            cents,
            Some("re_1".into()),
            Fx {
                currency: "EUR",
                eur_cents: None,
            },
            now,
            None,
        ))
        .is_ok()
    };
    assert!(refund(first.due_cents));
    assert_eq!(w.ended("ck_1", None, &fill, now).due_cents, 0);
    let event = w.db.column("select max(id) from payment_events")[0]
        .clone()
        .unwrap();
    let restored = ready(restore_reversal(
        &w.svc.dbs.biz,
        event.parse().unwrap(),
        Dated::Worker(Now::new(now)),
        None,
    ));
    assert!(matches!(restored, Ok(Restored::Booked { approved: false })));
    assert_eq!(w.order_status("ck_1"), "reversed");
    assert_eq!(w.ended("ck_1", None, &fill, now).due_cents, first.due_cents);
    // an order that does not run has nothing to end
    w.db.exec("update checkouts set status = 'reversed' where id = 'ck_2'");
    assert!(matches!(
        w.end("ck_2", Some("d_a"), &fill, now),
        Err(Refused::NotRunning(_))
    ));
    assert!(matches!(
        w.end("ck_0", None, &fill, now),
        Err(Refused::NoOrder)
    ));
}

/// Nobody ends an order from outside: the server has no address for it.
#[test]
fn no_route_ends_an_order() {
    let w = world();
    w.drive("d_a", T);
    let order = w.buy("ck_1", 1, true, T);
    let body = json!({"issue_key": order.key, "name": "Ada", "code": "AZW1-ABCD"}).to_string();
    for path in [
        "/v1/checkout/ck_1/withdrawal",
        "/v1/checkout/ck_1/withdraw",
        "/withdraw",
    ] {
        for req in [
            post(path, &body),
            Request {
                method: "GET".into(),
                ..post(path, "")
            },
        ] {
            assert_eq!(ready(w.svc.handle(req, T)).status, 404, "{path}");
        }
    }
    assert_eq!(w.order_status("ck_1"), "approved");
}

pub(crate) type Calls = Arc<Mutex<Vec<String>>>;

/// The provider: every call noted, each answered with `status`.
struct Api {
    calls: Calls,
    status: Arc<Mutex<u16>>,
}

impl AcmeHttp for Api {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let path = req.url.split("/v1/").nth(1).unwrap_or(req.url).to_string();
        self.calls
            .lock()
            .unwrap()
            .push(format!("{} {path}", req.method));
        let status = *self.status.lock().unwrap();
        Box::pin(async move {
            Ok(Reply {
                status,
                headers: vec![],
                body: br#"{"id": "sub_1", "status": "canceled"}"#.to_vec(),
            })
        })
    }
}

/// `svc` with a payment company that notes what it is asked and answers with the status in the last value.
pub(crate) fn with_stripe(svc: Service<Sqlite>) -> (Service<Sqlite>, Calls, Arc<Mutex<u16>>) {
    let (calls, status) = (Calls::default(), Arc::new(Mutex::new(500)));
    let stripe = Secrets {
        id: "stripe".into(),
        mode: Mode::Test,
        secret_key: "sk_test_secret".into(),
        webhook_secrets: vec!["whsec_x".into()],
        public: Some("pk_test_public".into()),
        api_base: None,
        fields_page: Some("http://127.0.0.1:8081/fields/stripe/v1".into()),
        test_clocks: false,
        login: None,
        trans_key: None,
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
        methods: vec![],
    };
    let list = Providers::build(vec![stripe], false, "http://127.0.0.1:8081").expect("providers");
    let http = Api {
        calls: calls.clone(),
        status: status.clone(),
    };
    let svc = svc.with_providers(list, Some(Box::new(http)));
    (svc, calls, status)
}

/// The plan of an ended order charges nobody again: the tick ends it at its provider, and asks until it is done.
#[test]
fn a_plan_that_was_ended_is_ended_at_its_provider_too() {
    let World { svc, db, pem } = world();
    let (svc, calls, status) = with_stripe(svc);
    let w = World { svc, db, pem };
    w.drive("d_a", T);
    w.buy("ck_1", 1, true, T);
    w.db.exec(
        "update checkouts set recurring = 1, provider = 'stripe', provider_ref = 'pr_x', provider_method = 'card'; \
         insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'sub_1', 'ck_1', 0)",
    );
    assert!(ready(finish(&w.svc, Now::new(T))).is_empty());
    assert!(
        calls.lock().unwrap().is_empty(),
        "a plan that runs is left alone"
    );
    w.ended("ck_1", Some("d_a"), &Fill::default(), T + HOUR);
    assert_eq!(
        ready(finish(&w.svc, Now::new(T + HOUR))).len(),
        1,
        "the provider is down"
    );
    *status.lock().unwrap() = 200;
    assert!(ready(finish(&w.svc, Now::new(T + HOUR))).is_empty());
    let asked = calls.lock().unwrap().len();
    assert!(asked >= 2 && calls.lock().unwrap()[0].contains("sub_1"));
    assert!(ready(finish(&w.svc, Now::new(T + 2 * HOUR))).is_empty());
    assert_eq!(calls.lock().unwrap().len(), asked, "once");
}

/// A drive without time: a month on it counts from the next day, and after a drive's time there are days to write in. Who
/// buys, stores and gives back on the same day, again and again, pays for each of these days and gets none after it.
#[test]
fn a_drive_without_time_is_no_place_to_store_for_free() {
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T - 50 * DAY);
    for round in 0..4 {
        let now = T + round * 15 * DAY;
        w.device("d_a", now);
        let order = w.buy(&format!("ck_{round}"), 1, false, now);
        w.put(&order, "d_a", now + HOUR);
        let later = now + 23 * HOUR;
        let fill = stored(now, later);
        let s = w.ended(&order.id, Some("d_a"), &fill, later);
        assert_eq!((s.used_hours, s.due_cents), (24, PRICE - 24), "{round}");
        assert_eq!(w.state("d_a"), ("read_only".into(), now), "{round}");
    }
    // the day counts once: a month that was used up costs no more than itself
    let now = T + 100 * DAY;
    w.device("d_a", now);
    let order = w.buy("ck_9", 1, false, now);
    w.put(&order, "d_a", now);
    let later = now + 40 * DAY;
    assert_eq!(
        w.ended("ck_9", Some("d_a"), &stored(now, later), later)
            .due_cents,
        0
    );
}

/// The free month that ended with an order does not lie under the months that are paid later.
#[test]
fn a_month_bought_after_an_order_ended_goes_back_like_any_other() {
    let w = world();
    w.drive("d_a", T);
    let first = w.buy("ck_1", 1, true, T);
    w.put(&first, "d_a", T);
    let now = T + 5 * DAY;
    w.ended("ck_1", Some("d_a"), &stored(T, now), now);
    let second = w.buy("ck_2", 1, false, now + DAY);
    w.put(&second, "d_a", now + DAY);
    let later = now + 3 * DAY;
    let s = w.ended("ck_2", Some("d_a"), &stored(T, later), later);
    // the day it was put there, and the day after
    assert_eq!((s.used_hours, s.due_cents), (48, PRICE - 48));
}

/// A bigger size: what is left of the free month shrinks with the time, and the month of the bigger size goes back whole.
/// Months of a smaller size are worth days on a big drive, and those days are no money.
#[test]
fn a_change_of_size_makes_no_money() {
    let w = world();
    w.drive("d_a", T);
    let now = T + 8 * DAY;
    let order = w.big(w.buy("ck_1", 1, false, now));
    let mut token = w.month(&order, now).unwrap();
    token["change_tier"] = json!(true);
    assert_eq!(w.redeem("d_a", &token, now), 200);
    let (_, until) = w.state("d_a");
    let free = w.db.column("select free_until from drive_time")[0]
        .clone()
        .unwrap();
    let free: i64 = free.parse().unwrap();
    assert!(
        free > now + DAY && free < now + 5 * DAY,
        "it shrank: {}",
        (free - now) / DAY
    );
    assert!((until - free - MONTH).abs() < DAY, "{until} {free}");
    let s = w.ended("ck_1", Some("d_a"), &stored(T, now + DAY), now + DAY);
    assert_eq!((s.back_hours, s.due_cents), (720, PRICE));
    assert_eq!(w.state("d_a").0, "active", "the free days stay");

    // thirty small months on a big drive, and a big order whose month was used elsewhere
    let w = world();
    w.drive_until("d_b", T - 400 * DAY, T + DAY);
    w.db.exec("update drives set tier = '1TB'");
    let small = w.buy("ck_2", 1, false, T);
    w.put(&small, "d_b", T);
    assert!(w.state("d_b").1 > T + 2 * DAY);
    let big = w.big(w.buy("ck_3", 1, false, T));
    w.month(&big, T).unwrap();
    assert_eq!(w.ended("ck_3", Some("d_b"), &stored(T, T), T).due_cents, 0);
}

/// A locked drive that comes back: its time moves to today, and the part of a voucher moves with it.
#[test]
fn a_voucher_on_a_locked_drive_stays_a_voucher_when_the_drive_comes_back() {
    let w = world();
    let old = T - 400 * DAY;
    w.drive_until("d_a", old - 300 * DAY, old);
    let paid = old + 360 * DAY;
    let through = old + 90 * DAY;
    w.db.exec(&format!(
        "update drives set status = 'archived', period_until = {paid} where id = 'd_a'; \
         insert into drive_archives(drive, bucket, locked_at, period_until, state, proof_at) values('d_a', 'd-a', {}, {old}, 'locked', 1); \
         update drive_time set until = {paid} where drive = 'd_a'",
        old + 104 * DAY
    ));
    let held = [master()];
    let done = ready(archive::reopen(
        &w.svc.db,
        &w.svc.db,
        &master(),
        DriveMacs::new(&held, false),
        &archive::Reopen {
            drive: "d_a",
            bucket: "d-a",
            period_until: paid,
            pay_through: through,
            locked_at: old + 104 * DAY,
            live: true,
        },
        "policy",
        T,
    ));
    assert!(matches!(done, Ok(true)), "{done:?}");
    let (status, until) = w.state("d_a");
    assert_eq!((status.as_str(), until), ("active", T + DAY + 270 * DAY));
    let order = w.buy("ck_1", 1, false, T);
    w.month(&order, T).unwrap();
    assert_eq!(w.ended("ck_1", Some("d_a"), &stored(T, T), T).due_cents, 0);
    assert_eq!(w.state("d_a").1, until, "the voucher's time stays");
}

/// An end that was cut, and money that is not back, stay on the operator's page until they are through.
#[test]
fn an_end_that_was_cut_or_not_paid_out_is_not_forgotten() {
    let w = world();
    w.drive_until("d_a", T - 400 * DAY, T + DAY);
    let order = w.buy("ck_1", 1, false, T);
    w.put(&order, "d_a", T);
    let open = || ready(super::open(&w.svc.dbs.biz)).expect("the list");
    assert!(open().is_empty());
    w.db.drop_request_once("insert into issued_months");
    assert!(w.end("ck_1", Some("d_a"), &stored(T, T), T).is_err());
    assert!(open()[0].cut, "{:?}", open());
    let s = w.ended("ck_1", Some("d_a"), &stored(T, T), T);
    let rest = open();
    assert_eq!(
        (rest[0].cut, rest[0].agreed_cents, rest[0].back_cents),
        (false, s.due_cents, 0)
    );
    let said = ready(waiting(&w.svc.dbs.biz)).unwrap().expect("a line");
    assert!(
        said.starts_with("1 order") && !said.contains("ck_1"),
        "{said}"
    );
    w.db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({T}, 'ck_1', 'refund', {}, 're_1')",
        s.due_cents
    ));
    assert!(open().is_empty() && ready(waiting(&w.svc.dbs.biz)).unwrap().is_none());
}

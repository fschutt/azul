//! The token server sells only from the operator's signed ladder: an unsigned row sells nothing,
//! a checkout records the version it bought from and a renewal keeps that price, a tier whose
//! full quota no longer fits is closed with a waitlist, and the growth alert reaches the
//! capacity status.

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{ClusterMap, Dc, Rule, Server};
use azlin_proto::placement::prices::{PriceAnchor, SignedPrices, Signers};
use azlin_proto::placement::sign::MapKey;
use azlin_proto::prices::{self, Ladder, TierPrice};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::drives::pending_tests::body_of;
use crate::tests::{post, ready, scripted_sent, Row, Scripted};
use crate::{tiers, PriceConfig, Request, Service};

pub(crate) const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
const TB: u64 = 1_000_000_000_000;

/// The operator's key of these tests (a fixed seed: every helper signs with the same one).
pub(crate) fn operator_key() -> MapKey {
    fixture::map_key(0)
}

/// What the server is told: the operator's root key and the cluster.
pub(crate) fn prices_cfg() -> PriceConfig {
    PriceConfig {
        map_root: tiers::MapRoot::Named(fixture::root().id()),
        cluster: "eu1".into(),
    }
}

/// The user's ladder of 2026-10-15 as signed version `version`, sold from `from`.
pub(crate) fn decided(version: u64, from: i64) -> Ladder {
    let mut l = prices::seed("decided").expect("the decided seed");
    l.version = version;
    l.active_from = Some(from);
    l
}

pub(crate) fn with_price(mut l: Ladder, tier: &str, month: i64, year: i64) -> Ladder {
    if let Some(t) = l.tiers.iter_mut().find(|t| t.id == tier) {
        t.prices.insert(
            "EUR".into(),
            TierPrice {
                month_cents: month,
                year_cents: year,
            },
        );
    }
    l
}

fn ladder_row(l: &Ladder, signed: bool) -> Row {
    ladder_row_by(&operator_key(), l, signed)
}

fn ladder_row_by(key: &MapKey, l: &Ladder, signed: bool) -> Row {
    let r = prices::sign_ladder(key, l, 0).expect("signs");
    let (gen, sig) = if signed {
        (json!(r.key_gen), json!(r.sig))
    } else {
        (Value::Null, Value::Null)
    };
    vec![
        ("version", json!(r.version)),
        ("body", json!(r.body)),
        ("hash", json!(r.hash)),
        ("key_gen", gen),
        ("sig", sig),
        ("created_at", json!(0)),
    ]
}

/// One server of 12 x 16 TB disks: 128 TB usable.
fn one_server() -> ClusterMap {
    let mut m = fixture::first("eu1", Rule::ONE_SERVER, 0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    m.servers.push(Server {
        name: "ams1-s1".into(),
        ..fixture::server(1, 1)
    });
    m.disks.extend((1..=12).map(|id| fixture::disk(id, 1)));
    m
}

/// The row of `map_keys` for the operator's key: vouched for by its root.
fn key_row() -> Row {
    key_row_of(&operator_key(), 0)
}

fn key_row_of(key: &MapKey, activated_at: i64) -> Row {
    let row = fixture::vouched(key, activated_at);
    vec![
        ("gen", json!(row.gen)),
        ("cluster", json!(row.cluster)),
        ("uses", json!(row.uses)),
        ("lowest", json!(row.lowest)),
        ("pubkey", json!(row.pubkey)),
        ("vouched_by", Value::Null),
        ("vouch", json!(row.vouch)),
        ("activated_at", json!(row.activated_at)),
        ("created_at", json!(0)),
    ]
}

/// The database answers of a server with these ladders (signed or not) and a signed map.
pub(crate) fn priced_answers(ladders: &[(Ladder, bool)]) -> Vec<(&'static str, Vec<Row>)> {
    let map = operator_key().sign(&one_server()).expect("a valid map");
    let maps: Row = vec![
        ("cluster", json!(map.cluster)),
        ("epoch", json!(map.epoch)),
        ("body", json!(map.body)),
        ("hash", json!(map.hash)),
        ("key_gen", json!(map.key_gen)),
        ("sig", json!(map.sig)),
        ("created_at", json!(0)),
    ];
    vec![
        (
            "from price_ladders",
            ladders.iter().map(|(l, s)| ladder_row(l, *s)).collect(),
        ),
        ("from map_keys", vec![key_row()]),
        ("from cluster_maps", vec![maps]),
    ]
}

/// The sold quota the server counts: `drives` live drives of `tier`, `bytes` of quota.
pub(crate) fn sold(tier: &str, drives: u64, bytes: u64) -> (&'static str, Vec<Row>) {
    let row: Row = vec![
        ("tier", json!(tier)),
        ("n", json!(drives)),
        ("q", json!(bytes)),
    ];
    ("from drives where status in", vec![row])
}

/// A server on a scripted database, told the operator's key.
pub(crate) fn priced(
    answers: Vec<(&'static str, Vec<Row>)>,
) -> (
    Service<Scripted>,
    std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
) {
    let (svc, _, sent) = scripted_sent(answers);
    (priced_service(svc), sent)
}

fn priced_service(svc: Service<Scripted>) -> Service<Scripted> {
    // as a Worker given its ISSUER_KEYS: a tier without a key for the year is not sold
    {
        let mut cfg = svc.cfg.lock().unwrap();
        let year = cfg.year;
        for id in tiers::known_tier_ids() {
            cfg.issuer_keys
                .insert(format!("{id}/{year}"), "a key".into());
        }
    }
    svc.with_prices(prices_cfg())
}

/// A client learns the cluster map's epoch and hash at its credential refresh: with them it sends
/// `x-azlin-map`, and a node answers 409 with the newer one only once the map moved on. A server
/// that holds no map it trusts names none.
#[test]
fn the_credential_refresh_names_the_map_epoch_and_hash() {
    use crate::drives::pending_tests::{call, rows, T};
    let mut answers = priced_answers(&[(decided(1, T0), true)]);
    answers.extend(rows("owner", false));
    let (svc, _) = priced(answers);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    let map = operator_key().sign(&one_server()).expect("a valid map");
    assert_eq!(
        out["map"],
        json!({"cluster": "eu1", "epoch": map.epoch, "hash": map.hash}),
        "{out}"
    );
    let (svc, _) = priced(rows("owner", false));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    assert!(out.get("map").is_some_and(Value::is_null), "{out}");
}

fn get(path: &str) -> Request {
    let mut r = post(path, "");
    r.method = "GET".into();
    r
}

/// What an order names whose buyer read `amount` in `currency` on the price list with the number `list`.
pub(crate) fn shown(list: u64, amount: u64, currency: &str) -> Value {
    json!({"of": "list", "list": list, "price": {"amount": amount, "currency": currency}})
}

/// What a renewal under a price lock names: the buyer read that it costs at most `amount`.
pub(crate) fn at_most(amount: u64, currency: &str) -> Value {
    json!({"of": "at_most", "price": {"amount": amount, "currency": currency}})
}

/// An order whose buyer was shown `price` ([`shown`], [`at_most`]).
fn checkout(tier: &str, months: i64, price: Value, renews: Option<(&str, &str)>) -> Request {
    let (_, public) = azlin_proto::claim::generate();
    let mut body = json!({
        "tier": tier, "method": "sepa", "months": months, "country": "DE",
        "shown": price, "claim_key": azlin_proto::b64(&public),
    });
    if let Some((id, key)) = renews {
        body["renews"] = json!({"checkout_id": id, "issue_key": key});
    }
    post("/v1/checkout", &body.to_string())
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn an_unsigned_ladder_row_sells_nothing() {
    let (svc, _) = priced(priced_answers(&[(decided(1, 0), false)]));
    let r = ready(svc.handle(get("/v1/tiers"), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(ids(&body["tiers"]).is_empty(), "{body}");
    assert_eq!(body["unavailable_reason"], "no_price_ladder", "{body}");
    let r = ready(svc.handle(checkout("1TB", 12, shown(1, 5999, "EUR"), None), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    assert_eq!(body["error"], "no_price_ladder", "{body}");
}

/// The control database was restored and ends with an older map than this server has taken before, and the server was started again: what it
/// took is kept in the other database, so the older map does not count, and nothing is sold against it.
#[test]
fn an_older_map_is_refused_after_a_restart() {
    let root = fixture::root().id();
    let mark = format!("map_epoch:{root}:eu1");
    let started = |highest: Option<u64>| {
        let mut answers = priced_answers(&[(decided(1, 0), true)]);
        answers.extend(highest.map(|epoch| marked(&mark, epoch)));
        let (svc, sent) = priced(answers);
        let view = ready(tiers::view(&svc, T0));
        let sent = sent.lock().unwrap().clone();
        (view, kept_mark(&sent, &mark))
    };
    let epoch = one_server().epoch;

    let (view, kept) = started(None);
    assert_eq!(view.capacity().map(|c| c.epoch), Some(epoch));
    assert!(kept.is_some(), "the first map's epoch is kept");

    // the same map after a restart: it counts, and there is nothing to write
    let (view, kept) = started(Some(epoch));
    assert_eq!(view.capacity().map(|c| c.epoch), Some(epoch));
    assert!(kept.is_none(), "{kept:?}");

    let (view, kept) = started(Some(epoch + 1));
    assert!(view.map.is_none() && view.capacity().is_none());
    assert!(kept.is_none(), "{kept:?}");
    let said = view.map_refused.join(" ");
    assert!(
        said.contains(&format!("older than epoch {}", epoch + 1)),
        "{said}"
    );
    assert!(view.trusted, "the key is good: {:?}", view.problems);
}

/// Somebody has a token for the control database and writes rows with higher numbers than the newest map. RED when a server that starts
/// after that looks only at the newest rows: it finds no map, and sells nothing.
#[test]
fn rows_that_nobody_signed_do_not_hide_the_newest_map() {
    let epoch = one_server().epoch;
    let started = |junk: u32, known: bool| {
        let (svc, db) = crate::sqlite_db::priced_sqlite(&[(decided(1, 0), true)]);
        db.exec(&format!(
            "insert into cluster_maps(cluster, epoch, body, hash, key_gen, sig, created_at) \
             with recursive n(i) as (select 1 union all select i + 1 from n where i < {junk}) \
             select 'eu1', {epoch} + i, '{{}}', 'x', 0, 'x', 0 from n"
        ));
        if known {
            let root = fixture::root().id();
            db.exec(&format!(
                "insert into credit_marks(name, value) values('map_epoch:{root}:eu1', {epoch})"
            ));
        }
        let view = ready(tiers::view(&svc, T0));
        assert!(!view.map_refused.is_empty(), "the operator hears of it");
        view.capacity().map(|c| c.epoch)
    };
    for junk in [1, 16, 40] {
        assert_eq!(started(junk, false), Some(epoch), "{junk} rows");
    }
    // more than anybody reads: a server that took the map before begins there
    assert_eq!(started(500, true), Some(epoch));
    assert_eq!(started(500, false), None);
}

/// The statement among `sent` that keeps the mark `name`.
fn kept_mark(sent: &[Value], name: &str) -> Option<Value> {
    let keeps = |s: &&Value| {
        let sql = s["sql"].as_str().unwrap_or("");
        sql.contains("into credit_marks") && s["args"].to_string().contains(name)
    };
    sent.iter().find(keeps).cloned()
}

/// A mark that the server wrote before it was started again.
fn marked(name: &str, value: u64) -> (&'static str, Vec<Row>) {
    let row: Row = vec![("name", json!(name)), ("value", json!(value))];
    ("from credit_marks", vec![row])
}

/// The map key was stolen and replaced, and the thief deletes the row of the new one from the control database, so that his is the newest
/// again. A server that is started now knows from the other database that there was a newer key: the stolen one signs neither prices nor a
/// map, and the server says what is missing.
#[test]
fn a_replaced_map_key_does_not_count_again_after_a_restart() {
    const DAY: i64 = 86_400;
    let mark = format!("map_key_gen:{}:{}", fixture::root().id(), fixture::CLUSTER);
    // the ladder and the map are signed by generation 0, the one that was replaced
    let started = |keys: Vec<Row>, known: Option<u64>, now: i64| {
        let mut answers = priced_answers(&[(decided(1, 0), true)]);
        for (query, rows) in &mut answers {
            if *query == "from map_keys" {
                rows.clone_from(&keys);
            }
        }
        answers.extend(known.map(|gen| marked(&mark, gen)));
        let (svc, sent) = priced(answers);
        let view = ready(tiers::view(&svc, now));
        let sent = sent.lock().unwrap().clone();
        (view, kept_mark(&sent, &mark).is_some())
    };
    let next = || key_row_of(&fixture::map_key(1), T0);

    // in the day after the change both keys sign, and the new number is written down
    let (view, kept) = started(vec![key_row(), next()], None, T0 + 60);
    assert!(kept && view.trusted, "{:?}", view.problems);
    assert!(view.map.is_some() && view.book.newest().is_some());
    // and once written, the day goes on after a restart
    let (view, kept) = started(vec![key_row(), next()], Some(1), T0 + 60);
    assert!(!kept && view.map.is_some() && view.book.newest().is_some());

    let (view, kept) = started(vec![key_row()], Some(1), T0 + 60);
    assert!(!kept && !view.trusted);
    assert!(view.map.is_none() && view.book.newest().is_none());
    let said = view.problems.join(" ");
    assert!(said.contains("map key generation 1"), "{said}");

    // a week later the row alone is enough to end it
    let (view, _) = started(vec![key_row(), next()], Some(1), T0 + 7 * DAY);
    assert!(view.map.is_none() && view.book.newest().is_none());
}

/// The operator raised his prices with list 2. Then the control database was restored from a backup that ends with list 1, and the token
/// server was started again. It knows from the other database that there was a list 2, so it sells nothing by list 1 and says what to do.
/// The mark counts for the map key that signed list 2: one by another key, and one of another cluster, stop nothing.
#[test]
fn an_older_price_list_does_not_count_after_a_restore_and_a_restart() {
    let root = fixture::root().id();
    let mark = format!("price_list:{root}:eu1:0");
    let started = |versions: std::ops::RangeInclusive<u64>, known: Option<(&str, u64)>| {
        let lists: Vec<_> = versions.map(|v| (decided(v, 0), true)).collect();
        let mut answers = priced_answers(&lists);
        answers.extend(known.map(|(name, version)| marked(name, version)));
        let (svc, sent) = priced(answers);
        let view = ready(tiers::view(&svc, T0));
        let sold = view.active(T0).map(|ladder| ladder.version);
        let kept = kept_mark(&sent.lock().unwrap().clone(), &mark);
        (sold, kept, view.problems.join(" "))
    };

    let (sold, kept, said) = started(1..=2, None);
    assert_eq!(sold, Some(2), "{said}");
    let kept = kept.expect("list 2 is kept");
    assert!(kept["args"].to_string().contains("\"2\""), "{kept}");
    let (sold, kept, said) = started(1..=2, Some((mark.as_str(), 2)));
    assert_eq!((sold, kept), (Some(2), None), "{said}");

    let (sold, kept, said) = started(1..=1, Some((mark.as_str(), 2)));
    assert_eq!((sold, kept.is_some()), (None, false), "{said}");
    assert!(said.contains("version 2 was taken before"), "{said}");
    assert!(said.contains("azctl prices apply"), "{said}");

    for other in [
        format!("price_list:{root}:eu1:7"),
        format!("price_list:{root}:us1:0"),
        format!("price_list:{}:eu1:0", fixture::root_of(2).id()),
    ] {
        let (sold, _, said) = started(1..=1, Some((other.as_str(), 2)));
        assert_eq!(sold, Some(1), "{other}: {said}");
    }
}

/// The hostile act: map key 0 was stolen, and the thief signs price list 3 with it. The operator replaces the key: lists 1 and 2 have the
/// signature of key 1, and list 3 is left out. The token server runs all the time. Two days later key 0 has ended, and list 3 with it,
/// although 3 is the highest number that the server has seen.
///
/// What the server remembers is still good for what it is there for: somebody deletes list 2, and then the row of key 1. The server goes
/// on with both and says what is missing.
#[test]
fn a_running_server_stops_selling_by_the_list_of_a_replaced_key() {
    const DAY: i64 = 86_400;
    let (old, new) = (operator_key(), fixture::map_key(1));
    let list = |key: &MapKey, version: u64| ladder_row_by(key, &decided(version, 0), true);
    let says = |lists: Vec<Row>, keys: Vec<Row>| {
        let mut answers = priced_answers(&[]);
        for (query, rows) in &mut answers {
            match *query {
                "from price_ladders" => rows.clone_from(&lists),
                "from map_keys" => rows.clone_from(&keys),
                _ => {}
            }
        }
        priced(answers).0
    };
    // the same server a while later: it remembers what it knew, and the database gives other answers
    let goes_on = |before: &Service<Scripted>, now: Service<Scripted>| {
        *now.state.lock().unwrap() = std::mem::take(&mut *before.state.lock().unwrap());
        now
    };
    let sold = |svc: &Service<Scripted>, now: i64| {
        let view = ready(tiers::view(svc, now));
        let mut versions: Vec<u64> = view.book.ladders.iter().map(|l| l.version).collect();
        versions.sort_unstable();
        assert!(view.signed.keys().eq(&versions), "{:?}", view.signed.keys());
        (versions, view.problems.join(" "))
    };
    let both = || vec![key_row(), key_row_of(&new, T0)];

    let svc = says((1..=3).map(|v| list(&old, v)).collect(), vec![key_row()]);
    assert_eq!(sold(&svc, T0).0, [1, 2, 3]);

    let lists = vec![list(&new, 1), list(&new, 2), list(&old, 3)];
    let svc = goes_on(&svc, says(lists, both()));
    let (versions, said) = sold(&svc, T0 + 2 * DAY);
    assert_eq!(versions, [1, 2], "{said}");
    assert!(!said.contains("rows were deleted"), "{said}");

    let svc = goes_on(&svc, says(vec![list(&new, 1)], both()));
    let (versions, said) = sold(&svc, T0 + 3 * DAY);
    assert_eq!(versions, [1, 2], "{said}");
    assert!(said.contains("version 2 was taken before"), "{said}");

    let lists = vec![list(&new, 1), list(&new, 2)];
    let svc = goes_on(&svc, says(lists, vec![key_row()]));
    let (versions, said) = sold(&svc, T0 + 4 * DAY);
    assert_eq!(versions, [1, 2], "{said}");
    assert!(said.contains("map key generation 1 was taken"), "{said}");
}

/// Whose word counts is the setting's, not the database's: with another root key, and with one that does not read, a signed ladder and
/// a signed map are worth nothing. A dev server without the setting believes the first key it sees; with a wrong one it does not.
#[test]
fn only_what_the_named_root_key_vouches_for_is_sold() {
    let sells = |map_root: tiers::MapRoot, dev: bool| {
        let (svc, _) = priced(priced_answers(&[(decided(1, 0), true)]));
        svc.cfg.lock().unwrap().dev = dev;
        let svc = svc.with_prices(PriceConfig {
            map_root,
            cluster: "eu1".into(),
        });
        let view = ready(tiers::view(&svc, T0));
        assert_eq!(
            view.map.is_some(),
            view.trusted,
            "the map counts with the prices"
        );
        assert_eq!(view.book.newest().is_some(), view.trusted);
        view.trusted
    };
    let (own, other) = (fixture::root().id(), fixture::root_of(2).id());
    assert_eq!(
        tiers::MapRoot::read(&format!(" {own}\n")),
        tiers::MapRoot::Named(own)
    );
    assert_eq!(tiers::MapRoot::read(" "), tiers::MapRoot::NotNamed);
    let typo = tiers::MapRoot::read(&own.to_string()[1..]);
    assert_eq!(typo, tiers::MapRoot::Unreadable);
    assert!(sells(tiers::MapRoot::Named(own), false) && sells(tiers::MapRoot::NotNamed, true));
    for (root, dev) in [
        (tiers::MapRoot::Named(other), false),
        (tiers::MapRoot::Named(other), true),
        (tiers::MapRoot::NotNamed, false),
        (typo, false),
        (typo, true),
    ] {
        assert!(!sells(root, dev), "{root:?} on a dev server: {dev}");
    }
}

#[test]
fn the_signed_ladder_is_what_the_tiers_and_a_checkout_show() {
    let (svc, sent) = priced(priced_answers(&[(decided(1, 0), true)]));
    let r = ready(svc.handle(get("/v1/tiers"), T0));
    let body = body_of(&r);
    assert_eq!(
        ids(&body["tiers"]),
        ["100GB", "200GB", "500GB", "1TB", "2TB", "5TB", "10TB", "20TB"],
        "{body}"
    );
    assert_eq!(body["tiers"][3]["price_cents_month"], 599, "{body}");
    assert_eq!(body["ladder"]["version"], 1, "{body}");
    // an app that knows the root key alone checks the prices with what came along
    let signed = STANDARD
        .decode(body["signed"].as_str().expect("signed prices"))
        .expect("base64");
    let signed = SignedPrices::from_bytes(&signed).expect("signed prices");
    let anchor = PriceAnchor {
        issuer: fixture::issuer(),
        lowest: 0,
    };
    let mut signers = Signers::new(&anchor, None, &signed.keys);
    let list = signed.lists.first().expect("the list on sale");
    let read: azlin_contract::PriceLadder = serde_json::from_str(&list.body).expect("a ladder");
    assert_eq!(read.version, 1);
    let checked = signers.check(list.key_gen, &read.canonical(), &list.sig, T0);
    assert_eq!(checked, Ok(()));
    let r = ready(svc.handle(checkout("1TB", 12, shown(1, 5999, "EUR"), None), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["amount_cents"], 5999, "{body}");
    assert_eq!(body["ladder_version"], 1, "{body}");
    let sent = sent.lock().unwrap().clone();
    let insert = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("insert into checkouts")
        })
        .expect("the checkout is stored");
    assert!(
        insert["sql"]
            .as_str()
            .unwrap_or("")
            .contains("ladder_version"),
        "{insert}"
    );
}

/// The buyer read a price, and the operator put another list on sale before he pressed the button. An order that names another list,
/// another amount, another currency or no price at all is refused with the price now, and no order is made: no row, no lock taken, no
/// provider asked. The same for a renewal that costs more than its buyer was shown, or that names the price of a list.
#[test]
fn an_order_with_another_list_amount_or_currency_is_refused() {
    let (key, hash) = crate::payments::new_issue_key();
    // list 1 sold 1 TB for EUR 59.99 a year, list 2 sells it for EUR 69.99; the lock of ck_old holds the price of list 1
    let shop = || {
        let v2 = with_price(decided(2, T0 - 86_400), "1TB", 699, 6999);
        let earlier: Row = vec![
            ("id", json!("ck_old")),
            ("tier", json!("1TB")),
            ("status", json!("approved")),
            ("ladder_version", json!(1)),
            ("issue_key_hash", json!(hash)),
            ("renewed_by", Value::Null),
        ];
        let mut answers = priced_answers(&[(decided(1, 0), true), (v2, true)]);
        answers.push(("renewed_by from checkouts where id", vec![earlier]));
        priced(answers)
    };
    let asked = |price: Value, renews: Option<(&str, &str)>| {
        let (svc, sent) = shop();
        let r = ready(svc.handle(checkout("1TB", 12, price, renews), T0));
        let written = sent.lock().unwrap().iter().any(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            sql.starts_with("insert into checkouts") || sql.starts_with("update checkouts")
        });
        let body = body_of(&r);
        (
            r.status,
            body["error"].clone(),
            body["now"].clone(),
            written,
        )
    };
    let lock = Some(("ck_old", key.as_str()));
    let refused = |now: u64| {
        let now = json!({"amount": now, "currency": "EUR"});
        (409, json!("price_changed"), now, false)
    };

    let taken = asked(shown(2, 6999, "EUR"), None);
    assert_eq!((taken.0, taken.3), (201, true), "{taken:?}");
    for (price, why) in [
        (shown(1, 5999, "EUR"), "the list before, at its own price"),
        (shown(1, 6999, "EUR"), "another list"),
        (shown(2, 6998, "EUR"), "another amount"),
        (shown(2, 6999, "PLN"), "another currency"),
        (at_most(6999, "EUR"), "a new order has no price lock"),
        (Value::Null, "no price"),
    ] {
        assert_eq!(asked(price, None), refused(6999), "{why}");
    }

    let taken = asked(at_most(5999, "EUR"), lock);
    assert_eq!((taken.0, taken.3), (201, true), "{taken:?}");
    for (price, why) in [
        (at_most(5998, "EUR"), "more than he was shown"),
        (at_most(5999, "PLN"), "another currency"),
        (shown(1, 5999, "EUR"), "the price of a list"),
        (Value::Null, "no price"),
    ] {
        assert_eq!(asked(price, lock), refused(5999), "{why}");
    }

    // what does not read as a price is a fault of the program that sent it
    let odd = asked(json!({"of": "list", "list": 2}), None);
    assert_eq!((odd.0, odd.1, odd.3), (400, json!("bad_request"), false));
}

#[test]
fn a_renewal_keeps_the_price_of_the_version_its_checkout_locked() {
    let (key, hash) = crate::payments::new_issue_key();
    let earlier: Row = vec![
        ("id", json!("ck_old")),
        ("tier", json!("1TB")),
        ("status", json!("approved")),
        ("ladder_version", json!(1)),
        ("issue_key_hash", json!(hash)),
        ("renewed_by", Value::Null),
    ];
    let v2 = with_price(decided(2, T0 - 86_400), "1TB", 699, 6999);
    let mut answers = priced_answers(&[(decided(1, 0), true), (v2, true)]);
    answers.push(("renewed_by from checkouts where id", vec![earlier]));
    let (svc, _) = priced(answers);
    let new = ready(svc.handle(checkout("1TB", 12, shown(2, 6999, "EUR"), None), T0));
    assert_eq!(body_of(&new)["amount_cents"], 6999, "a new customer");
    let most = || at_most(5999, "EUR");
    let r = ready(svc.handle(checkout("1TB", 12, most(), Some(("ck_old", &key))), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["amount_cents"], 5999, "the locked price: {body}");
    assert_eq!(body["ladder_version"], 1, "{body}");
    let wrong = ready(svc.handle(
        checkout("1TB", 12, most(), Some(("ck_old", "not-the-key"))),
        T0,
    ));
    assert_eq!(wrong.status, 403, "{}", body_of(&wrong));
}

#[test]
fn a_tier_whose_full_quota_no_longer_fits_is_closed_with_a_waitlist() {
    let mut answers = priced_answers(&[(decided(1, 0), true)]);
    answers.push(sold("1TB", 110, 110 * TB));
    let (svc, sent) = priced(answers);
    let r = ready(svc.handle(get("/v1/tiers"), T0));
    let body = body_of(&r);
    let open = ids(&body["tiers"]);
    assert!(open.contains(&"10TB".to_string()), "{body}");
    assert!(!open.contains(&"20TB".to_string()), "{body}");
    let closed = body["unavailable"].as_array().cloned().unwrap_or_default();
    let twenty = closed
        .iter()
        .find(|t| t["id"] == "20TB")
        .expect("20TB is listed as unavailable");
    assert_eq!(twenty["reason"], "temporarily_unavailable", "{body}");
    assert_eq!(twenty["waitlist"], true, "{body}");
    // it is closed for whatever price the order names, so its buyer reads of the waitlist and not of a price
    let r = ready(svc.handle(checkout("20TB", 12, shown(1, 1, "EUR"), None), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 409, "{body}");
    assert_eq!(body["error"], "tier_unavailable", "{body}");
    assert_eq!(body["waitlist"], true, "{body}");
    let sent = sent.lock().unwrap().clone();
    let demand = sent.iter().any(|s| {
        s["sql"]
            .as_str()
            .unwrap_or("")
            .contains("capacity_refusals")
    });
    assert!(demand, "the refusal is counted as demand");
}

#[test]
fn the_growth_alert_fires_in_the_capacity_status() {
    let mut answers = priced_answers(&[(decided(1, 0), true)]);
    answers.push(sold("1TB", 90, 90 * TB));
    let (svc, sent) = priced(answers);
    ready(tiers::report(&svc, T0));
    let sent = sent.lock().unwrap().clone();
    let status = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("into capacity_status")
        })
        .expect("the capacity status is written");
    assert_eq!(
        status["args"][2],
        json!({"type": "integer", "value": "1"}),
        "growth: {status}"
    );
    let body: Value = serde_json::from_str(status["args"][1]["value"].as_str().unwrap_or("{}"))
        .unwrap_or_default();
    assert_eq!(body["used_permille"], 703, "{body}");
}

#[test]
fn a_renewal_gets_its_period_tokens_without_a_new_drive() {
    let (_, public) = azlin_proto::claim::generate();
    let checkout: Row = vec![
        ("id", json!("ck_new")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(12)),
        ("amount_cents", json!(5999)),
        ("mandate_ref", Value::Null),
        ("renews", json!("ck_old")),
        (
            "claim_key",
            json!(crate::claim_key_tests::row("ck_new", &public)),
        ),
    ];
    let (svc, sent) = priced(vec![("from checkouts where id", vec![checkout])]);
    let done = ready(crate::payments::approve(&svc, "ck_new", T0));
    assert!(done.is_ok(), "{done:?}");
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        !sql.iter().any(|s| s.contains("drive_pool")),
        "no pool drive: {sql:#?}"
    );
    assert!(
        sql.iter().any(|s| s.contains("into signup_handoff")),
        "{sql:#?}"
    );
}

/// A voucher of whole months is worth 30 days a month on any tier, so redeeming it needs no
/// price: a token server that cannot read a ladder still honours it. A voucher of an amount is
/// worth what the tier costs, so without a price it is refused and stays unredeemed.
#[test]
fn a_voucher_of_whole_months_redeems_without_a_price_and_one_of_an_amount_waits_for_it() {
    use crate::drives::pending_tests::{call, rows, T};
    let voucher = |months: i64, value_cents: i64| -> Row {
        vec![
            ("tier", json!(null)),
            ("months", json!(months)),
            ("value_cents", json!(value_cents)),
            ("redeemed", json!(0)),
            ("voided", json!(0)),
        ]
    };
    let body = json!({"code": azlin_proto::voucher::generate(), "drive_id": "d_x"}).to_string();
    let mut answers = rows("owner", false);
    answers.push(("from vouchers where code_hash", vec![voucher(1, 0)]));
    let (svc, _, sent) = scripted_sent(answers);
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        sql.iter()
            .any(|s| s
                .contains("update drives set tier = ?, quota_bytes = ?, status = ?, period_until")),
        "{sql:#?}"
    );
    let mut answers = rows("owner", false);
    answers.push(("from vouchers where code_hash", vec![voucher(0, 500)]));
    let (svc, _, sent) = scripted_sent(answers);
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "no_price_ladder");
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        !sql.iter().any(|s| s.contains("update vouchers")),
        "not redeemed: {sql:#?}"
    );
}

/// The sealed sign-up of a checkout without a drive, opened with its claim secret.
fn opened_signup(sent: &[Value], checkout_id: &str, secret: &[u8; 32]) -> Value {
    let handoff = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("into signup_handoff")
        })
        .expect("the sign-up is handed over");
    let sealed = handoff["args"][1]["value"].as_str().expect("sealed");
    let plain = azlin_proto::claim::open(
        secret,
        checkout_id,
        &crate::claim_key_tests::sealed(checkout_id, sealed),
    )
    .expect("opens");
    serde_json::from_slice(&plain).expect("JSON")
}

/// AD-02: a drive without a kept lock (or a change of its tier) buys period tokens only: no
/// pool drive, the sign-up says so (`grant`), and the app claims its months for its drive.
#[test]
fn a_tokens_only_checkout_gets_its_period_tokens_without_a_new_drive() {
    let (secret, public) = azlin_proto::claim::generate();
    let checkout: Row = vec![
        ("id", json!("ck_tok")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(1)),
        ("amount_cents", json!(599)),
        ("mandate_ref", Value::Null),
        ("renews", Value::Null),
        ("tokens_only", json!(1)),
        ("recurring", json!(0)),
        (
            "claim_key",
            json!(crate::claim_key_tests::row("ck_tok", &public)),
        ),
    ];
    let (svc, sent) = priced(vec![("from checkouts where id", vec![checkout])]);
    let done = ready(crate::payments::approve(&svc, "ck_tok", T0));
    assert!(done.is_ok(), "{done:?}");
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        !sql.iter().any(|s| s.contains("drive_pool")),
        "no pool drive: {sql:#?}"
    );
    let signup: azlin_contract::RenewalSignup =
        serde_json::from_value(opened_signup(&sent, "ck_tok", &secret)).expect("a renewal's");
    assert_eq!(signup.renewal_of, None);
    assert_eq!(signup.grant, azlin_contract::GrantKind::PeriodTokens);
    assert_eq!(
        (signup.tier.as_str(), signup.period_tokens.months),
        ("1TB", 1)
    );
}

/// R1: a monthly plan's sign-up says it is one, so the app keeps its issue key for the months
/// each payment adds.
#[test]
fn a_monthly_plans_signup_says_it_recurs() {
    let (secret, public) = azlin_proto::claim::generate();
    let checkout: Row = vec![
        ("id", json!("ck_plan")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(1)),
        ("amount_cents", json!(599)),
        ("mandate_ref", Value::Null),
        ("renews", json!("ck_old")),
        ("recurring", json!(1)),
        (
            "claim_key",
            json!(crate::claim_key_tests::row("ck_plan", &public)),
        ),
    ];
    let (svc, sent) = priced(vec![("from checkouts where id", vec![checkout])]);
    assert!(ready(crate::payments::approve(&svc, "ck_plan", T0)).is_ok());
    let sent = sent.lock().unwrap().clone();
    let signup = opened_signup(&sent, "ck_plan", &secret);
    assert_eq!(signup["period_tokens"]["recurring"], true, "{signup}");
    assert_eq!(signup["grant"], "period_tokens", "{signup}");
    assert_eq!(signup["renewal_of"], "ck_old", "{signup}");
}

/// A tokens-only order is kept as one: its approval makes no drive.
#[test]
fn a_tokens_only_order_is_stored_as_one() {
    let (svc, sent) = priced(priced_answers(&[(decided(1, 0), true)]));
    let (_, public) = azlin_proto::claim::generate();
    let body = json!({
        "tier": "1TB", "method": "sepa", "months": 1, "country": "DE",
        "shown": shown(1, 599, "EUR"),
        "claim_key": azlin_proto::b64(&public), "grant": "period_tokens", "upgrade": false,
    });
    let r = ready(svc.handle(post("/v1/checkout", &body.to_string()), T0));
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let insert = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("insert into checkouts")
        })
        .expect("the checkout is stored");
    let sql = insert["sql"].as_str().unwrap_or("");
    assert!(sql.contains("tokens_only"), "{sql}");
    assert_eq!(
        insert["args"]
            .as_array()
            // the last one is the seal of the order
            .and_then(|a| a.iter().rev().nth(1))
            .map(|v| v["value"].clone()),
        Some(json!("1")),
        "{insert}"
    );
}

/// TESTREVIEW27 (price_tests.rs:379, payments.rs:1879; ARCH27 K8-12): an amount voucher on a
/// drive buys its worth in the drive's tier, read in euros (the voucher's currency): a monthly
/// price, a twelfth of the year for a tier sold only yearly, and never a price in another
/// currency, where the euros bought a quarter of their worth (EUR 10 against PLN 6.49).
#[test]
fn an_amount_voucher_buys_its_worth_in_the_drives_tier_in_euros() {
    use crate::drives::pending_tests::{call, rows, T};
    let body = json!({"code": azlin_proto::voucher::generate(), "drive_id": "d_x"}).to_string();
    let redeem_on = |ladders: &[(Ladder, bool)]| -> (u16, Value, Vec<String>) {
        let mut answers = rows("owner", false);
        let voucher: Row = vec![
            ("tier", json!(null)),
            ("months", json!(0)),
            ("value_cents", json!(1000)),
            ("redeemed", json!(0)),
            ("voided", json!(0)),
        ];
        answers.push(("from vouchers where code_hash", vec![voucher]));
        answers.extend(priced_answers(ladders));
        let (svc, sent) = priced(answers);
        let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
        let sql = sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|s| s["sql"].as_str().map(String::from))
            .collect();
        (r.status, body_of(&r), sql)
    };
    let redeem = |ladder: Ladder| redeem_on(&[(ladder, true)]);
    // EUR 10 on 100GB at EUR 1.49 a month: 1000 x 30 / 149 = 201 days
    let monthly = with_price(decided(1, 0), "100GB", 149, 1490);
    let monthly_v1 = monthly.clone();
    let (status, answer, sql) = redeem(monthly.clone());
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["days_added"], 201, "{answer}");
    assert!(sql.iter().any(|s| s.contains("update vouchers")));
    // sold only yearly at EUR 14.99: a month is 1499 / 12 = 124 cents, so 241 days
    let mut yearly = with_price(decided(1, 0), "100GB", 0, 1499);
    if let Some(t) = yearly.tiers.iter_mut().find(|t| t.id == "100GB") {
        t.yearly_only = true;
    }
    let (status, answer, _) = redeem(yearly);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["days_added"], 241, "{answer}");
    // a ladder in zloty only: the euros are never divided by zloty; the voucher stays unspent
    let mut zloty = monthly;
    zloty.currency = "PLN".into();
    for t in zloty.tiers.iter_mut() {
        let p = t.price("EUR").cloned();
        t.prices.clear();
        if let Some(p) = p {
            t.prices.insert(
                "PLN".into(),
                TierPrice {
                    month_cents: p.month_cents * 435 / 100,
                    year_cents: p.year_cents * 435 / 100,
                },
            );
        }
    }
    let (status, answer, sql) = redeem(zloty);
    assert_eq!(
        (status, answer["error"].as_str()),
        (503, Some("no_price_ladder")),
        "{answer}"
    );
    assert!(
        !sql.iter().any(|s| s.contains("update vouchers")),
        "not spent: {sql:#?}"
    );
    // TESTREVIEW27 price_tests.rs:383 (`tier_anywhere`): the drive's tier is no longer sold - the
    // active ladder (version 2) dropped it - and its worth is still read from the signed ladder
    // that sold it (version 1): 201 days, the voucher spent
    let mut dropped = with_price(decided(2, 0), "100GB", 149, 1490);
    dropped.tiers.retain(|t| t.id != "100GB");
    assert!(
        !dropped.tiers.is_empty(),
        "the active ladder sells other tiers"
    );
    let (status, answer, sql) = redeem_on(&[(monthly_v1, true), (dropped, true)]);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["days_added"], 201, "{answer}");
    assert!(sql.iter().any(|s| s.contains("update vouchers")));
}

#[test]
fn a_voucher_of_an_absurd_value_never_overflows_its_days() {
    use crate::payments::{voucher_days, VOUCHER_DAYS_MAX};
    assert_eq!(voucher_days(0, i64::MAX, 1), VOUCHER_DAYS_MAX);
    assert_eq!(voucher_days(i64::MAX, i64::MAX, 1), VOUCHER_DAYS_MAX);
    assert!(VOUCHER_DAYS_MAX.secs().to_i64() < i64::MAX / 2);
    assert_eq!(voucher_days(2, 0, 0).get(), 60);
    assert_eq!(
        voucher_days(0, 1000, 599).get(),
        50,
        "EUR 10 on 1TB at 5.99"
    );
    // a negative month count adds nothing, never a negative period
    assert_eq!(voucher_days(-5, 0, 599).get(), 0);
}

/// TESTREVIEW27 (tiers.rs:222): the pool's ready slots are drives made ahead and sold to nobody:
/// they come off the sold quota, whatever case or spacing the tier ids were written in, and a
/// tier never goes below nothing sold.
#[test]
fn the_pools_ready_slots_are_not_sold_quota() {
    use azlin_proto::hrana::{Rows, Value as V};
    let rows = |cols: &[&str], rows: Vec<Vec<V>>| Rows {
        cols: cols.iter().map(|c| c.to_string()).collect(),
        rows,
        affected_rows: 0,
        last_insert_rowid: None,
    };
    let tb = 1_000_000_000_000i64;
    let drives = rows(
        &["tier", "n", "q"],
        vec![
            vec![V::Text("1TB".into()), V::Integer(10), V::Integer(10 * tb)],
            vec![
                V::Text("100GB".into()),
                V::Integer(2),
                V::Integer(2 * tb / 10),
            ],
        ],
    );
    let pool = rows(
        &["tier", "n"],
        vec![
            vec![V::Text("1tb".into()), V::Integer(4)],
            vec![V::Text(" 100 GB".into()), V::Integer(5)],
        ],
    );
    // two accounts of a storage come on top: each takes the size of its plan, and none of them is a drive of the pool
    let accounts = rows(
        &["tier", "n"],
        vec![vec![V::Text("100gb".into()), V::Integer(2)]],
    );
    let (sold, slots) = tiers::sold_from(&tiers::SoldRows {
        drives,
        pool,
        accounts,
    });
    let one = &sold.tiers["1TB"];
    assert_eq!((one.drives, one.quota_bytes), (6, 6 * TB));
    let small = &sold.tiers["100GB"];
    assert_eq!(
        (small.drives, small.quota_bytes),
        (2, 2 * TB / 10),
        "more ready slots than drives: no drive is sold, never below"
    );
    assert_eq!(slots.get("1TB"), Some(&4));
    assert_eq!(slots.get("100GB"), Some(&5));
    assert_eq!(sold.total(), 6 * TB + 2 * TB / 10);
}

/// RED when the shop sells more storage than there is, because it counts drives alone and not the accounts of a storage.
#[test]
fn paid_accounts_fill_the_cluster_like_drives() {
    let open = |accounts: u64| {
        let mut answers = priced_answers(&[(decided(1, 0), true)]);
        let row: Row = vec![("tier", json!("1TB")), ("n", json!(accounts))];
        answers.push(("from paid_accounts", vec![row]));
        let (svc, _) = priced(answers);
        let body = body_of(&ready(svc.handle(get("/v1/tiers"), T0)));
        ids(&body["tiers"]).contains(&"20TB".to_string())
    };
    assert!(open(1));
    assert!(!open(110), "20 TB more do not fit beside 110 TB");
}

/// An account that nobody pays for any more keeps its place until it is locked: its owner can pay on the last day and write again.
#[test]
fn an_account_counts_until_it_is_locked() {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    let today = T0.div_euclid(86_400);
    let lock = azlin_contract::LOCK_AFTER_SECS / 86_400;
    for (account, tier, until) in [
        ("0a", "'1TB'", (today + 30).to_string()),
        ("0b", "'1TB'", (today - lock + 1).to_string()),
        ("0c", "'1TB'", (today - lock).to_string()),
        // paid for without an end
        ("0d", "'1TB'", "null".to_string()),
        // a refund that came before its payment: there is a row, and nothing is paid
        ("0e", "null", "null".to_string()),
    ] {
        db.exec(&format!(
            "insert into paid_accounts(account, rev, tier, period_until, version, handed_over, seen, pending, mac) values('{account}', 1, {tier}, {until}, 1, 0, '', '', 'm')"
        ));
    }
    let (sold, _) = ready(tiers::sold_in(&svc.dbs.accounts, T0)).expect("a read");
    let one = &sold.tiers["1TB"];
    assert_eq!((one.drives, one.quota_bytes), (3, 3 * TB));
    assert_eq!(sold.total(), 3 * TB);
}

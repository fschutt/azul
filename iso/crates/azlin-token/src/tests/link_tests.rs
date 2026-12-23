//! Links that last longer than a signed address, on Turso's SQL (`tests/sqlite_db.rs`): the ticket opens the list and
//! the objects it has passes for, and everything else is one refusal.

use serde_json::{json, Value as J};

use super::*;
use crate::drives::pending_tests::{body_of, call, T};
use crate::races_sqlite_tests::{master, paid_drive};
use crate::sqlite_db::{seed_second_drive, Sqlite};
use crate::tests::ready;

const DAY: i64 = 86_400;
const LIST: &str = "0123456789abcdef0123456789abcdef";
const OBJECT: &str = "data/ab/abcdefabcdefabcdefabcdefabcdefab";

type Server = Service<Sqlite>;

fn key(svc: &Server, body: J) -> String {
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/keys", &body.to_string()), T));
    assert_eq!(r.status, 201, "{}", body_of(&r));
    body_of(&r)["access_key_id"].as_str().unwrap().into()
}

fn ask(svc: &Server, body: J) -> Response {
    ready(svc.handle(call("POST", "/v1/drives/d_x/links", &body.to_string()), T))
}

/// The ticket of a link of 30 days, the key of its passes and the id of its access key.
fn link(svc: &Server) -> (String, [u8; 32], String) {
    let key = key(svc, json!({"perms": "ro", "expires_days": 30}));
    let r = ask(svc, json!({"key": key, "list": LIST, "ends": T + 30 * DAY}));
    let made = body_of(&r);
    assert_eq!(r.status, 201, "{made}");
    assert!(!made["ticket"].as_str().unwrap().contains("owner"), "no name of a device in a link");
    let pass_key = b64url_decode(made["pass_key"].as_str().unwrap()).unwrap();
    (made["ticket"].as_str().unwrap().into(), pass_key.try_into().unwrap(), key)
}

/// A stranger: no token, only the link.
fn stranger(svc: &Server, method: &str, path: &str, body: &str, now: i64) -> Response {
    let mut req = call(method, path, body);
    req.headers.clear();
    ready(svc.handle(req, now))
}

fn pair(key: &[u8; 32], object: &str) -> J {
    json!([object, b64url(&pass_of(key, object))])
}

fn wants(pairs: &[J]) -> String {
    json!({ "objects": pairs }).to_string()
}

fn readable(r: &Response) -> bool {
    r.headers.iter().any(|(name, value)| name == "access-control-allow-origin" && value == "*")
}

/// The refusal every wrong try gets, to the byte.
fn is_gone(r: &Response, what: &str) {
    assert_eq!((r.status, r.body.clone()), (404, gone().body), "{what}: {}", body_of(r));
    assert!(readable(r), "{what}: the page tells it from no connection");
}

#[test]
fn a_link_opens_its_list_and_the_objects_it_has_passes_for() {
    let (svc, _db) = paid_drive();
    let (ticket, passes, key) = link(&svc);
    let r = stranger(&svc, "GET", &format!("/l/{ticket}"), "", T + 20 * DAY);
    let said = body_of(&r);
    assert_eq!((r.status, readable(&r)), (200, true), "{said}");
    let list = said["list"].as_str().unwrap();
    assert!(list.starts_with(&format!("http://127.0.0.1:9000/d-x/.azlin/shares/{LIST}.azs?")), "{list}");
    assert!(list.contains("X-Amz-Expires=900&") && list.contains("X-Amz-Signature="), "{list}");
    assert_eq!(said["secs"], 900);
    // It is signed for the link alone, with a right that only reads.
    let token = list.split("X-Amz-Security-Token=").nth(1).unwrap().split('&').next().unwrap();
    let payload = b64url_decode(token.split('.').nth(1).unwrap()).unwrap();
    let member = format!("link:{key}");
    assert!(payload.windows(member.len()).any(|w| w == member.as_bytes()));

    let other = "data/cd/cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
    let body = wants(&[pair(&passes, OBJECT), pair(&passes, other)]);
    let r = stranger(&svc, "POST", &format!("/l/{ticket}/objects"), &body, T + 20 * DAY);
    let said = body_of(&r);
    assert_eq!((r.status, readable(&r)), (200, true), "{said}");
    for (at, object) in [OBJECT, other].iter().enumerate() {
        assert!(said["addresses"][at].as_str().unwrap().starts_with(&format!("http://127.0.0.1:9000/d-x/{object}?")));
    }
    // An address does not outlive the link.
    let said = body_of(&stranger(&svc, "GET", &format!("/l/{ticket}"), "", T + 30 * DAY - 60));
    assert!(said["list"].as_str().unwrap().contains("X-Amz-Expires=60&"), "{said}");
    assert_eq!(said["secs"], 60);
}

/// Whoever has a ticket learns nothing from a try that is wrong.
#[test]
fn everything_else_is_one_refusal() {
    let (svc, _db) = paid_drive();
    let (ticket, passes, _) = link(&svc);
    let path = format!("/l/{ticket}");
    is_gone(&stranger(&svc, "GET", &path, "", T + 30 * DAY), "over");
    let parts: Vec<&str> = ticket.split('.').collect();
    for at in 0..parts.len() {
        let mut other = parts.clone();
        let changed = match at {
            0 => "d_y".to_string(),
            2 => "f".repeat(32),
            3 => (T + 300 * DAY).to_string(),
            _ => parts[at].chars().rev().collect(),
        };
        other[at] = &changed;
        is_gone(&stranger(&svc, "GET", &format!("/l/{}", other.join(".")), "", T), &format!("part {at} changed"));
    }
    for made_up in ["x", "....", "d_x.AZK.0.0.", &format!("{ticket}."), &format!("{ticket}.x"), &"a.".repeat(4000)] {
        is_gone(&stranger(&svc, "GET", &format!("/l/{made_up}"), "", T), made_up.get(..20).unwrap_or(made_up));
    }
    // The end written another way is another ticket.
    let spelled = ticket.replacen(&format!(".{}.", T + 30 * DAY), &format!(".+{}.", T + 30 * DAY), 1);
    assert_ne!(spelled, ticket);
    is_gone(&stranger(&svc, "GET", &format!("/l/{spelled}"), "", T), "a number with a sign");

    let objects = format!("{path}/objects");
    let (second, foreign, _) = link(&svc);
    assert_ne!(second, ticket);
    let good = pair(&passes, OBJECT);
    let cases = [
        ("no pass", wants(&[json!([OBJECT, ""])])),
        ("the pass of another link", wants(&[pair(&foreign, OBJECT)])),
        ("the pass of another object", wants(&[json!([OBJECT, pair(&passes, "data/ab/x")[1]])])),
        ("one wrong among good ones", wants(&[good.clone(), pair(&foreign, OBJECT)])),
        ("an object that is none of the content", wants(&[pair(&passes, ".azlin/index")])),
        ("a path that climbs", wants(&[pair(&passes, "data/../.azlin/index")])),
        ("a name that needs encoding", wants(&[pair(&passes, "data/a?b")])),
        ("nothing", wants(&[])),
        ("too many", wants(&vec![good; OBJECTS_MAX + 1])),
        ("no JSON", "{".into()),
        ("not a list", "{\"objects\": 7}".into()),
    ];
    for (what, body) in cases {
        is_gone(&stranger(&svc, "POST", &objects, &body, T), what);
    }
    let full = wants(&vec![pair(&passes, OBJECT); OBJECTS_MAX]);
    assert_eq!(stranger(&svc, "POST", &objects, &full, T).status, 200);
}

/// The key's row is the state of the link: Stop, a lockdown, a ban.
#[test]
fn a_link_ends_with_its_key_its_drive_and_a_lockdown() {
    let opens = |svc: &Server, ticket: &str, at: i64| stranger(svc, "GET", &format!("/l/{ticket}"), "", at);
    let (svc, db) = paid_drive();
    let ((ticket, passes, key), (other, ..)) = (link(&svc), link(&svc));
    assert_eq!(opens(&svc, &ticket, T).status, 200);
    let stop = || ready(svc.handle(call("DELETE", &format!("/v1/drives/d_x/keys/{key}"), ""), T));
    assert_eq!(stop().status, 200);
    is_gone(&opens(&svc, &ticket, T), "stopped");
    let body = wants(&[pair(&passes, OBJECT)]);
    is_gone(&stranger(&svc, "POST", &format!("/l/{ticket}/objects"), &body, T), "the objects of a stopped link");
    // The addresses that were signed before are for the link as a member: a signed row ends them on the nodes.
    let rows = || db.count(&format!("from revocations where drive = 'd_x' and member = 'link:{key}'"));
    assert_eq!((rows(), stop().status, rows()), (1, 200, 1), "and it is written once");
    // The row could not be written: stopping it again does it.
    db.exec(&format!("delete from revocations where member = 'link:{key}'"));
    assert_eq!((stop().status, rows()), (200, 1));
    assert_eq!(opens(&svc, &other, T).status, 200, "the other link goes on");
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    is_gone(&opens(&svc, &other, T), "locked down");

    let (svc, db) = paid_drive();
    let (ticket, ..) = link(&svc);
    let until = T + 100;
    let mac = rowsig::row_mac(&master(), &rowsig::ban_msg("d_x", "spam", until));
    db.exec(&format!("update drives set ban_reason = 'spam', ban_until = {until}, ban_mac = '{mac}' where id = 'd_x'"));
    is_gone(&opens(&svc, &ticket, T), "banned: the storage refuses the addresses in the grace too");
    is_gone(&opens(&svc, &ticket, until), "the grace is over");
}

/// What a device kept of a link that it made, or asked for again, opens nothing once the device is no longer one of the drive.
#[test]
fn a_link_ends_with_the_device_that_made_it() {
    for gone in [
        format!("update drive_members set removed_at = {T} where drive = 'd_x' and member = 'owner'"),
        format!("update drive_tokens set revoked_at = {T}, revoked_reason = 'reuse' where drive = 'd_x' and member = 'owner'"),
        // removed, and another device was invited under its name
        "update drive_tokens set family = 'another' where drive = 'd_x' and member = 'owner'".to_string(),
    ] {
        let (svc, db) = paid_drive();
        let (ticket, passes, _) = link(&svc);
        assert_eq!(stranger(&svc, "GET", &format!("/l/{ticket}"), "", T).status, 200);
        db.exec(&gone);
        is_gone(&stranger(&svc, "GET", &format!("/l/{ticket}"), "", T), &gone);
        let body = wants(&[pair(&passes, OBJECT)]);
        is_gone(&stranger(&svc, "POST", &format!("/l/{ticket}/objects"), &body, T), &gone);
    }
    let of = |family: &str| mark_of(&master(), "d_x", family);
    assert!(of("f1") != of("f2") && of("f1") != mark_of(&master(), "d_y", "f1"));
}

/// A year is longer than a generation of the token master counts: a ticket is good as long as this server holds the one that made it.
#[test]
fn a_rotation_of_the_token_master_ends_no_link() {
    let (svc, db) = paid_drive();
    let (ticket, passes, key) = link(&svc);
    // The first generation stopped counting a day and a half ago.
    let (old, new, generations) = crate::control_tests::rotated(2 * DAY);
    for g in &generations {
        let vouch = g.vouch.as_deref().map_or("null".into(), |v| format!("'{v}'"));
        let by = g.vouched_by.map_or("null".into(), |v| v.to_string());
        db.exec(&format!(
            "insert into master_generations(gen, pubkey, vouched_by, vouch, activated_at, created_at) values({}, '{}', {by}, {vouch}, {}, {})",
            g.gen, g.pubkey, g.activated_at, g.activated_at
        ));
    }
    svc.cfg.lock().unwrap().token_masters = vec![new.entry().into(), old.entry().into()];
    // What the rotation signs again: the block, and the key of the link.
    let rows = ready(svc.dbs.ctl.query("select * from blocks where id = 1", vec![])).unwrap();
    let block = azlin_proto::control::rows::row_block(rows.first().unwrap());
    db.exec(&format!("update blocks set sig = '{}' where id = 1", new.sign_row(&rowsig::block_msg(&block))));
    let opens = || stranger(&svc, "GET", &format!("/l/{ticket}"), "", T);
    is_gone(&opens(), "the row of the key is signed by a generation that no longer counts");
    let rows = ready(svc.dbs.ctl.query("select * from access_keys where id = ?", args![key.clone()])).unwrap();
    let row = rows.first().unwrap();
    let (bucket, perms, sealed) = (row.str("bucket"), row.str("perms"), row.str("secret_sealed"));
    let fields = AccessKeyFields {
        id: &key,
        bucket: &bucket,
        perms: &perms,
        created_at: row.i64("created_at"),
        expires_at: row.i64("expires_at"),
        secret_sealed: &sealed,
    };
    let sig = new.sign_row(&access_key_message(&fields));
    db.exec(&format!("update access_keys set sig = '{sig}' where id = '{key}'"));
    assert_eq!(opens().status, 200, "{}", body_of(&opens()));
    let body = wants(&[pair(&passes, OBJECT)]);
    assert_eq!(stranger(&svc, "POST", &format!("/l/{ticket}/objects"), &body, T).status, 200, "its passes are those of before");
    // A server that was not given the old one cannot know the ticket.
    svc.cfg.lock().unwrap().token_masters = vec![new.entry().into()];
    is_gone(&opens(), "no master that made it");
}

/// Once there are generations a row that no master signed is no key: whoever writes the database makes no link.
#[test]
fn a_planted_key_opens_nothing() {
    let (svc, db) = paid_drive();
    let (ticket, _, key) = link(&svc);
    db.exec(&format!(
        "insert into master_generations(gen, pubkey, activated_at, created_at) values(0, '{}', 1, 1)",
        master().public_b64()
    ));
    // The block of this world has no signature, and from now on the server wants one.
    let rows = ready(svc.dbs.ctl.query("select * from blocks where id = 1", vec![])).unwrap();
    let block = azlin_proto::control::rows::row_block(rows.first().unwrap());
    let sig = master().sign_row(&rowsig::block_msg(&block));
    db.exec(&format!("update blocks set sig = '{sig}' where id = 1"));
    let opens = || stranger(&svc, "GET", &format!("/l/{ticket}"), "", T);
    assert_eq!(opens().status, 200, "the key was signed when it was made");
    db.exec(&format!("update access_keys set expires_at = expires_at + 1 where id = '{key}'"));
    is_gone(&opens(), "a row that was changed");
}

#[test]
fn a_ticket_is_made_for_a_key_that_only_reads_and_not_past_its_end() {
    let (svc, db) = paid_drive();
    let reads = key(&svc, json!({"perms": "ro", "expires_days": 30}));
    let good = json!({"key": reads, "list": LIST, "ends": T + 30 * DAY});
    assert_eq!(ask(&svc, good.clone()).status, 201);
    let with = |name: &str, value: J| {
        let mut body = good.clone();
        body[name] = value;
        ask(&svc, body)
    };
    for (what, r, status) in [
        ("past the end of the key", with("ends", json!(T + 30 * DAY + 1)), 400),
        ("over already", with("ends", json!(T)), 400),
        ("no end", with("ends", J::Null), 400),
        ("no list", with("list", json!("../x")), 400),
        ("a list in capitals", with("list", json!(LIST.to_uppercase())), 400),
        ("a key that is none", with("key", json!("AZKNONE")), 404),
        ("a key that writes", with("key", json!(key(&svc, json!({"perms": "rw"})))), 400),
        ("a key that only adds", with("key", json!(key(&svc, json!({"perms": "wo"})))), 400),
        ("a key of one folder", with("key", json!(key(&svc, json!({"perms": "ro", "prefix": "docs"})))), 400),
    ] {
        assert_eq!(r.status, status, "{what}: {}", body_of(&r));
    }
    // A key of another drive is none of this one.
    seed_second_drive(&db, "active", T + 30 * DAY, T);
    db.exec(&format!("update access_keys set bucket = 'd-y' where id = '{reads}'"));
    assert_eq!(ask(&svc, good.clone()).status, 404);
    let mut nobody = call("POST", "/v1/drives/d_x/links", &good.to_string());
    nobody.headers.clear();
    let r = ready(svc.handle(nobody, T));
    assert!(matches!(r.status, 401 | 403), "{}", r.status);
    assert!(!readable(&r), "only what is under /l/ is for a page");
}

/// A client has so many tries.
#[test]
fn tries_are_counted_and_the_page_can_read_that() {
    let (svc, _db) = paid_drive();
    let last = (0..=crate::limits::Class::Grant.per_window()).map(|_| stranger(&svc, "GET", "/l/x", "", T)).last();
    let last = last.unwrap();
    assert_eq!((last.status, readable(&last)), (429, true));
}

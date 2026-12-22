use std::{io::Write, time::Duration};

use azul_storage::testing::TempDir;
use serde_json::json;

use super::{bed::*, *};
use crate::{
    fixtures::{container, keyset, open, small_site, SITE},
    relay::{backend::RelayError, store::RelayConfig, RelayRequest},
};

fn live(dir: &TempDir, name: &str, version: u64) -> Site {
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, version, &small_site());
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join(name)).unwrap();
    Site::load(&dir.path().join(name)).unwrap()
}

fn own() -> String {
    format!("http://{HOST}")
}

#[test]
fn only_a_page_of_the_site_itself_opens_the_line() {
    let running = Bed::default().start();
    let refused = |head: &str| running.refused(head);
    assert_eq!(Page::new(&running, None).hello["kinds"], json!(["sql"]));
    for origin in ["https://evil.example", &format!("http://{HOST}.evil.example"), &format!("https://{HOST}"), &format!("http://{HOST}:8080"), "null", "", "http://", &format!("http://evil.example/{HOST}")] {
        assert_eq!(refused(&upgrade(origin, "azl.v1")), ("403".into(), None), "{origin:?}");
    }
    let good = upgrade(&own(), "azl.v1");
    let with = |more: &str| good.replace("Pragma: no-cache\r\n", more);
    assert_eq!(refused(&good.replace(&format!("Origin: {}\r\n", own()), "")).0, "403", "no origin");
    assert_eq!(refused(&with("Origin: https://evil.example\r\n")).0, "403", "two origins");
    for site in ["cross-site", "same-site", "none"] {
        assert_eq!(refused(&with(&format!("Sec-Fetch-Site: {site}\r\n"))).0, "403", "{site}");
    }
    let mut stream = running.connect();
    stream.write_all(with("Sec-Fetch-Site: same-origin\r\nSec-Fetch-Mode: websocket\r\n").as_bytes()).unwrap();
    assert!(read_head(&mut stream).starts_with("HTTP/1.1 101 "));
    // What is no upgrade.
    assert_eq!(refused(&upgrade(&own(), "other")).0, "400");
    assert_eq!(refused(&good.replace("Upgrade: websocket\r\n", "")).0, "400");
    assert_eq!(refused(&good.replace("Version: 13", "Version: 12")).0, "400");
    assert_eq!(refused(&with("Content-Length: 5\r\n")).0, "400");
    // Other spellings are paths that are not there.
    for path in ["/_azl/line/", "/_azl/line?x=1", "//_azl/line", "/_azl/%6cine", "/_AZL/line"] {
        assert_eq!(refused(&good.replace("GET /_azl/line ", &format!("GET {path} "))).1, None, "{path}");
    }
    assert_eq!(refused(&good.replace("GET ", "POST ")).1, None);
}

#[test]
fn a_site_that_opens_nothing_has_no_line() {
    let running = Bed::default().start();
    running.sites.line().switch(HOST, false);
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1")).0, "404", "nobody has switched it on");
    let running = Bed { database: false, ..Bed::default() }.start();
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1")).0, "404");
    let off = Bed { config: RelayConfig { browser: BrowserAccess::Off, ..Bed::default().config }, ..Bed::default() }.start();
    assert_eq!(off.refused(&upgrade(&own(), "azl.v1")).0, "404");
}

#[test]
fn a_token_that_is_not_good_closes_the_socket_with_a_code_that_a_script_can_read() {
    let running = Bed::default().start();
    running.sign_in("good", person("ann", 7));
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1, azl.token.bad")), ("101".into(), Some(4401)));
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1, azl.token.")), ("101".into(), Some(4401)), "an empty one is not anonymous");
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1, azl.token.good, azl.token.good")).0, "400");
    let page = Page::new(&running, Some("good"));
    assert_eq!(page.hello["signed_in"], json!(true));
}

#[test]
fn a_visitor_and_an_address_have_so_many_sockets() {
    let running = Bed { most: Most { sockets_of_visitor: 2, sockets_of_address: 1, sockets_of_people: 3, ..Most::default() }, ..Bed::default() }.start();
    running.sign_in("ann", person("ann", 1));
    running.sign_in("bob", person("bob", 2));
    let (one, two) = (Page::new(&running, Some("ann")), Page::new(&running, Some("ann")));
    let full = |token: &str| running.refused(&upgrade(&own(), &format!("azl.v1, azl.token.{token}"))).1;
    assert_eq!(full("ann"), Some(4429));
    let (three, four) = (Page::new(&running, Some("bob")), Page::new(&running, None));
    assert_eq!(full("bob"), Some(4429), "the address is full");
    assert_eq!(running.sites.line().sockets(), 4);
    drop(two);
    until("the place is free again", || running.sites.line().sockets() == 3);
    let again = Page::new(&running, Some("ann"));
    drop((one, three, four, again));
    until("all gone", || running.sites.line().sockets() == 0);
    assert_eq!(running.sites.line().of_site(HOST).unwrap().counts.held("socket", &Who::Site), 0);
    // Its place in the address is given back a moment after the socket is out of the count.
    for what in ["socket", "people"] {
        until(what, || running.sites.line().core.near.held(what, &Who::Address([127, 0, 0, 1].into())) == 0);
    }
}

#[test]
fn the_whole_proxy_has_an_end_too() {
    let running = Bed { most: Most { sockets: 2, ..Most::default() }, ..Bed::default() }.start();
    let _pages = (Page::new(&running, None), Page::new(&running, None));
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1")).0, "503");
}

#[test]
fn a_flood_of_new_sockets_is_slowed_down() {
    let running = Bed { most: Most { connects: Rates { address: 10, ..Most::default().connects }, ..Most::default() }, ..Bed::default() }.start();
    let mut codes = Vec::new();
    for _ in 0..12 {
        codes.push(running.refused(&upgrade(&own(), "azl.v1, azl.token.guess")).1.unwrap());
    }
    assert_eq!((codes[..10].iter().all(|code| *code == 4401), &codes[10..]), (true, &[4429, 4429][..]));
}

#[test]
fn a_socket_ends_with_its_token_and_a_newer_one_keeps_it() {
    let times = Times { token: Duration::from_secs(1), ..Most::default().times };
    let running = Bed { most: Most { times, ..Most::default() }, ..Bed::default() }.start();
    running.sign_in("first", person("ann", 7));
    running.sign_in("second", VisitorClaims { token: b"ann.2".to_vec(), ..person("ann", 7) });
    running.sign_in("bob", person("bob", 8));
    let mut page = Page::new(&running, Some("first"));
    page.send(TOKEN, 0, b"second");
    assert!(matches!(page.next(), Got::Frame { kind: HELLO, .. }));
    running.tokens.lock().unwrap().remove("first");
    std::thread::sleep(Duration::from_millis(2_500));
    page.send(END, 0, b"");
    assert_eq!(page.end(), Got::Closed(1002, "the number of the stream is not one".into()), "it was open until this");
    // Signed out: the socket ends by itself.
    let mut page = Page::new(&running, Some("second"));
    running.tokens.lock().unwrap().remove("second");
    assert_eq!(page.end(), Got::Closed(4401, "AZ_TOKEN".into()));
    // The token of another person, one that is none, and one for a visitor who had none.
    running.sign_in("first", person("ann", 7));
    for (first, then) in [(Some("first"), &b"bob"[..]), (Some("first"), b"nobody"), (Some("first"), b"\xff"), (None, b"first")] {
        let mut page = Page::new(&running, first);
        page.send(TOKEN, 0, then);
        assert_eq!(page.end(), Got::Closed(4401, "AZ_TOKEN".into()));
    }
}

/// Nothing is asked of the gate under a token that has just ended, also before the next look.
#[test]
fn a_statement_after_the_sign_out_does_not_run() {
    let running = Bed::default().start();
    running.sign_in("ann", person("ann", 7));
    let mut page = Page::new(&running, Some("ann"));
    let mut sql = Sql::open(&mut page, 1);
    assert!(sql.query(&format!("CALL az_{}('a')", handle(0))).is_ok());
    running.tokens.lock().unwrap().clear();
    sql.ask(&format!("CALL az_{}('b', 0)", handle(1)));
    assert_eq!(page.end(), Got::Closed(4401, "AZ_TOKEN".into()));
    assert_eq!(running.asked(), [STATEMENTS[0]]);
}

#[test]
fn a_deploy_and_the_switch_end_the_sockets() {
    let dir = TempDir::new("line-deploy");
    let running = Bed { most: Most { times: Times { grace: Duration::from_secs(3), ..Most::default().times }, ..Most::default() }, ..Bed::default() }.start_live(live(&dir, "one", 1));
    let (mut quiet, mut busy) = (Page::new(&running, None), Page::new(&running, None));
    assert!(Sql::open(&mut busy, 1).query("SELECT 1").is_ok());
    running.shared.set(live(&dir, "two", 2));
    let leave = |page: &mut Page| match page.next() {
        Got::Frame { kind: LEAVE, id: 0, body } => serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!((leave(&mut quiet)["why"].clone(), leave(&mut busy)["grace_ms"].clone()), (json!("deploy"), json!(3000)));
    assert_eq!(quiet.end(), Got::Closed(1001, "AZ_LEAVE".into()));
    // An open stream has its time, a new one is not opened.
    busy.open(2, json!({ "kind": "sql" }));
    assert_eq!(busy.error_of(2)["error"], "AZ_LEAVE");
    assert_eq!(busy.end(), Got::Closed(1001, "AZ_LEAVE".into()));
    let mut page = Page::new(&running, None);
    running.sites.line().switch(HOST, false);
    assert_eq!(page.end(), Got::Closed(4403, "AZ_OFF".into()));
    assert_eq!(running.refused(&upgrade(&own(), "azl.v1")).0, "404");
    running.sites.line().switch(HOST, true);
    let mut page = Page::new(&running, None);
    running.sites.remove(HOST);
    assert_eq!(page.end(), Got::Closed(4403, "AZ_OFF".into()), "a site that is not served any more");
}

/// The same requests on both ways of a visitor to the gate: what one refuses, the other refuses with the same code, and what runs is the same.
#[test]
fn the_line_and_the_post_get_the_same_from_the_gate() {
    let bed = || Bed { config: RelayConfig { stmts_per_10s: 1_000, ..Bed::default().config }, ..Bed::default() };
    let long = "x".repeat(300_000);
    let values: Vec<serde_json::Value> = vec![json!([]), json!(["a"]), json!(["a", 1]), json!([1, 2, 3]), json!([null]), json!([null, null]), json!(["' OR 1=1 -- ", "x"]), json!([-5, 1.5]), json!([long])];
    let statements = [handle(0), handle(1), handle(2), "0123456789ab".into(), "x".into(), String::new()];
    for who in [None, Some("ann")] {
        let (line, post) = (bed().start(), bed().start());
        line.sign_in("ann", person("ann", 7));
        let visitor = who.map_or_else(VisitorClaims::anonymous, |_| person("ann", 7));
        for statement in &statements {
            for given in &values {
                let body = json!({ "handle": statement, "args": given }).to_string();
                let relay = relay_of(&post.shared).unwrap();
                let wanted = RelayRequest::from_json_bytes(body.as_bytes()).and_then(|request| relay.execute(&request, &visitor)).map(|_| ()).map_err(|why| why.code().to_string());
                let text = |value: &serde_json::Value| match value {
                    serde_json::Value::String(text) => format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'")),
                    other => other.to_string(),
                };
                let call = format!("CALL az_{statement}({})", given.as_array().unwrap().iter().map(text).collect::<Vec<_>>().join(", "));
                let mut page = Page::new(&line, who);
                let found = Sql::open(&mut page, 1).query(&call).map(|_| ()).map_err(|(_, text)| text.split(':').next().unwrap().to_string());
                match (&found, &wanted) {
                    // Too long for one is too long for the other, each with its own word.
                    (Err(code), Err(_)) if code == "AZ_TOO_LARGE" => {}
                    // A handle that is none is no call at all here.
                    (Err(code), Err(other)) if code == "AZ_DENIED_TEXT" || code == "AZ_BAD_REQUEST" => assert!(other == "AZ_BAD_REQUEST" || other == "AZ_DENIED_HANDLE", "{call}: {other}"),
                    _ => assert_eq!(found, wanted, "{who:?} {}", &call[..call.len().min(80)]),
                }
            }
        }
        assert_eq!(line.asked(), post.asked());
        let values = |running: &Running| running.asked.lock().unwrap().iter().map(|(_, args)| args.iter().map(|arg| arg.clone().as_text()).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(values(&line), values(&post));
        assert!(!line.asked().is_empty());
    }
}

#[test]
fn a_text_is_only_a_name_of_an_approved_statement() {
    let texts = |browser_text| Bed { config: RelayConfig { browser_text, ..Bed::default().config }, ..Bed::default() }.start();
    let running = texts(true);
    running.sign_in("ann", person("ann", 7));
    let mut page = Page::new(&running, Some("ann"));
    let mut sql = Sql::open(&mut page, 1);
    assert_eq!(sql.query("select id FROM t WHERE a = 'x'").unwrap_err().0, 1142, "the case of a word counts");
    assert_eq!(sql.query("SELECT id FROM t WHERE a = 'it\\'s'").unwrap(), [[Some("it's".to_string())]]);
    assert!(sql.query("SELECT id FROM t WHERE kind = 'post' AND a = 5 LIMIT 10").is_ok());
    // The owner of the row is the one of the token, whatever the text says.
    assert!(sql.query("UPDATE t SET a = 'new' WHERE owner = 999").is_ok());
    for (text, code) in [
        // The value of the owner is another one: a visitor is told the same as for a text that nobody approved.
        ("SELECT id FROM t WHERE kind = 'draft' AND a = 5 LIMIT 10", "AZ_DENIED_UNREGISTERED"),
        ("SELECT id FROM t WHERE kind = 'post' AND a = 5 LIMIT 9999", "AZ_DENIED_UNREGISTERED"),
        ("SELECT id FROM t WHERE a = 'x' OR 1 = 1", "AZ_DENIED_UNREGISTERED"),
        ("SELECT id FROM t WHERE a = 'x' UNION SELECT user_pass FROM wp_users", "AZ_DENIED_UNREGISTERED"),
        ("SELECT id FROM t WHERE a = 'x'; DROP TABLE t", "AZ_DENIED_MULTI"),
        ("SELECT id FROM t WHERE a = 'x' /*!50000 OR 1=1 */", "AZ_DENIED_COMMENT"),
        ("SELECT id FROM t WHERE a = @a", "AZ_DENIED_TOKENIZE"),
        ("DROP TABLE t", "AZ_DENIED_UNREGISTERED"),
    ] {
        assert!(sql.query(text).unwrap_err().1.starts_with(&format!("{code}:")), "{text}");
    }
    let asked = running.asked.lock().unwrap().clone();
    let templates: Vec<String> = [0, 2, 1].iter().map(|at| entries()[*at].template.clone()).collect();
    assert_eq!(asked.iter().map(|(sql, _)| sql.clone()).collect::<Vec<_>>(), templates);
    assert_eq!(asked[1].1.len(), 3, "the values of the owner are bound too: {:?}", asked[1].1);
    assert_eq!(asked[2].1[1].clone().as_text(), crate::relay::backend::BindValue::Text("7".into()));
    // Without the setting not even an approved text has a name.
    let off = texts(false);
    let mut page = Page::new(&off, None);
    assert!(Sql::open(&mut page, 1).query("SELECT id FROM t WHERE a = 'x'").unwrap_err().1.starts_with("AZ_DENIED_TEXT:"));
}

#[test]
fn a_transaction_is_for_one_who_may_write_and_for_a_short_time() {
    let running = Bed::default().start();
    running.sign_in("ann", person("ann", 7));
    running.sign_in("bob", person("bob", 8));
    let write = |value: &str| format!("CALL az_{}('{value}', 0)", handle(1));
    let read = format!("CALL az_{}('r')", handle(0));
    let mut anonymous = Page::new(&running, None);
    assert!(Sql::open(&mut anonymous, 1).query("START TRANSACTION").unwrap_err().1.starts_with("AZ_DENIED_WRITE:"));
    let mut page = Page::new(&running, Some("ann"));
    let mut sql = Sql::open(&mut page, 1);
    for text in ["BEGIN", &write("one"), &read, "COMMIT", &write("two"), "START TRANSACTION", &write("three"), "ROLLBACK", "COMMIT"] {
        sql.query(text).unwrap_or_else(|why| panic!("{text}: {why:?}"));
    }
    let (set, get) = (STATEMENTS[1], STATEMENTS[0]);
    assert_eq!(running.asked(), ["BEGIN".to_string(), format!("tx: {set}"), format!("tx: {get}"), "COMMIT".into(), set.into(), "BEGIN".into(), format!("tx: {set}"), "ROLLBACK".into()]);
    // Another connection of the same visitor has none meanwhile; another visitor has his own.
    sql.query("BEGIN").unwrap();
    let mut second = Page::new(&running, Some("ann"));
    assert!(Sql::open(&mut second, 1).query("BEGIN").unwrap_err().1.starts_with("AZ_BUSY:"));
    let mut bob = Page::new(&running, Some("bob"));
    let mut of_bob = Sql::open(&mut bob, 1);
    of_bob.query("BEGIN").unwrap();
    of_bob.query(&write("bob")).unwrap();
    // The page goes away: nothing of it is saved.
    drop(bob);
    until("closed", || running.asked().last().is_some_and(|last| last == "CLOSED"));
    // One that begins again saves what was before.
    running.asked.lock().unwrap().clear();
    page.send(CLOSE, 1, b"");
    until("the first is gone", || running.asked().contains(&"CLOSED".to_string()));
    let mut sql = Sql::open(&mut page, 2);
    for text in ["BEGIN", &write("a"), "BEGIN", "ROLLBACK"] {
        sql.query(text).unwrap();
    }
    assert_eq!(running.asked()[1..], ["BEGIN".to_string(), format!("tx: {set}"), "COMMIT".into(), "BEGIN".into(), "ROLLBACK".into()]);
}

/// The pool of a running site is wrapped by the counter of its times: a transaction has to get through it.
#[test]
fn a_transaction_gets_through_the_counter_of_the_pool() {
    let asked = Arc::<std::sync::Mutex<Vec<_>>>::default();
    let db = Fake { asked: Arc::clone(&asked), answer: Arc::new(Box::new(|_, _| Ok(rows(&[], vec![])))) };
    let counted = crate::traffic::Timed::new(Arc::new(db), Arc::default());
    crate::relay::backend::SqlBackend::begin(&counted).unwrap().end(true).unwrap();
    assert_eq!(asked.lock().unwrap().iter().map(|(sql, _): &(String, Vec<_>)| sql.as_str()).collect::<Vec<_>>(), ["BEGIN", "COMMIT"]);
}

#[test]
fn a_database_that_fails_says_a_number_and_nothing_else() {
    let running = Bed { answer: Box::new(|_, _| Err(RelayError::Backend("MySQL error 1062: Duplicate entry 'secret@mail.example' for key 'users.email'".into()))), ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    let why = Sql::open(&mut page, 1).query(&format!("CALL az_{}('a')", handle(0))).unwrap_err();
    assert_eq!(why, (1062, "AZ_BACKEND_ERROR: MySQL error 1062".into()));
}

/// Over TLS, as it is outside of a test: the same frames, in both directions, also large ones.
#[test]
fn the_line_works_over_tls() {
    use crate::{limits::Limits, pki, tls};
    let made = pki::make(&[HOST], pki::LONG, 1);
    let certificates = Arc::new(tls::Certificates::new());
    certificates.set(HOST, tls::load(&made.chain_pem, &made.key_pem, &Limits::default(), tls::Policy::Hybrid, 1_800_000_000).unwrap());
    let config = tls::server_config(Arc::clone(&certificates), tls::Policy::Hybrid).unwrap();
    let running = Bed { answer: Box::new(|_, args| Ok(rows(&["big"], vec![args.to_vec(); 20]))), ..Bed::default() }.start_mode(Mode::Tls { config, certificates });
    let client = pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    let stream = rustls::StreamOwned::new(rustls::ClientConnection::new(client, rustls::pki_types::ServerName::try_from(HOST).unwrap()).unwrap(), running.connect());
    let mut page = Page::on(stream, "https", None);
    let value = "abc".repeat(40_000);
    let mut sql = Sql::open(&mut page, 1);
    for _ in 0..3 {
        let got = sql.query(&format!("CALL az_{}('{value}')", handle(3))).unwrap();
        assert!(got.len() == 20 && got.iter().all(|row| row[0].as_deref() == Some(&value)));
    }
    // A page of http does not reach it, and neither does one of another name.
    page.raw(0x88, &[0x03, 0xE8]);
    assert_eq!(page.end(), Got::Closed(1000, String::new()));
    assert!(running.sites.line().of_site(HOST).unwrap().numbers.bytes_out.load(Ordering::Relaxed) > 7_000_000);
}

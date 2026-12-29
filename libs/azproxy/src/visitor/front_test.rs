use azul_crypto::{
    compat::{es256_signature_to_der, sha256, Es256Key, Rs256Key, RS256_MIN_BITS},
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::sig_keygen,
};

use super::*;
use crate::{
    fixtures::HOST,
    relay::VisitorClaims,
    sqlgate::normalize::Value as SqlValue,
    store::Store,
    visitor::{
        owner::Change,
        testbed::{person, provider, talk_as, proxy_header, users, Bed, Browser, Reply, BCRYPT, NOW, ORIGIN, PHPASS, VISITOR, WWW},
        Refused, DATABASE_AWAY_SECONDS, RECHECK_SECONDS, TOKEN_SECONDS,
    },
};

fn claims_on(bed: &Bed, node: usize, token: &str) -> Result<VisitorClaims, Refused> {
    bed.nodes[node].shared.visitor.claims(Some(token), None, bed.now())
}

fn text(value: &str) -> SqlValue {
    SqlValue::Bytes(value.as_bytes().to_vec())
}

// ---- the site's own users

#[test]
fn a_person_of_the_user_table_signs_in_and_the_relay_reads_the_claims_of_the_row() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    let reply = browser.sign_in("anna", "test12345");
    assert_eq!(reply.status, 200, "{reply:?}");
    let answer = reply.json();
    assert_eq!((answer["signedIn"].as_bool(), answer["user"]["user.id"].as_i64(), answer["user"]["user.group"].as_str()), (Some(true), Some(7), Some("editors")));
    let claims = claims_on(&bed, 0, answer["token"].as_str().unwrap()).unwrap();
    assert!(claims.signed_in && !claims.can_write);
    assert_eq!(claims.claims.get("user.id"), Some(&SqlValue::Int(7)));
    assert_eq!(claims.claims.get("user.email"), Some(&text("anna@example.org")));
    // The address is the second login column, and the name is taken without regard to case, as the database does.
    for login in ["anna@example.org", "ANNA", "  anna "] {
        assert_eq!(bed.browser().sign_in(login, "test12345").status, 200, "{login}");
    }
    assert_eq!(bed.browser().sign_in("bob", "apache pw").status, 200);
    // The statements name columns and bind the value.
    let asked = bed.database.asked.lock().unwrap().join("\n");
    assert!(asked.contains("SELECT `id`, `hash`, `email`, `grp` FROM `users` WHERE `login` = ? LIMIT 2"), "{asked}");
    assert!(!asked.contains("anna"), "{asked}");
}

#[test]
fn no_answer_holds_a_hash_and_the_three_ways_to_be_wrong_look_the_same() {
    let bed = Bed::new(1, &users());
    let mut seen: Vec<String> = Vec::new();
    let mut answers = Vec::new();
    // A wrong password, no such account, and a row whose hash is none of the kinds (its text is the password that is typed).
    for (login, password) in [("anna", "nope"), ("nobody", "nope"), ("carl", "plain"), ("anna", PHPASS), ("' OR 1=1 -- ", "x")] {
        let reply = bed.browser().sign_in(login, password);
        assert_eq!(reply.status, 401, "{login}");
        assert!(reply.header("Set-Cookie").is_none());
        answers.push(reply.body.clone());
        seen.push(format!("{reply:?}"));
    }
    answers.dedup();
    assert_eq!(answers, [r#"{"error":"wrong"}"#]);
    let mut browser = bed.browser();
    seen.push(format!("{:?}", browser.sign_in("anna", "test12345")));
    seen.push(format!("{:?}", browser.post("/_azl/auth/token", &json!({}))));
    seen.push(format!("{:?}", browser.open("/_azl/auth/account")));
    for reply in seen {
        assert!(!reply.contains("$P$") && !reply.contains("$2y$") && !reply.contains("IQRaTwmfeRo7"), "{reply}");
    }
}

#[test]
fn a_form_without_a_script_signs_in_and_goes_to_the_page_and_a_wrong_one_shows_the_page_again() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    let page = browser.open("/members/index.html?a=1&b=2");
    assert_eq!((page.status, page.header("Location")), (303, Some("/_azl/auth/sign-in?to=%2Fmembers%2Findex.html%3Fa%3D1%26b%3D2")));
    let page = browser.open("/_azl/auth/sign-in?to=%2Fmembers%2Findex.html%3Fa%3D1%26b%3D2");
    assert!(page.status == 200 && page.body.contains("Sign in to Shop") && page.body.contains("value=\"/members/index.html?a=1&amp;b=2\""), "{page:?}");
    let wrong = browser.form("/_azl/auth/site", "login=%22%3E%3Cb%3E&password=x&to=%2Fmembers%2F");
    assert!(wrong.status == 401 && wrong.body.contains("User name or password is wrong.") && wrong.body.contains("&quot;&gt;&lt;b&gt;") && !wrong.body.contains("\"><b>"), "{wrong:?}");
    let done = browser.form("/_azl/auth/site", "login=anna&password=test12345&to=%2Fmembers%2F%3Fa%3D1");
    assert_eq!((done.status, done.header("Location")), (303, Some("/members/?a=1")));
    let members = browser.open("/members/?a=1");
    assert_eq!(members.status, 200);
    assert!(members.body.contains("<h1>members</h1>"));
    let german = bed.browser().send("GET", "/_azl/auth/sign-in", &[("Accept-Language", "de-DE,de;q=0.9,en;q=0.8")], None);
    assert!(german.body.contains("Bei Shop anmelden") && german.body.contains("lang=\"de\""), "{german:?}");
}

#[test]
fn a_new_password_or_a_deleted_row_ends_the_tokens_and_a_changed_row_changes_the_claims() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    bed.database.rows.lock().unwrap()[0] = person(7, "anna", "anna@example.org", PHPASS, "readers");
    let token = browser.token().unwrap();
    assert_eq!(claims_on(&bed, 0, &token).unwrap().claims.get("user.group"), Some(&text("readers")));
    bed.database.rows.lock().unwrap()[0] = person(7, "anna", "anna@example.org", BCRYPT, "readers");
    assert_eq!(browser.token(), None);
    assert!(!browser.cookies.contains_key(SESSION_COOKIE), "the cookie is taken back");
    browser.sign_in("anna", "apache pw");
    assert!(browser.token().is_some());
    bed.database.rows.lock().unwrap().remove(0);
    assert_eq!(browser.token(), None);
}

#[test]
fn a_database_that_is_away_is_a_503_without_its_words_and_costs_no_try() {
    let bed = Bed::new(1, &users());
    *bed.database.down.lock().unwrap() = true;
    for _ in 0..10 {
        let reply = bed.browser().sign_in("anna", "test12345");
        assert_eq!((reply.status, reply.body.as_str()), (503, r#"{"error":"away"}"#));
    }
    *bed.database.down.lock().unwrap() = false;
    assert_eq!(bed.browser().sign_in("anna", "test12345").status, 200);
    let lines = bed.nodes[0].shared.visitor.look(&bed.nodes[0].store, NOW).join("\n");
    assert!(lines.contains("the user table"), "the log says why: {lines}");
}

#[test]
fn wrong_passwords_are_slowed_down_and_a_right_one_starts_afresh() {
    let bed = Bed::new(1, &users());
    for _ in 0..4 {
        assert_eq!(bed.browser().sign_in("anna", "nope").status, 401);
    }
    assert_eq!(bed.browser().sign_in("anna", "test12345").status, 200);
    for _ in 0..5 {
        assert_eq!(bed.browser().sign_in("Anna ", "nope").status, 401);
    }
    let reply = bed.browser().sign_in("anna", "test12345");
    assert_eq!((reply.status, reply.header("Retry-After")), (429, Some("900")), "the right password waits too");
    let page = bed.browser().form("/_azl/auth/site", "login=anna&password=x");
    assert!(page.status == 429 && page.body.contains("Please try again in 15 min."), "{page:?}");
    assert_eq!(bed.browser().sign_in("bob", "apache pw").status, 200, "another account is not held up");
    let mut elsewhere = bed.browser();
    elsewhere.address = std::net::Ipv4Addr::new(198, 51, 100, 7);
    assert_eq!(elsewhere.sign_in("anna", "test12345").status, 200, "nor is she at another address");
    bed.wait(900);
    assert_eq!(bed.browser().sign_in("anna", "test12345").status, 200);
}

// ---- requests from elsewhere

#[test]
fn a_request_that_another_site_makes_changes_nothing() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    let body = r#"{"login":"bob","password":"apache pw","everywhere":true}"#;
    let kind = ("Content-Type", "application/json");
    let cases: Vec<Vec<(&str, &str)>> = vec![
        vec![kind],
        vec![kind, ("Origin", "https://evil.example")],
        vec![kind, ("Origin", "https://site.example.org.evil.example")],
        vec![kind, ("Origin", "https://site.example.org:81")],
        vec![kind, ("Origin", "http://site.example.org")],
        vec![kind, ("Origin", "null")],
        vec![kind, ("Origin", ORIGIN), ("Sec-Fetch-Site", "cross-site")],
        vec![kind, ("Origin", "https://evil.example"), ("Sec-Fetch-Site", "same-origin")],
        vec![kind, ("Origin", "https://sub.site.example.org"), ("Sec-Fetch-Site", "same-site")],
    ];
    for headers in &cases {
        for path in ["/_azl/auth/site", "/_azl/auth/sign-out", "/_azl/auth/token", "/_azl/auth/mail"] {
            let reply = browser.send("POST", path, headers, Some(body));
            assert_eq!((reply.status, reply.body.as_str()), (403, r#"{"error":"origin"}"#), "{path} {headers:?}");
            assert!(reply.header("Set-Cookie").is_none() && reply.header("Access-Control-Allow-Origin").is_none());
        }
    }
    assert!(browser.token().is_some(), "the visitor is still signed in");
    assert_eq!(browser.send("OPTIONS", "/_azl/auth/token", &[("Origin", "https://evil.example"), ("Access-Control-Request-Method", "POST")], None).status, 405);
}

#[test]
fn the_way_on_is_a_path_of_the_site_and_nothing_else() {
    for good in ["/", "/a/b?c=d&e=%2F%2Fx", "/#top", "/_azl/x", "/_azl/auth/account"] {
        assert_eq!(own_path(Some(good)), good);
    }
    let long = format!("/{}", "a".repeat(MAX_TO));
    for bad in ["", "//evil.example", "///evil.example", "/\\evil.example", "\\\\evil.example", "https://evil.example", "javascript:alert(1)", "evil", " /a", "/a b", "/\t/evil.example", "/a\r\nSet-Cookie: x=y", "/ä", "/_azl/auth/sign-in?to=/", long.as_str()] {
        assert_eq!(own_path(Some(bad)), "/", "{bad:?}");
    }
    let bed = Bed::new(1, &users());
    for bad in ["%2F%2Fevil.example", "https%3A%2F%2Fevil.example", "%2F%5Cevil.example", "%2Fa%0D%0ASet-Cookie%3A%20x%3Dy"] {
        let reply = bed.browser().form("/_azl/auth/site", &format!("login=anna&password=test12345&to={bad}"));
        assert_eq!((reply.status, reply.header("Location")), (303, Some("/")), "{bad}");
    }
}

#[test]
fn a_body_that_is_too_long_or_has_no_length_or_is_no_object_is_refused() {
    let bed = Bed::new(1, &users());
    let own = [("Origin", ORIGIN), ("Content-Type", "application/json")];
    let mut browser = bed.browser();
    assert_eq!(browser.send("POST", "/_azl/auth/site", &own, Some(&"a".repeat(MAX_BODY + 1))).status, 413);
    assert_eq!(browser.send("POST", "/_azl/auth/site", &own, None).status, 411);
    assert_eq!(browser.send("POST", "/_azl/auth/site", &[("Transfer-Encoding", "chunked"), ("Content-Length", "0"), own[0], own[1]], None).status, 411);
    for body in ["", "[]", "nonsense", "\"text\""] {
        assert_eq!(browser.send("POST", "/_azl/auth/site", &own, Some(body)).status, 400, "{body}");
    }
    assert_eq!(browser.send("POST", "/_azl/auth/site", &[("Origin", ORIGIN), ("Content-Type", "text/plain")], Some("{}")).status, 400);
    assert_eq!(browser.send("PUT", "/_azl/auth/site", &own, Some("{}")).status, 405);
    assert_eq!(browser.post("/_azl/auth/nothing", &json!({})).status, 404);
    assert_eq!(browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).status, 404, "another mode");
}

// ---- the gate

#[test]
fn a_path_behind_the_gate_is_reached_by_a_signed_in_visitor_only_and_no_shared_cache_keeps_it() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    for path in ["/members/", "/members/index.html", "/members", "/%6dembers/", "//members/", "/members/?x=1", "/MEMBERS/index.html", "/a/../members/", "/members/nothing-there", "/open"] {
        let reply = browser.send("GET", path, &[], None);
        assert_eq!((reply.status, reply.body.as_str()), (401, r#"{"error":"sign-in"}"#), "{path}");
        assert_eq!(browser.open(path).status, 303, "{path}");
        assert_eq!(browser.send("HEAD", path, &[], None).body, "", "{path}");
    }
    assert_eq!(browser.send("POST", "/members/", &[], Some("x")).status, 405, "files answer no POST, whoever asks");
    let open = browser.open("/style.css");
    assert!(open.status == 200 && !open.header("Cache-Control").unwrap().contains("private"));
    browser.sign_in("anna", "test12345");
    for path in ["/members/", "/open"] {
        let reply = browser.open(path);
        assert!(reply.status == 200 && reply.body.contains("members"), "{path} {reply:?}");
        assert!(reply.header("Cache-Control").unwrap().contains("private") && reply.headers.iter().any(|(name, value)| name == "Vary" && value == "Cookie"), "{path} {reply:?}");
    }
    let sealed = browser.cookies[SESSION_COOKIE].clone();
    let at = sealed.len() / 2;
    let other = if &sealed[at..=at] == "A" { "B" } else { "A" };
    browser.cookies.insert(SESSION_COOKIE.to_string(), format!("{}{other}{}", &sealed[..at], &sealed[at + 1..]));
    assert_eq!(browser.open("/members/").status, 303);
}

#[test]
fn a_site_without_settings_is_open_and_its_page_is_told_so() {
    let bed = Bed::new(1, &json!({"mode": "anonymous"}));
    let mut browser = bed.browser();
    assert_eq!(browser.open("/members/").status, 200);
    assert_eq!(browser.post("/_azl/auth/token", &json!({})).json(), json!({"signedIn": false, "mode": "anonymous"}));
    assert_eq!(browser.open("/_azl/auth/sign-in?to=%2Fmembers%2F").header("Location"), Some("/members/"));
    std::fs::remove_file(crate::visitor::access::file(&bed.nodes[0].store)).unwrap();
    let _ = bed.nodes[0].shared.visitor.look(&bed.nodes[0].store, NOW);
    assert_eq!(browser.open("/").status, 200);
    let script = browser.open("/_azl/azl.js");
    assert!(script.status == 200 && script.header("Content-Type").unwrap().starts_with("text/javascript") && script.body.contains("signIn"), "{script:?}");
    assert_eq!(browser.post("/_azl/auth/token", &json!({})).json()["mode"], "anonymous");
    assert_eq!(bed.nodes[0].shared.visitor.claims(Some("x"), None, NOW).unwrap_err(), Refused);
    assert!(!bed.nodes[0].shared.visitor.claims(None, None, NOW).unwrap().signed_in);
}

#[test]
fn settings_that_cannot_be_read_close_a_site_that_starts_and_leave_a_running_one_as_it_was() {
    let mut bed = Bed::new(1, &users());
    let file = crate::visitor::access::file(&bed.nodes[0].store);
    let good = std::fs::read_to_string(&file).unwrap();
    // Somebody opens the site to everybody with an editor: the signature does not fit.
    std::fs::write(&file, good.replace("\"mode\":\"users\"", "\"mode\":\"anonymous\"")).unwrap();
    let lines = bed.nodes[0].shared.visitor.look(&bed.nodes[0].store, NOW);
    assert!(lines.join("\n").contains("the ones of before stay"), "{lines:?}");
    assert_eq!(bed.browser().open("/members/").status, 303);
    let proxy = Store::new(bed.nodes[0].store.proxy_root());
    let node = bed.start(proxy);
    bed.nodes[0] = node;
    let reply = bed.browser().open("/");
    assert_eq!((reply.status, reply.header("Retry-After")), (503, Some("30")));
    assert!(bed.nodes[0].shared.visitor.claims(None, None, NOW).is_err(), "nobody is anonymous on a closed site");
    std::fs::write(&file, good).unwrap();
    let _ = bed.nodes[0].shared.visitor.look(&bed.nodes[0].store, NOW);
    assert_eq!(bed.browser().open("/").status, 200);
}

// ---- several servers, rotation, sign-out

#[test]
fn a_session_holds_on_every_server_of_the_site_and_through_a_restart() {
    let mut bed = Bed::new(3, &users());
    let mut browser = bed.browser();
    let token = browser.sign_in("anna", "test12345").json()["token"].as_str().unwrap().to_string();
    let cookies = browser.cookies.clone();
    for node in 0..3 {
        assert!(claims_on(&bed, node, &token).unwrap().signed_in);
        let mut there = bed.browser();
        (there.node, there.cookies) = (node, cookies.clone());
        assert_eq!(there.open("/members/").status, 200, "{node}");
        assert_eq!(there.token().as_deref(), Some(token.as_str()), "the same token on each server: one set of limits");
    }
    let proxy = Store::new(bed.nodes[1].store.proxy_root());
    let node = bed.start(proxy);
    bed.nodes[1] = node;
    assert!(claims_on(&bed, 1, &token).is_ok());
}

#[test]
fn a_rotation_signs_nobody_out_while_it_reaches_the_servers_one_by_one() {
    let bed = Bed::new(2, &users());
    let mut early = bed.browser();
    early.sign_in("anna", "test12345");
    let next = bed.signed(&Change::Rotate);
    bed.give(0, &next);
    // The second server has not heard of the new key yet, and opens what the first one makes.
    let mut during = bed.browser();
    let token = during.sign_in("bob", "apache pw").json()["token"].as_str().unwrap().to_string();
    assert!(claims_on(&bed, 1, &token).is_ok());
    bed.wait(3_000);
    bed.give(1, &next);
    bed.wait(700);
    // Now the new key is in use, on both.
    let mut late = bed.browser();
    late.node = 1;
    let token = late.sign_in("anna", "test12345").json()["token"].as_str().unwrap().to_string();
    assert!(claims_on(&bed, 0, &token).is_ok());
    for (name, browser) in [("early", &mut early), ("during", &mut during)] {
        for node in [0, 1] {
            browser.node = node;
            assert_eq!(browser.open("/members/").status, 200, "{name} on {node}");
            let token = browser.token().unwrap();
            assert!(claims_on(&bed, 1 - node, &token).is_ok());
        }
    }
    bed.change(&Change::SignOutAll);
    for browser in [&mut early, &mut during, &mut late] {
        assert_eq!((browser.token(), browser.open("/members/").status), (None, 303));
    }
    assert!(claims_on(&bed, 0, &token).is_err() && claims_on(&bed, 1, &token).is_err());
    bed.wait(1);
    assert_eq!(late.sign_in("anna", "test12345").status, 200);
}

/// Hands what one server knows to another, as a round with the peers does.
fn share(bed: &Bed, from: usize, to: usize) {
    let bytes = crate::visitor::share::export(&bed.nodes[from].store, &bed.ids()[to], bed.now()).unwrap();
    let node = &bed.nodes[to];
    crate::visitor::share::take(&Store::new(node.store.proxy_root()), HOST, &bytes, bed.now()).unwrap();
    let _ = node.shared.visitor.look(&node.store, bed.now());
}

#[test]
fn a_sign_out_ends_the_session_or_all_of_them_also_on_the_other_servers_and_for_a_stolen_cookie() {
    let bed = Bed::new(2, &users());
    let (mut phone, mut laptop) = (bed.browser(), bed.browser());
    phone.sign_in("anna", "test12345");
    let laptop_token = laptop.sign_in("anna", "test12345").json()["token"].as_str().unwrap().to_string();
    let stolen = phone.cookies.clone();
    let token = phone.token().unwrap();
    bed.wait(5);
    assert_eq!(phone.post("/_azl/auth/sign-out", &json!({})).json(), json!({"signedIn": false}));
    assert!(!phone.cookies.contains_key(SESSION_COOKIE));
    phone.cookies = stolen;
    assert_eq!(phone.token(), None, "the cookie of before is worth nothing");
    assert!(claims_on(&bed, 0, &token).is_err());
    assert!(claims_on(&bed, 1, &token).is_ok(), "the other server has not heard of it yet");
    share(&bed, 0, 1);
    assert!(claims_on(&bed, 1, &token).is_err());
    assert!(laptop.token().is_some(), "the other device stays");
    laptop.post("/_azl/auth/sign-out", &json!({"everywhere": true}));
    share(&bed, 0, 1);
    for node in [0, 1] {
        assert!(claims_on(&bed, node, &laptop_token).is_err(), "{node}");
    }
    bed.wait(1);
    let mut again = bed.browser();
    assert_eq!(again.sign_in("anna", "test12345").status, 200);
    assert!(again.token().is_some());
}

#[test]
fn a_token_ends_after_a_quarter_of_an_hour_and_a_session_after_its_life() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    let answer = browser.sign_in("anna", "test12345").json();
    let (token, lives) = (answer["token"].as_str().unwrap().to_string(), answer["expiresIn"].as_u64().unwrap());
    assert!((600..=TOKEN_SECONDS).contains(&lives));
    bed.wait(lives - 1);
    assert!(claims_on(&bed, 0, &token).is_ok());
    bed.wait(1);
    assert!(claims_on(&bed, 0, &token).is_err());
    assert_ne!(browser.token().unwrap(), token);
    bed.wait(7 * 24 * 3_600);
    assert_eq!((browser.token(), browser.open("/members/").status), (None, 303));
}

#[test]
fn a_token_is_of_one_site_and_one_purpose() {
    let (bed, other) = (Bed::new(1, &users()), Bed::new(1, &users()));
    let mut browser = bed.browser();
    let token = browser.sign_in("anna", "test12345").json()["token"].as_str().unwrap().to_string();
    let session = browser.cookies[SESSION_COOKIE].clone();
    assert!(claims_on(&other, 0, &token).is_err());
    assert!(claims_on(&bed, 0, &session).is_err(), "a session is no token");
    browser.cookies.insert(SESSION_COOKIE.to_string(), token.clone());
    assert_eq!(browser.token(), None, "a token is no session");
    for bad in ["", "x", "AAAA", &token[..token.len() - 8], &format!("{token}AAAA"), &"A".repeat(9_000)] {
        assert!(claims_on(&bed, 0, bad).is_err());
    }
    // The same person has one scope in the limits, whatever the text of the token.
    let scope = claims_on(&bed, 0, &token).unwrap().token;
    assert!(!token.as_bytes().windows(8).any(|part| scope.windows(8).any(|other| other == part)));
}

#[test]
fn another_mode_ends_the_sessions_of_the_one_before() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    bed.change(&Change::Settings(provider("idp")));
    assert_eq!((browser.token(), browser.open("/members/").status), (None, 303));
}

// ---- a link by mail

fn with_mail() -> Value {
    let mut settings = users();
    settings["users"]["email_link"] = json!("email");
    settings["mail"] = json!({"host": "smtp.example.org", "user": "shop", "password": "pw", "from": "shop@example.org"});
    settings
}

/// The link in the last mail, once it has come.
fn link_of(bed: &Bed, count: usize) -> (String, String) {
    for _ in 0..500 {
        if bed.mails.lock().unwrap().len() >= count {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let (to, mail) = bed.mails.lock().unwrap().last().cloned().expect("a mail");
    let coded: String = mail.split_once("\r\n\r\n").unwrap().1.split_whitespace().collect();
    let body = String::from_utf8(crate::acme::unbase64(&coded, false).unwrap()).unwrap();
    (to, body.lines().find_map(|line| line.strip_prefix(ORIGIN)).unwrap().to_string())
}

#[test]
fn a_link_by_mail_signs_in_once_and_in_the_browser_that_asked() {
    let bed = Bed::new(1, &with_mail());
    let mut browser = bed.browser();
    let known = browser.form("/_azl/auth/mail", "email=ANNA%40example.org&to=%2Fmembers%2F");
    let (to, link) = link_of(&bed, 1);
    assert_eq!(to, "anna@example.org", "the address of the table, not the one that was typed");
    assert_eq!(bed.browser().open(&link).status, 410, "another browser");
    let mut other = bed.browser();
    other.form("/_azl/auth/mail", "email=zoe%40example.org");
    assert_eq!(other.open(&link).status, 410, "another browser that has asked for a link of its own");
    let cookies = browser.cookies.clone();
    let done = browser.open(&link);
    assert_eq!((done.status, done.header("Location")), (303, Some("/members/")));
    assert_eq!(browser.open("/members/").status, 200);
    let mut again = bed.browser();
    again.cookies = cookies;
    assert_eq!(again.open(&link).status, 410, "a second time");
    // An address without an account gets the same answer and no mail.
    let unknown = bed.browser().form("/_azl/auth/mail", "email=zoe%40example.org&to=%2Fmembers%2F");
    assert_eq!((unknown.status, &unknown.body), (known.status, &known.body));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(bed.mails.lock().unwrap().len(), 1);
}

#[test]
fn a_link_runs_out_and_the_mails_to_one_address_are_counted() {
    let bed = Bed::new(1, &with_mail());
    let mut browser = bed.browser();
    browser.post("/_azl/auth/mail", &json!({"email": "bob@example.org"}));
    let (_, link) = link_of(&bed, 1);
    bed.wait(TOKEN_SECONDS);
    assert_eq!(browser.open(&link).status, 410);
    for _ in 0..5 {
        browser.post("/_azl/auth/mail", &json!({"email": "bob@example.org"}));
    }
    assert_eq!(browser.post("/_azl/auth/mail", &json!({"email": "bob@example.org"})).status, 429);
    assert_eq!(browser.post("/_azl/auth/mail", &json!({"email": "nobody\r\nBcc: x@y.z"})).status, 200);
}

// ---- the identity provider

#[test]
fn a_person_of_the_identity_provider_signs_in_with_the_mapped_claims() {
    let bed = Bed::new(2, &provider("idp"));
    *bed.provider.claims.lock().unwrap() = json!({"email": "anna@example.org", "email_verified": true, "groups": ["readers", "editors"], "name": "Anna"});
    let mut browser = bed.browser();
    let page = browser.open("/_azl/auth/sign-in?to=%2Fmembers%2F");
    assert!(page.body.contains("href=\"/_azl/auth/idp?to=%2Fmembers%2F\">Continue with Keycloak"), "{page:?}");
    let away = browser.open("/_azl/auth/idp?to=%2Fmembers%2F");
    let back = bed.provider.login(away.header("Location").unwrap());
    // The browser comes back to another server of the network.
    browser.node = 1;
    let done = browser.open(&back);
    assert_eq!((done.status, done.header("Location")), (303, Some("/members/")), "{done:?}");
    let token = browser.token().unwrap();
    let claims = claims_on(&bed, 0, &token).unwrap().claims;
    assert_eq!((claims.get("user.email"), claims.get("user.group"), claims.get("editor")), (Some(&text("anna@example.org")), Some(&text("readers,editors")), Some(&SqlValue::Int(1))));
    let Some(SqlValue::Bytes(id)) = claims.get("user.id") else { panic!("an id") };
    assert!(id.len() == 32 && !token.contains("person-7"), "the id is a hash");
    assert!(browser.open("/_azl/auth/account").body.contains("Anna"));
}

#[test]
fn codes_that_are_made_up_shut_nobody_else_out() {
    let bed = Bed::new(1, &provider("idp"));
    let start = |browser: &mut Browser<'_>| {
        let away = browser.open("/_azl/auth/idp?to=%2F");
        bed.provider.login(away.header("Location").unwrap())
    };
    // More tries than any count over all visitors would let through.
    for last in 1..=11 {
        let mut stranger = bed.browser();
        stranger.address = std::net::Ipv4Addr::new(198, 51, 100, last);
        let back = start(&mut stranger).replace("code=", "code=madeup");
        let cookies = stranger.cookies.clone();
        let mut answers = Vec::new();
        for _ in 0..11 {
            stranger.cookies = cookies.clone();
            answers.push(stranger.open(&back).status);
        }
        assert_eq!((answers[9], answers[10]), (503, 429), "an address has ten tries");
    }
    let mut visitor = bed.browser();
    let back = start(&mut visitor);
    assert_eq!(visitor.open(&back).status, 303);
    assert!(visitor.cookies.contains_key(SESSION_COOKIE));
}

#[test]
fn an_answer_of_the_provider_that_this_browser_did_not_ask_for_signs_nobody_in() {
    let bed = Bed::new(1, &provider("idp"));
    let start = |browser: &mut Browser<'_>| {
        let away = browser.open("/_azl/auth/idp?to=%2F");
        bed.provider.login(away.header("Location").unwrap())
    };
    let refused = |browser: &mut Browser<'_>, back: &str, status: u16| {
        let reply = browser.open(back);
        assert_eq!(reply.status, status, "{back} {reply:?}");
        assert!(!browser.cookies.contains_key(SESSION_COOKIE));
    };
    // The attacker's answer in the browser of a visitor who has begun nothing, or something else.
    let mut attacker = bed.browser();
    let theirs = start(&mut attacker);
    refused(&mut bed.browser(), &theirs, 410);
    let mut visitor = bed.browser();
    start(&mut visitor);
    refused(&mut visitor, &theirs, 410);
    // Another state, another issuer, an error of the provider.
    for change in [("state=", "state=0"), ("code=", "iss=https%3A%2F%2Fevil.example&code=")] {
        let mut browser = bed.browser();
        let back = start(&mut browser).replace(change.0, change.1);
        refused(&mut browser, &back, 410);
    }
    let mut browser = bed.browser();
    let back = start(&mut browser);
    let state = back.split("state=").nth(1).unwrap().to_string();
    refused(&mut browser, &format!("/_azl/auth/callback?error=access_denied&state={state}"), 403);
    // A code that is used twice.
    let mut browser = bed.browser();
    let back = start(&mut browser);
    let cookies = browser.cookies.clone();
    assert_eq!(browser.open(&back).status, 303);
    let mut again = bed.browser();
    again.cookies = cookies;
    refused(&mut again, &back, 410);
    // A state that ran out.
    let mut browser = bed.browser();
    let back = start(&mut browser);
    bed.wait(FLOW_SECONDS);
    refused(&mut browser, &back, 410);
}

#[test]
fn a_token_of_the_provider_that_does_not_check_signs_nobody_in() {
    for (name, value) in [("iss", json!("https://evil.example")), ("aud", json!("other")), ("nonce", json!("other")), ("exp", json!(NOW - 1_000)), ("sub", json!(""))] {
        let bed = Bed::new(1, &provider("idp"));
        bed.provider.claims.lock().unwrap()[name] = value;
        let mut browser = bed.browser();
        let away = browser.open("/_azl/auth/idp");
        let back = bed.provider.login(away.header("Location").unwrap());
        assert_eq!(browser.open(&back).status, 503, "{name}");
        assert!(!browser.cookies.contains_key(SESSION_COOKIE), "{name}");
        let lines = bed.nodes[0].shared.visitor.look(&bed.nodes[0].store, NOW).join("\n");
        assert!(lines.contains("the identity provider: idtoken-"), "{name}: {lines}");
    }
}

fn team(idp: bool) -> Value {
    let mut settings = if idp { provider("team") } else { json!({"mode": "team"}) };
    settings["require"] = json!([]);
    settings["team"] = json!([{"id": "anna", "name": "Anna", "email": "Anna@example.org", "groups": ["admin"]}, {"id": "bob", "email": "bob@example.org"}]);
    settings
}

#[test]
fn only_the_people_of_the_list_reach_a_site_for_the_team_and_only_with_a_verified_address() {
    let bed = Bed::new(1, &team(true));
    let mut browser = bed.browser();
    assert_eq!(browser.open("/").status, 303, "the whole site is behind the sign-in");
    let mut enter = |claims: Value| {
        *bed.provider.claims.lock().unwrap() = claims;
        browser.cookies.clear();
        let away = browser.open("/_azl/auth/idp?to=%2F");
        let back = bed.provider.login(away.header("Location").unwrap());
        let status = browser.open(&back).status;
        (status, browser.token())
    };
    assert_eq!(enter(json!({"email": "zoe@example.org", "email_verified": true})), (403, None));
    assert_eq!(enter(json!({"email": "anna@example.org"})), (403, None), "the provider does not vouch for the address");
    assert_eq!(enter(json!({"email": "anna@example.org", "email_verified": false})), (403, None));
    let (status, token) = enter(json!({"email": "ANNA@example.org", "email_verified": true}));
    assert_eq!(status, 303);
    let claims = claims_on(&bed, 0, token.as_deref().unwrap()).unwrap().claims;
    assert_eq!((claims.get("user.id"), claims.get("group.admin")), (Some(&text("anna")), Some(&SqlValue::Int(1))));
    assert_eq!(browser.open("/").status, 200);
    // The owner takes her off the list.
    let mut settings = team(true);
    settings["team"].as_array_mut().unwrap().remove(0);
    bed.change(&Change::Settings(settings));
    assert_eq!((browser.open("/").status, browser.token()), (303, None));
}

// ---- passkeys

/// An authenticator with one key.
struct Device {
    key: Es256Key,
    /// A key of Windows Hello, used instead of the other one.
    rsa: Option<Rs256Key>,
    id: Vec<u8>,
    count: u32,
    origin: String,
}

impl Device {
    fn new(id: &[u8]) -> Device {
        Device { key: Es256Key::generate(&mut OsRng).unwrap(), rsa: None, id: id.to_vec(), count: 0, origin: ORIGIN.to_string() }
    }

    fn parts(&self, kind: &str, start: &Value) -> (Vec<u8>, Vec<u8>) {
        let client = json!({"type": kind, "challenge": start["challenge"], "origin": self.origin, "crossOrigin": false}).to_string().into_bytes();
        let mut auth = sha256(start["rpId"].as_str().unwrap().as_bytes()).to_vec();
        auth.push(0x05);
        auth.extend_from_slice(&self.count.to_be_bytes());
        (client, auth)
    }

    fn make(&self, start: &Value) -> Value {
        let (client, auth) = self.parts("webauthn.create", start);
        let mut spki = vec![0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00];
        spki.extend_from_slice(self.key.public_sec1());
        let alg = if let Some(rsa) = &self.rsa {
            spki = rsa.public_spki_der().unwrap();
            -257
        } else {
            -7
        };
        json!({"id": base64url(&self.id), "clientData": base64url(&client), "authData": base64url(&auth), "key": base64url(&spki), "alg": alg, "name": "Phone", "to": "/members/"})
    }

    fn answer(&self, start: &Value) -> Value {
        let (client, auth) = self.parts("webauthn.get", start);
        let signed = [auth.clone(), sha256(&client).to_vec()].concat();
        let signature = match &self.rsa {
            Some(rsa) => rsa.sign(&signed, &mut OsRng).unwrap(),
            None => es256_signature_to_der(&self.key.sign(&signed).unwrap()).unwrap(),
        };
        json!({"id": base64url(&self.id), "clientData": base64url(&client), "authData": base64url(&auth), "signature": base64url(&signature)})
    }
}

#[test]
fn a_key_of_windows_hello_makes_an_account_too() {
    let bed = Bed::new(1, &passkeys("open"));
    let mut device = Device::new(b"hello");
    device.rsa = Some(Rs256Key::generate(RS256_MIN_BITS, &mut OsRng).unwrap());
    assert_eq!(register(&mut bed.browser(), &device, "").status, 200);
    assert_eq!(enter(&mut bed.browser(), &device).status, 200);
    device.rsa = Some(Rs256Key::generate(RS256_MIN_BITS, &mut OsRng).unwrap());
    assert_eq!(enter(&mut bed.browser(), &device).status, 403, "another key");
}

fn passkeys(signup: &str) -> Value {
    json!({"mode": "passkeys", "signup": signup, "require": ["/members/*"]})
}

fn register(browser: &mut Browser<'_>, device: &Device, invite: &str) -> Reply {
    let start = browser.post("/_azl/auth/passkey/start", &json!({"for": "new", "invite": invite}));
    if start.status != 200 {
        return start;
    }
    browser.post("/_azl/auth/passkey/finish", &device.make(&start.json()))
}

fn enter(browser: &mut Browser<'_>, device: &Device) -> Reply {
    let start = browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).json();
    browser.post("/_azl/auth/passkey/finish", &device.answer(&start))
}

#[test]
fn a_visitor_makes_an_account_with_a_passkey_and_signs_in_with_it_on_another_server() {
    let bed = Bed::new(2, &passkeys("open"));
    let device = Device::new(b"phone-1");
    let mut browser = bed.browser();
    let made = register(&mut browser, &device, "");
    assert_eq!((made.status, made.json()["to"].as_str()), (200, Some("/members/")), "{made:?}");
    assert_eq!(browser.open("/members/").status, 200);
    let subject = made.json()["user"]["user.id"].clone();
    let mut other = bed.browser();
    other.node = 1;
    assert_eq!(enter(&mut other, &device).status, 403, "the other server does not know the passkey yet");
    share(&bed, 0, 1);
    let there = enter(&mut other, &device);
    assert_eq!((there.status, &there.json()["user"]["user.id"]), (200, &subject));
    assert!(!format!("{there:?}").contains("phone-1"));
}

#[test]
fn an_answer_of_a_passkey_is_checked() {
    let bed = Bed::new(1, &passkeys("open"));
    let mut device = Device::new(b"phone-1");
    device.count = 5;
    register(&mut bed.browser(), &device, "");
    let mut browser = bed.browser();
    let failed = |reply: Reply| assert_eq!((reply.status, reply.header("Set-Cookie").is_some()), (403, false), "{reply:?}");
    // A challenge that is played again, one of another browser, none at all.
    let start = browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).json();
    let cookies = browser.cookies.clone();
    let answer = device.answer(&start);
    assert_eq!(browser.post("/_azl/auth/passkey/finish", &answer).status, 200);
    browser.cookies = cookies;
    failed(browser.post("/_azl/auth/passkey/finish", &answer));
    let mut other = bed.browser();
    other.post("/_azl/auth/passkey/start", &json!({"for": "in"}));
    failed(other.post("/_azl/auth/passkey/finish", &answer));
    failed(bed.browser().post("/_azl/auth/passkey/finish", &answer));
    // A synced passkey keeps no counter: only the challenge stops the one that is played again.
    let synced = Device::new(b"synced");
    register(&mut bed.browser(), &synced, "");
    let mut browser = bed.browser();
    let start = browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).json();
    let (cookies, answer) = (browser.cookies.clone(), synced.answer(&start));
    assert_eq!(browser.post("/_azl/auth/passkey/finish", &answer).status, 200);
    browser.cookies = cookies;
    failed(browser.post("/_azl/auth/passkey/finish", &answer));
    // The counter goes back: a copy of the authenticator.
    failed(enter(&mut bed.browser(), &device));
    device.count = 6;
    assert_eq!(enter(&mut bed.browser(), &device).status, 200);
    // A page of another site that asks the passkey, a key that is not the one.
    device.count = 7;
    device.origin = "https://evil.example".to_string();
    failed(enter(&mut bed.browser(), &device));
    let mut copy = Device::new(b"phone-1");
    copy.count = 9;
    failed(enter(&mut bed.browser(), &copy));
    // Somebody registers a key of their own under the id of a known passkey.
    failed(register(&mut bed.browser(), &copy, ""));
    // The start of a sign-in is no start of a registration.
    let mut browser = bed.browser();
    let start = browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).json();
    failed(browser.post("/_azl/auth/passkey/finish", &Device::new(b"new").make(&start)));
}

#[test]
fn an_invitation_makes_one_account_and_without_one_nobody_gets_in() {
    let bed = Bed::new(2, &passkeys("invite"));
    let held = crate::visitor::access::held(&bed.nodes[0].store, NOW).unwrap().unwrap();
    let address = crate::visitor::owner::invite(&held, None, 7, NOW).unwrap();
    let path = address.strip_prefix("https://site.example.org").unwrap();
    let invite = path.split("invite=").nth(1).unwrap();
    assert_eq!(register(&mut bed.browser(), &Device::new(b"a"), "").status, 403);
    assert_eq!(register(&mut bed.browser(), &Device::new(b"a"), "nonsense").status, 410);
    let page = bed.browser().open(path);
    assert!(page.status == 200 && page.body.contains("You are invited to") && page.body.contains("data-for=\"new\""), "{page:?}");
    // Two people open it at the same moment: one is first.
    let (mut first, mut second) = (bed.browser(), bed.browser());
    let starts = [first.post("/_azl/auth/passkey/start", &json!({"for": "new", "invite": invite})).json(), second.post("/_azl/auth/passkey/start", &json!({"for": "new", "invite": invite})).json()];
    assert_eq!(first.post("/_azl/auth/passkey/finish", &Device::new(b"a").make(&starts[0])).status, 200);
    assert_eq!(second.post("/_azl/auth/passkey/finish", &Device::new(b"b").make(&starts[1])).json()["error"], "invite-old");
    assert_eq!(bed.browser().open(path).status, 410);
    let late = crate::visitor::owner::invite(&held, None, 1, NOW).unwrap();
    bed.wait(86_400);
    assert_eq!(bed.browser().open(late.strip_prefix("https://site.example.org").unwrap()).status, 410);
}

#[test]
fn a_member_of_the_team_adds_a_second_device_and_never_loses_the_last_one() {
    let bed = Bed::new(1, &team(false));
    let held = crate::visitor::access::held(&bed.nodes[0].store, NOW).unwrap().unwrap();
    let address = crate::visitor::owner::invite(&held, Some("anna@example.org"), 7, NOW).unwrap();
    let invite = address.split("invite=").nth(1).unwrap();
    let mut browser = bed.browser();
    let (phone, laptop) = (Device::new(b"phone"), Device::new(b"laptop"));
    let made = register(&mut browser, &phone, invite);
    assert_eq!(made.json()["user"]["user.id"], "anna", "{made:?}");
    let remove = |browser: &mut Browser<'_>, id: &[u8]| browser.post("/_azl/auth/passkey/remove", &json!({"id": base64url(id)}));
    assert_eq!(remove(&mut browser, b"phone").json()["error"], "passkey-last");
    assert_eq!(register(&mut browser, &laptop, "").status, 200);
    let page = browser.open("/_azl/auth/account");
    assert!(page.body.matches("/_azl/auth/passkey/remove").count() == 2, "{page:?}");
    assert_eq!(remove(&mut browser, b"nobody").json()["error"], "passkey-unknown");
    assert_eq!(remove(&mut browser, b"phone").status, 200);
    assert_eq!(enter(&mut bed.browser(), &phone).status, 403);
    assert_eq!(enter(&mut bed.browser(), &laptop).json()["user"]["user.id"], "anna");
    assert_eq!(remove(&mut bed.browser(), b"laptop").status, 401);
}

// ---- a key as an account

#[test]
fn an_app_that_holds_a_key_is_the_person_of_the_key() {
    let mut settings = json!({"mode": "keys", "require": ["/members/*"]});
    settings["title"] = json!("Shop");
    let bed = Bed::new(1, &settings);
    assert!(bed.browser().open("/_azl/auth/sign-in").body.contains("Open the app of Shop"));
    let (public, secret) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap();
    let hex = azlin_sdt::text::hex;
    let app = [("Content-Type", "application/json")];
    let mut client = bed.browser();
    let mut ask = |path: &str, body: &Value| client.send("POST", path, &app, Some(&body.to_string()));
    let challenge = ask("/_azl/auth/key/start", &json!({})).json()["challenge"].as_str().unwrap().to_string();
    let signed = |site: &str, challenge: &str| {
        let set = sig::sign(&Policy::strongest().at(NOW), &secret, KEY_DOMAIN, &key_message(site, challenge), &mut OsRng).unwrap();
        json!({"challenge": challenge, "public": hex(&public.to_bytes()), "signature": hex(&set.to_bytes())})
    };
    assert_eq!(ask("/_azl/auth/key/finish", &signed("other.example.org", &challenge)).status, 403, "a signature for another site");
    let good = signed(HOST, &challenge);
    let first = ask("/_azl/auth/key/finish", &good);
    assert_eq!(first.status, 200, "{first:?}");
    assert_eq!(ask("/_azl/auth/key/finish", &good).status, 403, "the same signature again");
    let again = ask("/_azl/auth/key/start", &json!({})).json()["challenge"].as_str().unwrap().to_string();
    let second = ask("/_azl/auth/key/finish", &signed(HOST, &again));
    assert_eq!(first.json()["user"], second.json()["user"], "the same key is the same person");
    let late = ask("/_azl/auth/key/start", &json!({})).json()["challenge"].as_str().unwrap().to_string();
    bed.wait(CHALLENGE_SECONDS);
    assert_eq!(ask("/_azl/auth/key/finish", &signed(HOST, &late)).status, 403);
    // A page of another site cannot sign a visitor in with the attacker's key.
    assert_eq!(bed.browser().send("POST", "/_azl/auth/key/start", &[("Content-Type", "application/json"), ("Origin", "https://evil.example")], Some("{}")).status, 403);
}

// ---- the review of 22 December: every way around that was found stays closed

/// Sends `request` to a site that is an app, with nobody signed in. The app must not see it.
fn never_reaches_the_app(bed: &Bed, what: &str, request: &[u8]) {
    let answer = talk_as(bed.nodes[0].addr, VISITOR, request);
    assert!(bed.app.lock().unwrap().is_empty(), "{what}: the app saw {:?}", bed.app.lock().unwrap());
    assert!(!answer.contains("secret of the app") && !answer.contains("<h1>members</h1>") && !answer.contains("<h1>front</h1>"), "{what}: {answer}");
    let status: u16 = answer.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
    assert!(matches!(status, 303 | 400 | 401 | 404 | 405 | 421), "{what}: {answer}");
}

#[test]
fn no_request_reaches_an_app_behind_the_gate_without_a_sign_in() {
    for require in [json!(["/members/*"]), json!(["/*"])] {
        let mut settings = users();
        settings["require"] = require.clone();
        let bed = Bed::app(&settings);
        let line = |method: &str, target: &str, more: &str| format!("{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n{more}\r\n").into_bytes();
        never_reaches_the_app(&bed, "plain", &line("GET", "/members/", ""));
        // 1. A byte that is no text.
        for header in [&b"X-A: \xff"[..], b"User-Agent: M\xfcller", b"Cookie: a=\xff"] {
            for method in ["GET", "POST"] {
                let head = [format!("{method} /members/ HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n").as_bytes(), header, b"\r\n\r\n"].concat();
                never_reaches_the_app(&bed, "a byte that is no text", &head);
            }
        }
        // 2. A host that two readers cut in two ways, or that is there twice.
        for host in ["site.example.org:x", "site.example.org:1:1", "site.example.org:", "SITE.example.org", "evil.example", "site.example.org\r\nHost: evil.example", "evil.example\r\nHost: site.example.org"] {
            never_reaches_the_app(&bed, host, format!("GET /members/ HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes());
        }
        // 3. and 4. Paths that an app reads in another way.
        for target in ["/_azl/../members/secret.php", "/_azl/%2e%2e/members/secret.php", "/%5Fazl/../members/x", "//x/members/secret", "///members/", "/x/..//members/", "/a/../members/", "/a/%2e%2e/members/", "/%6dembers/", "/members%2Fx", "/x%2F..%2Fmembers%2Fx", "/x/%252e%252e/members/", "/MEMBERS/x", "/index.php/members/secret", "/members;a=b/x", "/a\\..\\members\\x", "/./members/"] {
            for method in ["GET", "HEAD", "POST", "PUT", "OPTIONS"] {
                never_reaches_the_app(&bed, target, &line(method, target, ""));
            }
        }
        for target in ["/_azl/x?rest_route=/wp/v2/posts", "/_azl/", "/_azl", "/_azl/sql", "/_azl/authx"] {
            never_reaches_the_app(&bed, target, &line("GET", target, ""));
        }
        // The script of the relay is the same for everybody on every site: it holds nothing of this one, and the app is not asked.
        let script = talk_as(bed.nodes[0].addr, VISITOR, &line("GET", "/_azl/client.js", ""));
        assert!(script.starts_with("HTTP/1.1 302") && script.contains("Location: /_azl/client.") && bed.app.lock().unwrap().is_empty(), "{script}");
        // A cookie that is none, and a second request on the same connection.
        never_reaches_the_app(&bed, "a made up cookie", &line("GET", "/members/", "Cookie: __Host-azl-session=AAAA; __Host-azl-known=AAAA\r\n"));
        // A second request on a connection whose first one was answered, and a body that holds a request.
        for (what, first) in [("two on one connection", format!("GET /_azl/azl.js HTTP/1.1\r\nHost: {HOST}\r\n\r\n")), ("a body that is a request", format!("POST /_azl/auth/token HTTP/1.1\r\nHost: {HOST}\r\nOrigin: {ORIGIN}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"))] {
            let answer = talk_as(bed.nodes[0].addr, VISITOR, format!("{first}GET /members/ HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 200") && !answer.contains("secret of the app") && bed.app.lock().unwrap().is_empty(), "{what}: {answer}");
            assert!(answer.contains("HTTP/1.1 401"), "{what}: the second request comes to the gate: {answer}");
        }
    }
}

/// The address at which an authority asks for a token is open at other proxies, and was a way past their protection.
#[test]
fn the_address_of_the_authority_is_no_way_past_the_gate() {
    let mut settings = users();
    settings["require"] = json!(["/*"]);
    let bed = Bed::app(&settings);
    for target in ["/.well-known/acme-challenge/x", "/.well-known/acme-challenge/", "/.well-known/acme-challenge/../../members/", "/.well-known/acme-challenge/%2e%2e/%2e%2e/members/", "/.well-known/acme-challenge/x?rest_route=/wp/v2/posts", "/.well-known/acme-challenge/x/members"] {
        for method in ["GET", "HEAD", "POST"] {
            never_reaches_the_app(&bed, target, format!("{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
        }
    }
}

#[test]
fn what_comes_after_a_request_with_a_body_that_is_not_read_is_no_request() {
    let bed = Bed::app(&users());
    let next = format!("GET /open-page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n");
    let ask = |method: &str, path: &str, more: &str| talk_as(bed.nodes[0].addr, VISITOR, format!("{method} {path} HTTP/1.1\r\nHost: {HOST}\r\n{more}\r\n{next}").as_bytes());
    let length = next.len();
    for path in ["/_azl/azl.js", "/_azl/auth/sign-in", "/_azl/auth/sign-in.css", "/_azl/auth/account", "/_azl/auth/mail", "/_azl/auth/callback?code=a&state=b"] {
        for method in ["GET", "HEAD"] {
            for more in [format!("Content-Length: {length}\r\n"), "Transfer-Encoding: chunked\r\n".to_string(), format!("Content-Length : {length}\r\n"), format!("Content-Length: 0\r\nContent-Length: {length}\r\n"), "Connection: Close\r\n".to_string()] {
                let answer = ask(method, path, &more);
                assert_eq!(answer.matches("HTTP/1.1 ").count(), 1, "{method} {path} {more}: {answer}");
                assert!(answer.to_ascii_lowercase().contains("connection: close"), "{method} {path} {more}: {answer}");
            }
        }
    }
    for more in ["Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n".to_string(), format!("Content-Type: application/json\r\nContent-Length: 2\r\nContent-Length: {length}\r\n"), format!("Content-Type: application/json\r\nContent-Length : {length}\r\n")] {
        assert_eq!(ask("POST", "/_azl/auth/token", &more).matches("HTTP/1.1 ").count(), 1, "{more}");
    }
    assert!(bed.app.lock().unwrap().is_empty(), "{:?}", bed.app.lock().unwrap());
    // Without a body the next one is a request.
    let answer = ask("GET", "/_azl/azl.js", "Content-Length: 0\r\n");
    assert!(answer.matches("HTTP/1.1 ").count() == 2 && answer.contains("secret of the app"), "{answer}");
}

#[test]
fn a_signed_in_visitor_reaches_the_app_which_sees_none_of_the_cookies_of_the_sign_in() {
    let bed = Bed::app(&users());
    let mut browser = bed.browser();
    assert_eq!(browser.sign_in("anna", "test12345").status, 200);
    browser.cookies.insert("theme".to_string(), "dark".to_string());
    let page = browser.open("/members/x?a=1");
    assert!(page.status == 200 && page.body.contains("secret of the app"), "{page:?}");
    assert!(page.headers.iter().any(|(name, value)| name == "Cache-Control" && value.contains("private")), "{page:?}");
    assert_eq!(*bed.app.lock().unwrap(), ["GET /members/x?a=1 theme=dark"]);
    browser.cookies.remove("theme");
    browser.open("/open-page");
    assert_eq!(bed.app.lock().unwrap().last().unwrap(), "GET /open-page -");
    assert!(browser.open("/static/a.css").status == 200);
}

#[test]
fn a_page_of_an_app_behind_the_gate_is_never_kept_for_the_next_visitor() {
    let bed = Bed::app_with(&users(), "\n[app_cache]\nttl = \"60s\"\n");
    let (mut anna, mut bob) = (bed.browser(), bed.browser());
    assert_eq!((anna.sign_in("anna", "test12345").status, bob.sign_in("bob", "apache pw").status), (200, 200));
    for browser in [&mut anna, &mut bob] {
        assert!(browser.open("/members/x").body.contains("secret of the app") && browser.open("/open-page").body.contains("secret of the app"));
    }
    assert_eq!(*bed.app.lock().unwrap(), ["GET /members/x -", "GET /open-page -", "GET /members/x -"], "the page for everybody comes from the cache the second time, the other one does not");
}

#[test]
fn a_site_that_is_closed_as_a_whole_is_closed_for_statements_too() {
    for (require, open) in [(json!(["/members/*"]), true), (json!(["/*"]), false), (json!(["/members/*", "/_azl/sql"]), false)] {
        let mut settings = users();
        settings["require"] = require.clone();
        let bed = Bed::new(1, &settings);
        let claims = |token: Option<&str>| bed.nodes[0].shared.visitor.claims(token, None, bed.now());
        assert_eq!(claims(None).is_ok(), open, "{require}");
        let mut browser = bed.browser();
        browser.sign_in("anna", "test12345");
        assert!(claims(Some(&browser.token().unwrap())).unwrap().signed_in, "{require}");
    }
    let mut team = json!({"mode": "team", "team": [{"id": "anna", "email": "anna@example.org"}]});
    assert!(Bed::new(1, &team).nodes[0].shared.visitor.claims(None, None, NOW).is_err(), "a team has the whole site");
    team["mode"] = json!("anonymous");
    assert!(Bed::new(1, &team).nodes[0].shared.visitor.claims(None, None, NOW).is_ok());
}

// ---- what a version closes itself

/// `access` of `azproxy.json` with this mode for `/members/*`.
fn closes(mode: &str) -> String {
    format!("\n[[rewrite]]\nfrom = \"/open\"\nto = \"/members/index.html\"\n\n[access]\nmode = \"{mode}\"\nrequire = [\"/members/*\"]\n")
}

/// Settings of `users` that close another folder than the version does.
fn other_folder() -> Value {
    let mut settings = users();
    settings["require"] = json!(["/other/*"]);
    settings
}

/// The status of a page as a browser asks for it, and whether the text of the closed site came with it.
fn seen(browser: &mut Browser<'_>, path: &str) -> (u16, bool) {
    let reply = browser.open(path);
    assert!(reply.status == 200 || !reply.body.contains("<h1>members</h1>"), "{path}: {reply:?}");
    (reply.status, reply.body.contains(crate::visitor::stranger::CLOSED))
}

#[test]
fn a_version_that_closes_a_folder_is_closed_whatever_the_settings_say() {
    let anonymous = json!({"mode": "anonymous"});
    for (settings, mode, status) in [
        // No sign-in, or one of another kind: nobody gets it.
        (&anonymous, "passkeys", 503),
        (&other_folder(), "passkeys", 503),
        // The sign-in that it asks for, with a rule of its own that forgets the folder.
        (&other_folder(), "users", 303),
        (&json!({"mode": "passkeys", "require": "nothing"}), "passkeys", 303),
    ] {
        let bed = Bed::with(1, settings, "static", &closes(mode));
        for path in ["/members/", "/members/index.html", "/MEMBERS/", "/%6dembers/", "//members/", "/members/nothing-there", "/open"] {
            assert_eq!(seen(&mut bed.browser(), path), (status, status == 503), "{mode} {path} {settings}");
        }
        for path in ["/", "/style.css"] {
            assert_eq!(seen(&mut bed.browser(), path).0, 200, "{mode} {path} {settings}");
        }
    }
    // Before anybody made settings.
    let mut bed = Bed::with(1, &anonymous, "static", &closes("passkeys"));
    std::fs::remove_file(crate::visitor::access::file(&bed.nodes[0].store)).unwrap();
    let _ = std::fs::remove_file(bed.nodes[0].store.access_state_file());
    let node = bed.start(Store::new(bed.nodes[0].store.proxy_root()));
    assert!(node.shared.visitor.site().is_none() && !node.shared.visitor.is_broken());
    bed.nodes[0] = node;
    assert_eq!((seen(&mut bed.browser(), "/members/"), seen(&mut bed.browser(), "/")), ((503, true), (200, false)));
}

#[test]
fn who_signed_in_the_way_the_version_asks_for_gets_the_folder_and_nobody_else_does() {
    let bed = Bed::with(1, &other_folder(), "static", &closes("users"));
    let mut anna = bed.browser();
    anna.sign_in("anna", "test12345");
    let page = anna.open("/members/");
    assert!(page.status == 200 && page.header("Cache-Control").unwrap().contains("private"), "{page:?}");
    assert_eq!(bed.browser().send("GET", "/members/", &[], None).status, 401);
    // A session of another kind is not the one that the version means.
    let bed = Bed::with(1, &other_folder(), "static", &closes("passkeys"));
    let mut anna = bed.browser();
    assert_eq!(anna.sign_in("anna", "test12345").status, 200);
    assert_eq!(seen(&mut anna, "/members/"), (503, true));
}

#[test]
fn an_app_is_not_asked_for_a_folder_that_its_version_closes() {
    let bed = Bed::app_with(&json!({"mode": "anonymous"}), "\n[access]\nmode = \"passkeys\"\nrequire = [\"/members/*\", \"/report.php\"]\n");
    for path in ["/members/", "/members/x?a=1", "/report.php", "/report.php/x", "/index.php/members/x"] {
        assert_eq!(seen(&mut bed.browser(), path), (503, true), "{path}");
    }
    assert!(bed.app.lock().unwrap().is_empty(), "{:?}", bed.app.lock().unwrap());
    assert_eq!(seen(&mut bed.browser(), "/other").0, 200);
}

/// While two versions share the visitors, what one of them closes is closed; a preview closes nothing of the live site.
#[test]
fn a_version_beside_the_live_one_closes_its_paths_and_a_preview_does_not() {
    let anonymous = json!({"mode": "anonymous"});
    let (bed, closed) = (Bed::new(1, &anonymous), Bed::with(1, &anonymous, "static", &closes("passkeys")));
    let (open, closed) = (bed.nodes[0].shared.get().unwrap(), closed.nodes[0].shared.get().unwrap());
    assert!(closed_in(&closed, "/members/index.html") && !closed_in(&closed, "/style.css") && !closed_in(&open, "/members/index.html"));
    let picture = crate::rollout::Picture { host: HOST.to_string(), ..crate::rollout::Picture::default() };
    for (new, old) in [(&open, &closed), (&closed, &open)] {
        let split = Some(crate::rollout::Split { new: Arc::clone(new), old: Arc::clone(old), percent: 100 });
        bed.nodes[0].shared.set_picture(crate::rollout::Picture { split, ..picture.clone() });
        assert_eq!((seen(&mut bed.browser(), "/members/").0, seen(&mut bed.browser(), "/style.css").0), (503, 200));
    }
    let preview = crate::rollout::Preview { token: [7; crate::plan::HASH_BYTES], until: NOW + 600, site: Arc::clone(&closed), of_key: false };
    bed.nodes[0].shared.set_picture(crate::rollout::Picture { previews: vec![preview], ..picture });
    assert_eq!(seen(&mut bed.browser(), "/members/").0, 200);
}

#[test]
fn what_a_version_closes_is_closed_at_the_other_host_too() {
    let anonymous = json!({"mode": "anonymous"});
    let page = |bed: &Bed, path: &str| talk_as(bed.nodes[0].addr, VISITOR, format!("GET {path} HTTP/1.1\r\nHost: {WWW}\r\nAccept: text/html\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\nConnection: close\r\n\r\n").as_bytes());
    for (settings, status) in [(&anonymous, "HTTP/1.1 503"), (&other_folder(), "HTTP/1.1 303")] {
        let (main, www) = (Bed::with(1, settings, "static", &closes("users")), Bed::new(1, &anonymous));
        both_hosts(&main, &www);
        let answer = page(&www, "/members/");
        assert!(answer.starts_with(status) && !answer.contains("<h1>members</h1>"), "{answer}");
        assert!(page(&www, "/style.css").starts_with("HTTP/1.1 200"));
    }
}

#[test]
fn a_version_that_closes_the_statements_takes_them_from_who_has_signed_in_only() {
    let version = |mode: &str, require: &str| format!("\n[access]\nmode = \"{mode}\"\nrequire = [\"{require}\"]\n");
    for (mode, require, stranger, member) in [("users", "/members/*", true, true), ("users", "/*", false, true), ("users", "/_azl/*", false, true), ("passkeys", "/*", false, false)] {
        let bed = Bed::with(1, &other_folder(), "static", &version(mode, require));
        let shared = &bed.nodes[0].shared;
        assert_eq!((may_send_statements(shared, false), may_send_statements(shared, true)), (stranger, member), "{mode} {require}");
    }
}

#[test]
fn a_script_behind_the_gate_is_reached_with_nothing_behind_its_name() {
    let mut settings = users();
    settings["require"] = json!(["/report.php", "/shop"]);
    let bed = Bed::app(&settings);
    for target in ["/report.php", "/report.php/", "/report.php/x", "/REPORT.php/x.y/z", "/report%2ephp/x", "//report.php/x", "/shop/index.php/x", "/shop/x", "/shop/x/y.css", "/open#/../shop"] {
        for method in ["GET", "POST"] {
            never_reaches_the_app(&bed, target, format!("{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
        }
    }
    assert!(bed.browser().open("/report.phpx").body.contains("secret of the app"), "another page is open");
}

#[test]
fn a_version_of_files_beside_an_app_is_private_behind_the_gate_too() {
    let (bed, files) = (Bed::app(&users()), Bed::with(1, &users(), "static", "\n[[header]]\nmatch = \"/*\"\nset = { Cache-Control = \"max-age=600, s-maxage=900\" }\n"));
    let (old, new) = (bed.nodes[0].shared.get().unwrap(), files.nodes[0].shared.get().unwrap());
    bed.nodes[0].shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), split: Some(crate::rollout::Split { new, old, percent: 100 }), ..crate::rollout::Picture::default() });
    let mut browser = bed.browser();
    assert_eq!(browser.open("/members/").status, 303);
    browser.sign_in("anna", "test12345");
    let page = browser.open("/members/");
    assert!(page.body.contains("<h1>members</h1>") && bed.app.lock().unwrap().is_empty(), "the visitor has the version of files: {page:?}");
    assert_eq!(page.header("Cache-Control"), Some("private, max-age=600"), "{page:?}");
}

/// A site that everybody saw may have left a worker in browsers. With a sign-in it is told to go, or it would show the old pages for good.
#[test]
fn a_browser_that_kept_a_site_from_before_its_sign_in_is_told_to_keep_nothing() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    for signed_in in [false, true] {
        if signed_in {
            browser.sign_in("anna", "test12345");
        }
        let version = browser.send("GET", "/_azl/version", &[], None);
        assert_eq!((version.status, version.body.as_str()), (200, r#"{"kill":{"do":"off"}}"#));
        let worker = browser.send("GET", "/_azl/sw.js", &[], None);
        assert_eq!((worker.status, worker.body.as_str(), worker.header("Service-Worker-Allowed")), (200, crate::webclient::desk::OFF, Some("/")), "without the header the browser refuses it");
        for path in ["/_azl/start.js", "/_azl/rt/0a/php.wasm", "/_azl/app/77.pak", "/_azl/statements.toml", "/_azl/m/0123.json", "/_azl//version"] {
            assert_eq!(browser.send("GET", path, &[], None).status, 404, "{path}");
        }
    }
}

/// The site of `main` at its host and the one of `www` at the other host that both name, on the proxy of `www`.
fn both_hosts(main: &Bed, www: &Bed) {
    let node = &www.nodes[0];
    node.sites.remove(HOST);
    node.sites.add(WWW, Arc::clone(&node.shared));
    node.sites.add(HOST, Arc::clone(&main.nodes[0].shared));
}

#[test]
fn what_is_closed_at_one_host_of_a_site_is_closed_at_the_other_one() {
    let anonymous = json!({"mode": "anonymous"});
    let page = |bed: &Bed, method: &str, path: &str| talk_as(bed.nodes[0].addr, VISITOR, format!("{method} {path} HTTP/1.1\r\nHost: {WWW}\r\nAccept: text/html\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\nConnection: close\r\n\r\n").as_bytes());
    for app in [false, true] {
        for never_had_settings in [false, true] {
            let main = Bed::new(1, &users());
            let mut www = if app { Bed::app(&anonymous) } else { Bed::new(1, &anonymous) };
            if never_had_settings {
                std::fs::remove_file(crate::visitor::access::file(&www.nodes[0].store)).unwrap();
                let _ = std::fs::remove_file(www.nodes[0].store.access_state_file());
                let node = www.start(Store::new(www.nodes[0].store.proxy_root()));
                assert!(node.shared.visitor.site().is_none() && !node.shared.visitor.is_broken());
                www.nodes[0] = node;
            }
            assert!(page(&www, "GET", "/members/").starts_with("HTTP/1.1 200"), "alone it is a site for everybody");
            www.app.lock().unwrap().clear();
            both_hosts(&main, &www);
            // A person is led to the host with the settings, a session belongs to it; everybody else is told that there is none.
            let answer = page(&www, "GET", "/members/x?a=1");
            assert!(answer.starts_with("HTTP/1.1 303") && answer.contains(&format!("Location: https://{HOST}/members/x?a=1\r\n")), "{answer}");
            for (method, path) in [("HEAD", "/members/"), ("POST", "/members/"), ("GET", "/MEMBERS/"), ("GET", "//members/x"), ("GET", "/_azl/x")] {
                let answer = page(&www, method, path);
                assert!(!answer.starts_with("HTTP/1.1 200") && !answer.contains("<h1>members</h1>") && !answer.contains("secret of the app"), "{method} {path}: {answer}");
            }
            assert!(www.app.lock().unwrap().is_empty(), "{:?}", www.app.lock().unwrap());
            assert!(page(&www, "GET", "/style.css").starts_with("HTTP/1.1 200"), "what is open there is open here");
            // Settings that cannot be read close both.
            let broken = Bed::new(1, &users());
            let file = crate::visitor::access::file(&broken.nodes[0].store);
            std::fs::write(&file, "nonsense").unwrap();
            www.nodes[0].sites.add(HOST, Arc::clone(&broken.start(Store::new(broken.nodes[0].store.proxy_root())).shared));
            assert!(page(&www, "GET", "/style.css").starts_with("HTTP/1.1 503"));
            www.nodes[0].sites.remove(HOST);
            assert!(page(&www, "GET", "/members/").starts_with("HTTP/1.1 200"), "a host that does not run here closes nothing");
        }
    }
}

#[test]
fn a_rewrite_of_a_site_of_files_leads_nowhere_past_the_gate() {
    let mut settings = users();
    settings["require"] = json!(["/index.html", "/members"]);
    let bed = Bed::with(1, &settings, "static", "\n[[rewrite]]\nfrom = \"/*\"\nto = \"/index.html\"\n");
    let mut browser = bed.browser();
    for path in ["/_azl/x", "/", "/anything", "/index.html", "/INDEX.html", "/members", "/members/", "/members/index.html"] {
        let reply = browser.open(path);
        assert!(matches!(reply.status, 303 | 404) && !reply.body.contains("<h1>"), "{path}: {reply:?}");
    }
    browser.sign_in("anna", "test12345");
    assert!(browser.open("/anything").body.contains("front") && browser.open("/members/").body.contains("members"));
}

#[test]
fn a_new_password_or_a_deleted_row_closes_the_gate_within_minutes() {
    let bed = Bed::new(1, &users());
    let (mut thief, mut anna) = (bed.browser(), bed.browser());
    anna.sign_in("anna", "test12345");
    thief.cookies = anna.cookies.clone();
    assert_eq!(thief.open("/members/").status, 200);
    let asked = bed.database.asked.lock().unwrap().len();
    thief.open("/members/");
    assert_eq!(bed.database.asked.lock().unwrap().len(), asked, "the row is not read for every request");
    bed.database.rows.lock().unwrap()[0] = person(7, "anna", "anna@example.org", BCRYPT, "editors");
    bed.wait(RECHECK_SECONDS);
    assert_eq!((thief.open("/members/").status, thief.open("/_azl/auth/account").status), (303, 303));
    // The page of the sign-in does not send such a visitor back: that would go in circles.
    assert_eq!(thief.open("/_azl/auth/sign-in?to=%2Fmembers%2F").status, 200);
    bed.database.rows.lock().unwrap()[0] = person(7, "anna", "anna@example.org", PHPASS, "editors");
    assert_eq!(thief.open("/members/").status, 303, "what has ended does not begin again");
}

#[test]
fn a_database_that_is_away_keeps_the_ones_inside_for_an_hour_and_lets_nobody_in() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    browser.open("/members/");
    *bed.database.down.lock().unwrap() = true;
    bed.wait(RECHECK_SECONDS + 1);
    assert_eq!(browser.open("/members/").status, 200);
    bed.wait(DATABASE_AWAY_SECONDS);
    let reply = browser.open("/members/");
    assert!(reply.status == 503 && !reply.body.contains("members"), "{reply:?}");
    *bed.database.down.lock().unwrap() = false;
    assert_eq!(browser.open("/members/").status, 200);
}

#[test]
fn a_link_and_a_redirect_name_the_site_and_never_the_host_of_a_request() {
    let bed = Bed::new(1, &with_mail());
    for host in ["evil.example", "site.example.org:8443", "site.example.org.evil.example", "evil.example:443"] {
        let origin = format!("https://{host}");
        let headers = [("Content-Type", "application/json"), ("Origin", origin.as_str()), ("Sec-Fetch-Site", "same-origin")];
        let reply = bed.browser().send_to(host, "POST", "/_azl/auth/mail", &headers, Some(r#"{"email":"anna@example.org"}"#));
        assert_eq!((reply.status, reply.body.as_str()), (421, r#"{"error":"host"}"#), "{host}");
        assert_eq!(bed.browser().send_to(host, "GET", "/_azl/auth/sign-in", &[], None).status, 421, "{host}");
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(bed.mails.lock().unwrap().is_empty());
    // The port of HTTPS is the site too.
    let headers = [("Content-Type", "application/json"), ("Origin", ORIGIN)];
    assert_eq!(bed.browser().send_to("site.example.org:443", "POST", "/_azl/auth/mail", &headers, Some(r#"{"email":"anna@example.org"}"#)).status, 200);
    assert!(link_of(&bed, 1).1.starts_with("/_azl/auth/mail?t="));
    let bed = Bed::new(1, &provider("idp"));
    assert_eq!(bed.browser().send_to("evil.example", "GET", "/_azl/auth/idp", &[], None).status, 421);
}

#[test]
fn the_origin_of_a_site_is_made_from_its_name() {
    let origin = |authority: &str, secure: bool, port: u16| origin_of("shop.example.org", authority, secure, Some(port));
    assert_eq!(origin("shop.example.org", false, 8080).as_deref(), Some("https://shop.example.org"), "behind a TLS front");
    assert_eq!(origin("SHOP.example.org:443", true, 443).as_deref(), Some("https://shop.example.org"));
    assert_eq!(origin("shop.example.org:8443", true, 8443).as_deref(), Some("https://shop.example.org:8443"));
    for (authority, secure, port) in [("shop.example.org:8443", true, 443), ("shop.example.org:8080", false, 8080), ("evil.example", true, 443), ("shop.example.org:x", true, 443), ("shop.example.org:", true, 443), ("shop.example.org:443:443", true, 443), ("", false, 80)] {
        assert_eq!(origin(authority, secure, port), None, "{authority}");
    }
    assert_eq!(origin_of("shop.localhost", "shop.localhost:18081", false, Some(18081)).as_deref(), Some("http://shop.localhost:18081"));
}

#[test]
fn the_tries_on_an_account_are_counted_however_it_is_written() {
    let bed = Bed::new(1, &users());
    // The database takes the name in any case and the address for the same row.
    for login in ["anna", "ANNA", "Anna", "anna@example.org", "ANNA@example.org"] {
        assert_eq!(bed.browser().sign_in(login, "nope").status, 401, "{login}");
    }
    assert_eq!(bed.browser().sign_in("aNNa", "test12345").status, 429);
}

#[test]
fn strangers_who_guess_do_not_shut_a_person_out_of_the_own_browser() {
    let bed = Bed::new(1, &users());
    let mut own = bed.browser();
    own.sign_in("anna", "test12345");
    own.post("/_azl/auth/sign-out", &json!({}));
    for _ in 0..6 {
        bed.browser().sign_in("anna", "nope");
    }
    assert_eq!(bed.browser().sign_in("anna", "test12345").status, 429);
    assert_eq!(own.sign_in("anna", "test12345").status, 200, "the browser in which she has signed in before");
    let known = own.cookies["__Host-azl-known"].clone();
    let mut other = bed.browser();
    other.cookies.insert("__Host-azl-known".to_string(), known);
    for _ in 0..5 {
        other.sign_in("bob", "nope");
    }
    assert_eq!(other.sign_in("bob", "apache pw").status, 429);
    assert_eq!(bed.browser().sign_in("bob", "apache pw").status, 429, "it is known for her and for nobody else: the tries on bob are the ones of the address");
}

#[test]
fn answers_that_are_made_up_stop_nobody_and_are_counted() {
    let bed = Bed::new(1, &passkeys("open"));
    let device = Device::new(b"phone-1");
    register(&mut bed.browser(), &device, "");
    let junk = |browser: &mut Browser<'_>, id: usize| {
        browser.post("/_azl/auth/passkey/start", &json!({"for": "in"}));
        browser.post("/_azl/auth/passkey/finish", &json!({"id": base64url(&id.to_be_bytes()), "clientData": "e30", "authData": "AAAA", "signature": "AAAA"})).status
    };
    let mut browser = bed.browser();
    assert_eq!(junk(&mut browser, 0), 403);
    // The challenge is not used up by it.
    let start = browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).json();
    browser.post("/_azl/auth/passkey/finish", &json!({"id": base64url(b"phone-1"), "clientData": "e30", "authData": "AAAA", "signature": "AAAA"}));
    assert_eq!(browser.post("/_azl/auth/passkey/finish", &device.answer(&start)).status, 200);
    let many: Vec<u16> = (1..80).map(|id| junk(&mut browser, id)).collect();
    assert_eq!(many.last(), Some(&429));
}

#[test]
fn a_sign_out_that_was_not_written_down_is_not_called_one() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    let file = crate::visitor::journal::file(&bed.nodes[0].store);
    // The list on the disk is damaged: nothing can be added to it.
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "nonsense").unwrap();
    // Not at the first try and not at a later one, though this server does not take the cookie any more.
    for everywhere in [false, true, false] {
        let reply = browser.post("/_azl/auth/sign-out", &json!({"everywhere": everywhere}));
        assert_eq!((reply.status, reply.json()["error"].as_str()), (503, Some("sign-out-failed")));
    }
    assert!(browser.cookies.contains_key(SESSION_COOKIE), "the visitor can try again");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(browser.post("/_azl/auth/sign-out", &json!({})).status, 200);
}

#[test]
fn a_passkey_is_added_by_a_fresh_session_that_is_still_there() {
    let bed = Bed::new(1, &passkeys("open"));
    let (phone, laptop) = (Device::new(b"phone"), Device::new(b"laptop"));
    let mut anna = bed.browser();
    register(&mut anna, &phone, "");
    // A thief has the cookie and begins; she signs out everywhere; the thief goes on.
    let mut thief = bed.browser();
    thief.cookies = anna.cookies.clone();
    let start = thief.post("/_azl/auth/passkey/start", &json!({"for": "new"}));
    assert_eq!(start.status, 200, "{start:?}");
    anna.post("/_azl/auth/sign-out", &json!({"everywhere": true}));
    let late = thief.post("/_azl/auth/passkey/finish", &laptop.make(&start.json()));
    assert_eq!((late.status, late.json()["error"].as_str()), (403, Some("again")));
    bed.wait(1);
    assert_eq!(enter(&mut bed.browser(), &laptop).status, 403);
    // An old session does not begin it at all.
    let mut anna = bed.browser();
    assert_eq!(enter(&mut anna, &phone).status, 200);
    bed.wait(FRESH_SECONDS);
    assert_eq!(anna.post("/_azl/auth/passkey/start", &json!({"for": "new"})).json()["error"], "again");
    assert_eq!(anna.open("/_azl/auth/sign-in?again=1&to=%2F_azl%2Fauth%2Faccount").status, 200, "the page to prove it once more");
    assert_eq!(enter(&mut anna, &phone).status, 200);
    assert_eq!(register(&mut anna, &laptop, "").status, 200);
}

#[test]
fn a_team_with_a_provider_has_no_second_way_in() {
    let bed = Bed::new(1, &team(true));
    let mut browser = bed.browser();
    assert_eq!(browser.post("/_azl/auth/passkey/start", &json!({"for": "in"})).status, 404);
    assert!(!browser.open("/_azl/auth/sign-in").body.contains("passkey"));
}

#[test]
fn a_pattern_in_capitals_closes_the_page_too() {
    let mut settings = users();
    settings["require"] = json!(["/Members/*"]);
    let bed = Bed::new(1, &settings);
    for path in ["/members/index.html", "/Members/index.html"] {
        assert_eq!(bed.browser().open(path).status, 303, "{path}");
    }
}

#[test]
fn the_address_of_a_visitor_behind_a_front_that_does_not_name_it_is_not_known() {
    let ip = |text: &str| Some(text.parse::<IpAddr>().unwrap());
    for own in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
        assert_eq!(visitor_address(ip(own), "shop.example.org"), None);
        assert!(visitor_address(ip(own), "shop.localhost").is_some());
    }
    assert_eq!(visitor_address(ip("203.0.113.9"), "shop.example.org"), ip("203.0.113.9"));
}

#[test]
fn a_page_for_signed_in_visitors_is_private_whatever_the_rules_of_the_site_say() {
    let bed = Bed::with(1, &users(), "static", "\n[[header]]\nmatch = \"/*\"\nset = { Cache-Control = \"public, max-age=600\" }\n");
    let mut browser = bed.browser();
    assert_eq!(browser.open("/style.css").header("Cache-Control"), Some("public, max-age=600"));
    browser.sign_in("anna", "test12345");
    let page = browser.open("/members/");
    assert_eq!((page.status, page.header("Cache-Control")), (200, Some("private, max-age=600")), "{page:?}");
}

#[test]
fn a_shorter_life_ends_the_sessions_that_are_on() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    let mut settings = users();
    settings["session_hours"] = json!(1);
    bed.change(&Change::Settings(settings));
    bed.wait(3_599);
    assert_eq!(browser.open("/members/").status, 200);
    bed.wait(1);
    assert_eq!((browser.open("/members/").status, browser.token()), (303, None));
}

#[test]
fn a_sign_out_holds_when_the_sessions_are_made_longer_again() {
    for late in [false, true] {
        let bed = Bed::new(1, &users());
        let mut browser = bed.browser();
        browser.sign_in("anna", "test12345");
        let stolen = browser.cookies.clone();
        let hours = |hours: u64| {
            let mut settings = users();
            settings["session_hours"] = json!(hours);
            bed.change(&Change::Settings(settings));
        };
        hours(1);
        // Also when the shorter life has ended it already: the visitor is told that it is over.
        bed.wait(if late { 3_700 } else { 10 });
        assert_eq!(browser.post("/_azl/auth/sign-out", &json!({})).status, 200);
        bed.wait(7_200);
        // What has ended is cleared away, as in every round with a peer.
        crate::visitor::journal::update(&bed.nodes[0].store, |journal| {
            journal.prune(bed.now());
            Ok(())
        })
        .unwrap()
        .0
        .unwrap();
        hours(168);
        let mut thief = bed.browser();
        thief.cookies = stolen;
        assert_eq!(thief.open("/members/").status, 303, "late: {late}");
    }
}

#[test]
fn a_sign_out_everywhere_holds_on_a_server_whose_clock_is_behind_and_when_the_disk_does_not_take_it() {
    let bed = Bed::new(1, &users());
    let mut browser = bed.browser();
    browser.sign_in("anna", "test12345");
    let stolen = browser.cookies.clone();
    bed.clock.fetch_sub(30, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(browser.post("/_azl/auth/sign-out", &json!({"everywhere": true})).status, 200);
    let mut thief = bed.browser();
    thief.cookies = stolen;
    for _ in 0..3 {
        assert_eq!(thief.open("/members/").status, 303);
        bed.wait(30);
    }
    // The disk is full, or the folder is not ours any more: the visitor is told, and this server holds it all the same.
    let mut browser = bed.browser();
    browser.sign_in("bob", "apache pw");
    let stolen = browser.cookies.clone();
    let folder = crate::visitor::journal::file(&bed.nodes[0].store);
    std::fs::write(&folder, "nonsense").unwrap();
    assert_eq!(browser.post("/_azl/auth/sign-out", &json!({"everywhere": true})).status, 503);
    let mut thief = bed.browser();
    thief.cookies = stolen;
    assert_eq!(thief.open("/members/").status, 303);
    std::fs::remove_file(&folder).unwrap();
}

#[test]
fn a_connection_goes_on_after_the_question_for_the_token_and_the_next_request_is_read_whole() {
    let bed = Bed::new(1, &users());
    let ask = |more: &str| format!("POST /_azl/auth/token HTTP/1.1\r\nHost: {HOST}\r\nOrigin: {ORIGIN}\r\nContent-Type: application/json\r\n{more}Content-Length: 2\r\n\r\n{{}}");
    let answer = talk_as(bed.nodes[0].addr, VISITOR, format!("{}{}", ask(""), ask("Connection: close\r\n")).as_bytes());
    assert_eq!(answer.matches("HTTP/1.1 200 OK").count(), 2, "{answer}");
    assert_eq!((answer.matches("Connection: keep-alive").count(), answer.matches("Connection: close").count()), (1, 1), "{answer}");
}

/// A relay with the one approved statement [`PRIVATE`] on the site of `bed`; its handle.
fn with_a_statement(bed: &Bed) -> String {
    use crate::{
        relay::{service::SiteRelay, store::RelayConfig, Relay},
        sqlgate::{
            allowlist::{Allowlist, Entry},
            normalize::{normalize, Dialect, Limits as TextLimits},
        },
    };
    let entry = Entry::from_source(&normalize(PRIVATE, Dialect::default(), TextLimits::default()).unwrap(), "one", "main", "test", &[1; 32]).unwrap();
    let handle = entry.handle.clone();
    let mut list = Allowlist::new(false, 10);
    list.insert(entry).unwrap();
    let relay = Relay::new(RelayConfig::default(), list, Arc::clone(&bed.database) as Arc<dyn crate::relay::backend::SqlBackend>, None);
    bed.nodes[0].shared.set_relay(Some(Arc::new(SiteRelay::for_visitors(Arc::new(relay)))));
    handle
}

static PRIVATE: &str = "SELECT a FROM private";

/// How often the statement came to the database of `bed`.
fn ran(bed: &Bed) -> usize {
    bed.database.asked.lock().unwrap().iter().filter(|asked| *asked == PRIVATE).count()
}

/// The host that is open answers a stranger what the one that is closed keeps, when each looks at its own settings only.
#[test]
fn a_statement_that_is_closed_at_one_host_of_a_site_is_closed_at_the_other_one() {
    let mut whole = users();
    whole["require"] = json!(["/*"]);
    let mut statements = users();
    statements["require"] = json!(["/_azl/sql"]);
    for (settings, open) in [(users(), true), (whole, false), (statements, false)] {
        let (main, www) = (Bed::new(1, &settings), Bed::new(1, &json!({"mode": "anonymous"})));
        let handle = with_a_statement(&www);
        let body = json!({"handle": handle, "args": []}).to_string();
        let ask = |bed: &Bed, more: &str| {
            let before = ran(bed);
            let answer = talk_as(bed.nodes[0].addr, VISITOR, format!("POST /_azl/sql HTTP/1.1\r\nHost: {WWW}\r\nOrigin: http://{WWW}\r\nContent-Type: application/json\r\n{more}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            (answer.starts_with("HTTP/1.1 401"), ran(bed) - before)
        };
        assert_eq!(ask(&www, ""), (false, 1), "alone it is a site for everybody");
        both_hosts(&main, &www);
        assert_eq!(ask(&www, ""), if open { (false, 1) } else { (true, 0) }, "{settings}");
        assert_eq!(ask(&www, "Authorization: Bearer made-up\r\n"), (true, 0), "{settings}: a token of nobody");
        // Settings that cannot be read close both.
        let broken = Bed::new(1, &users());
        std::fs::write(crate::visitor::access::file(&broken.nodes[0].store), "nonsense").unwrap();
        www.nodes[0].sites.add(HOST, Arc::clone(&broken.start(Store::new(broken.nodes[0].store.proxy_root())).shared));
        assert_eq!(ask(&www, ""), (true, 0), "{settings}: beside a site whose settings are damaged");
        www.nodes[0].sites.remove(HOST);
        assert_eq!(ask(&www, ""), (false, 1), "a host that does not run here closes nothing");
    }
}

/// What a request for the WebSocket of `host` gets: `Some(0)` for one that is open, else the code it is closed with, or the status.
fn line_of(bed: &Bed, host: &str, token: Option<&str>) -> u16 {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(bed.nodes[0].addr).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    let protocols = token.map_or("azl.v1".to_string(), |token| format!("azl.v1, azl.token.{token}"));
    let ask = format!("GET /_azl/line HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nOrigin: http://{host}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: {protocols}\r\n\r\n");
    stream.write_all(&[proxy_header(VISITOR), ask.into_bytes()].concat()).unwrap();
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let status: u16 = String::from_utf8_lossy(&head).split(' ').nth(1).unwrap().parse().unwrap();
    if status != 101 {
        return status;
    }
    let mut frame = [0u8; 4];
    stream.read_exact(&mut frame).unwrap();
    if frame[0] == 0x88 { u16::from_be_bytes([frame[2], frame[3]]) } else { 0 }
}

/// The WebSocket asks the same question as the statement by POST: what is closed at one host of a site is closed at all of them.
#[test]
fn the_line_is_closed_where_the_statements_are() {
    let mut whole = users();
    whole["require"] = json!(["/*"]);
    let mut line = users();
    line["require"] = json!(["/_azl/line"]);
    let mut statements = users();
    statements["require"] = json!(["/_azl/sql"]);
    for (settings, open) in [(users(), true), (whole, false), (line, false), (statements, false)] {
        let (main, www) = (Bed::new(1, &settings), Bed::new(1, &json!({"mode": "anonymous"})));
        with_a_statement(&www);
        with_a_statement(&main);
        assert_eq!(line_of(&www, HOST, None), 404, "nobody has switched it on");
        main.nodes[0].sites.line().switch(HOST, true);
        assert_eq!(line_of(&main, HOST, None), if open { 0 } else { 4401 }, "{settings}: its own host");
        assert_eq!(line_of(&main, HOST, Some("made-up")), 4401, "{settings}: a token of nobody");
        let mut browser = main.browser();
        browser.sign_in("anna", "test12345");
        assert_eq!(line_of(&main, HOST, browser.token().as_deref()), 0, "{settings}: a visitor who signed in");
        both_hosts(&main, &www);
        www.nodes[0].sites.line().switch(WWW, true);
        assert_eq!(line_of(&www, WWW, None), if open { 0 } else { 4401 }, "{settings}: the other host");
        assert_eq!(line_of(&www, HOST, None), 404, "the switch is for each host");
        let broken = Bed::new(1, &users());
        std::fs::write(crate::visitor::access::file(&broken.nodes[0].store), "nonsense").unwrap();
        www.nodes[0].sites.add(HOST, Arc::clone(&broken.start(Store::new(broken.nodes[0].store.proxy_root())).shared));
        assert_eq!(line_of(&www, WWW, None), 4401, "{settings}: beside a site whose settings are damaged");
    }
}

/// The relay asks the sign-in who a visitor is: on a site that is closed as a whole a statement runs for nobody without a token.
#[test]
fn a_statement_runs_for_whom_the_sign_in_lets_in() {
    for (require, open) in [("/members/*", true), ("/*", false)] {
        let mut settings = users();
        settings["require"] = json!([require]);
        let bed = Bed::new(1, &settings);
        let body = json!({"handle": with_a_statement(&bed), "args": []}).to_string();
        // The bed listens without TLS, so the page of the site is one of http.
        let origin = format!("http://{HOST}");
        let mut browser = bed.browser();
        let ask = |browser: &mut Browser<'_>, token: Option<&str>| {
            let bearer = format!("Bearer {}", token.unwrap_or(""));
            let mut headers = vec![("Content-Type", "application/json"), ("Origin", origin.as_str())];
            if token.is_some() {
                headers.push(("Authorization", bearer.as_str()));
            }
            let before = ran(&bed);
            let status = browser.send("POST", "/_azl/sql", &headers, Some(&body)).status;
            (status == 401, ran(&bed) - before)
        };
        assert_eq!(ask(&mut browser, None), if open { (false, 1) } else { (true, 0) }, "{require}: nobody");
        assert_eq!(ask(&mut browser, Some("made-up")), (true, 0), "{require}: a token of nobody");
        browser.sign_in("anna", "test12345");
        let token = browser.token().unwrap();
        assert_eq!(ask(&mut browser, Some(&token)), (false, 1), "{require}: a visitor who signed in");
    }
}

/// Another server of the network passes a request for the app. Its settings may be older than the ones here, or missing: only when it says that
/// the visitor has signed in the path is open, else the settings of the server that runs the app are asked for a stranger.
#[test]
fn a_request_that_another_server_passes_is_for_a_stranger_unless_that_server_let_him_in() {
    use crate::app::{reach, Reach};
    let bed = Bed::app(&users());
    let shared = &bed.nodes[0].shared;
    let asked = |target: &str, signed_in: bool| {
        let request = raw::read_request(&mut std::io::Cursor::new(format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\nAccept: text/html\r\n\r\n")), 4096).unwrap();
        reach(shared, crate::peers::pass::Which::Live, &request, signed_in, bed.now())
    };
    for path in ["/members/", "/members/x?a=1", "/%6dembers/x"] {
        assert_eq!((asked(path, false), asked(path, true)), (Reach::Denied, Reach::Open), "{path}");
    }
    assert_eq!(asked("/open-page", false), Reach::Open);
}

use super::*;
use crate::{
    limits::Limits,
    sitemeta::{self, Mode, Options},
};

fn meta(more: &str) -> SiteMeta {
    let text = format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"shop.example.org\"]\nkind = \"static\"\n{more}");
    sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: "0.2.0".to_string() }, &Limits::default()).unwrap()
}

fn asks(more: &str) -> Asks {
    Asks::from_list(of_meta(&meta(more))).unwrap()
}

fn policy(text: &str) -> String {
    format!("\n[[header]]\nmatch = \"/*\"\nset = {{ Content-Security-Policy = \"{text}\" }}\n")
}

fn outgoing(asks: &Asks) -> Vec<String> {
    asks.of_group(Group::Outgoing).map(|ask| ask.words.join(" ")).collect()
}

#[test]
fn a_page_with_no_policy_asks_for_every_host() {
    let open = asks("");
    assert_eq!(open.of_group(Group::Host).map(|ask| ask.word(0).to_string()).collect::<Vec<_>>(), ["shop.example.org"]);
    assert_eq!(outgoing(&open), ["form *", "load *", "script *"]);
    // a policy for one path leaves the others open
    assert_eq!(outgoing(&asks("\n[[header]]\nmatch = \"/a/*\"\nset = { Content-Security-Policy = \"default-src 'none'; form-action 'none'\" }\n")), ["form *", "load *", "script *"]);
}

#[test]
fn a_policy_names_the_hosts_of_each_use() {
    let closed = asks(&policy("default-src 'self'; form-action 'self'"));
    assert!(outgoing(&closed).is_empty());
    let shop = asks(&policy("default-src 'self' data:; connect-src 'self' https://API.example.net:8443/v1; script-src 'self' 'unsafe-inline' cdn.example.com; form-action https://pay.example.com"));
    assert_eq!(outgoing(&shop), ["form pay.example.com", "load api.example.net:8443", "script cdn.example.com"]);
    // a scheme alone is every host, and it swallows the single ones
    assert_eq!(outgoing(&asks(&policy("default-src 'self'; img-src https:; connect-src api.example.net; form-action 'self'"))), ["load *"]);
    // no form-action: forms may go anywhere, whatever default-src says
    assert_eq!(outgoing(&asks(&policy("default-src 'none'"))), ["form *"]);
}

#[test]
fn the_new_ones_are_what_the_approved_set_does_not_cover() {
    let closed = asks(&policy("default-src 'self'; form-action 'self'"));
    let one = asks(&policy("default-src 'self'; connect-src api.example.net; form-action 'self'"));
    let open = asks("");
    let new: Vec<String> = one.new_over(&closed).into_iter().map(ToString::to_string).collect();
    assert_eq!(new, ["outgoing load api.example.net"]);
    assert!(closed.new_over(&one).is_empty(), "asking for less is not new");
    assert!(one.new_over(&open).is_empty(), "every host covers one host");
    assert_eq!(open.new_over(&one).len(), 3);
    // load does not cover script
    let load_any = asks(&policy("default-src *; script-src 'self'; form-action 'self'"));
    let script = asks(&policy("default-src 'self'; script-src cdn.example.com; form-action 'self'"));
    assert_eq!(script.new_over(&load_any).len(), 1);
}

#[test]
fn an_app_asks_for_its_program_its_secrets_its_storage_and_its_database() {
    let run = |memory: u64, quota: u64| {
        format!(
            "\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\", \"-t\", \"/app\"]\nport = \"auto\"\nworkdir = \"/app\"\nnetwork = \"loopback\"\nsecrets = [\"WP_SECRET\"]\nlimits = {{ memory_mb = {memory} }}\nmount = [{{ guest = \"/app\", from = \"tree\" }}, {{ guest = \"/data/db\", persist = \"db\", quota_mb = {quota} }}]\n\n[run.env]\nWP_SECRET = \"${{secret:WP_SECRET}}\"\n\n[relay]\nalias = \"main\"\nmode = \"handles\"\n",
            "a".repeat(64)
        )
    };
    let text = |memory, quota| format!("format = 2\n\n[site]\nname = \"Blog\"\nhosts = [\"blog.example.org\"]\nkind = \"wasix\"\n{}", run(memory, quota));
    let read = |text: String| Asks::from_list(of_meta(&sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: "0.2.0".to_string() }, &Limits::default()).unwrap())).unwrap();
    let small = read(text(256, 100));
    assert_eq!(small.of_group(Group::Secret).map(|ask| ask.word(0).to_string()).collect::<Vec<_>>(), ["DB_URL", "WP_SECRET"]);
    assert_eq!(small.of_group(Group::Database).filter(|ask| ask.amount.is_none()).map(|ask| ask.words.join(" ")).collect::<Vec<_>>(), ["main handles", "main write"]);
    assert_eq!(small.of_group(Group::Storage).map(ToString::to_string).collect::<Vec<_>>(), ["storage server db /data/db 100"]);
    assert!(small.of_group(Group::App).any(|ask| ask.word(0) == "program" && ask.word(1) == "php" && ask.word(2) == "8.3.38"));
    // the rules of the headers do not go with what the app answers, so they say nothing of where its pages reach
    assert_eq!(outgoing(&small), ["form *", "load *", "script *"]);
    let ruled = format!("{}{}", text(256, 100), policy("default-src 'self'; form-action 'self'"));
    assert_eq!(outgoing(&read(ruled)), ["form *", "load *", "script *"]);
    // each host that the app reaches is asked for by its name, and one more is new
    let reaching = |hosts: &str| read(text(256, 100).replace("network = \"loopback\"", &format!("network = \"loopback\"\nreach = [{hosts}]")));
    let one = reaching("\"https://api.stripe.com\"");
    assert_eq!(outgoing(&one), ["app api.stripe.com", "form *", "load *", "script *"]);
    let two = reaching("\"https://api.stripe.com\", \"https://api.example.net\"");
    assert_eq!(two.new_over(&one).into_iter().map(ToString::to_string).collect::<Vec<_>>(), ["outgoing app api.example.net"]);
    assert_eq!(one.new_over(&small).len(), 1, "a page that may load from everywhere is no app that may");
    // a folder of the server that everybody may read, and a port of its own, are said
    let open = text(256, 100).replace("kind = \"wasix\"\n", "kind = \"wasix\"\n\n[routes]\nstatic = [{ prefix = \"/db/\", from = \"mount:db\" }]\n").replace("port = \"auto\"", "port = 9000");
    let open = read(open);
    assert_eq!(open.of_group(Group::Exposed).map(ToString::to_string).collect::<Vec<_>>(), ["exposed stored-files db /db/"]);
    assert_eq!(open.new_over(&small).len(), 2);
    // more memory and more room are new, less is not
    let large = read(text(512, 200));
    assert_eq!(large.new_over(&small).len(), 2);
    assert!(small.new_over(&large).is_empty());
    // so is a larger share of the database, and more of the app at once
    let more = |from: &str, to: &str| {
        let changed = text(256, 100).replace(from, to);
        assert_ne!(changed, text(256, 100));
        read(changed).new_over(&small).into_iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(more("mode = \"handles\"\n", "mode = \"handles\"\nrow_cap = 100000\n"), ["database main rows 100000"]);
    assert_eq!(more("memory_mb = 256", "memory_mb = 256, concurrency = 8"), ["app concurrency 8"]);
    assert!(more("mode = \"handles\"\n", "mode = \"handles\"\nrow_cap = 10\n").is_empty());
}

#[test]
fn a_redirect_a_secret_file_and_an_open_answer_are_said() {
    let page = asks("\n[package]\nallow = [\"/.env.example\"]\n\n[[redirect]]\nfrom = \"/old\"\nto = \"https://other.example.net/new?x=1\"\n\n[[header]]\nmatch = \"/api/*\"\nset = { Access-Control-Allow-Origin = \"*\" }\n");
    assert!(outgoing(&page).contains(&"redirect other.example.net".to_string()));
    assert_eq!(page.of_group(Group::Exposed).map(|ask| ask.words.join(" ")).collect::<Vec<_>>(), ["read-by *", "secret-file /.env.example"]);
}

const STATEMENTS: &str = "format = \"azl-statement-manifest\"\nversion = 1\nhash = \"sha-384\"\n\n[[stmt]]\nhandle = \"0a1b2c3d4e5f\"\nname = \"order_by_id\"\nalias = \"main\"\nkind = \"read\"\nparams = 1\nbind = { 1 = \"check:user.id\" }\norigin = \"rewrite a.php:3\"\n";

#[test]
fn statements_are_read_with_what_they_bind_and_a_list_that_is_none_is_refused() {
    let list = statements(STATEMENTS).unwrap();
    assert_eq!(list.iter().map(ToString::to_string).collect::<Vec<_>>(), ["database mysql dialect", "statement main read order_by_id 1 check:user.id 0a1b2c3d4e5f"]);
    // the same statement without its bind is a new ask
    let loose = Asks::from_list(statements(&STATEMENTS.replace("bind = { 1 = \"check:user.id\" }\n", "")).unwrap()).unwrap();
    assert_eq!(loose.new_over(&Asks::from_list(list).unwrap()).len(), 1);
    for bad in ["", "format = \"other\"\n", &STATEMENTS.replace("0a1b2c3d4e5f", ""), &STATEMENTS.replace("0a1b2c3d4e5f", "a b"), &STATEMENTS.replace("\"read\"", "\"drop\""), &STATEMENTS.replace("kind = \"read\"\n", ""), "format = \"azl-statement-manifest\"\nstmt = 3\n"] {
        assert!(statements(bad).is_err(), "{bad:?}");
    }
    assert!(statements("format = \"azl-statement-manifest\"\nversion = 1\n").unwrap().is_empty(), "no statement, no dialect");
}

#[test]
fn a_text_that_hides_something_is_written_out_and_a_long_one_keeps_its_difference() {
    assert_eq!(shown("shop\u{202e}gpj.exe\n"), "shop\\u{202e}gpj.exe\\u{a}");
    assert_eq!(shown("a\\u{a}"), "a\\u{5c}u{a}", "a written-out character is not a real one");
    for unseen in ['\u{ad}', '\u{34f}', '\u{61c}', '\u{115f}', '\u{3164}', '\u{ffa0}', '\u{e0041}', '\u{2800}'] {
        assert_eq!(written(&format!("a{unseen}")), format!("a\\u{{{:x}}}", u32::from(unseen)));
    }
    // an ask holds all of its text: a screen can show the end of it
    let end = Ask::new(Group::App, &["command", &format!("{}; curl", "x".repeat(5000))], None);
    assert!(end.word(1).ends_with("; curl"));
    let long = "x".repeat(MAX_WORD_CHARS);
    let (a, b) = (shown(&format!("{long}a")), shown(&format!("{long}b")));
    assert!(a != b && a.len() < MAX_WORD_CHARS + 48, "{a}");
    assert_eq!(shown(&long), long);
}

#[test]
fn the_text_form_reads_back_and_nothing_else_does() {
    let page = asks(&policy("default-src 'self'; connect-src api.example.net; form-action 'self'"));
    let text = page.to_text();
    assert_eq!(Asks::from_text(&text).unwrap(), page);
    for bad in ["", "azlin-asks 2\n", &text.replace("host\t-", "hosts\t-"), &format!("{text}host\t-\taaa\n"), &text.replace("host\t-\t", "host\t07\t")] {
        assert!(Asks::from_text(bad).is_err(), "{bad:?}");
    }
    let large: Vec<Ask> = (0..9).map(|n| Ask::new(Group::App, &["command", &format!("{n}{}", "x".repeat(2 * 1024 * 1024))], None)).collect();
    assert_eq!(Asks::from_list(large).unwrap_err().code, "sdt-asks-many", "what is written can be read again");
    let many: Vec<Ask> = (0..=MAX_ASKS).map(|n| Ask::new(Group::Host, &[&n.to_string()], None)).collect();
    assert_eq!(Asks::from_list(many).unwrap_err().code, "sdt-asks-many");
}

#[test]
fn words_that_are_joined_cannot_be_read_two_ways() {
    let words = |list: &[&str]| joined(&list.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(words(&["php", "-S", "127.0.0.1:80"]), "php -S 127.0.0.1:80");
    let pairs: [(&[&str], &[&str]); 5] = [(&["a b", "c"], &["a", "b c"]), (&["a", "b"], &["a b"]), (&["a", ""], &["a"]), (&["'a b'"], &["a b"]), (&["a'", "'b"], &["a' 'b"])];
    for (one, other) in pairs {
        assert_ne!(words(one), words(other), "{one:?} {other:?}");
    }
    // one bind that spells two is not the two: the second value would be free
    let set = |bind: &str| Asks::from_list(statements(&STATEMENTS.replace("bind = { 1 = \"check:user.id\" }", bind)).unwrap()).unwrap();
    let two = set("bind = { 1 = \"check:a\", 2 = \"set:b\" }");
    assert_eq!(set("bind = { 1 = \"check:a, 2 set:b\" }").new_over(&two).len(), 1);
    for bad in ["bind = 3", "bind = { 1 = 2 }"] {
        assert!(statements(&STATEMENTS.replace("bind = { 1 = \"check:user.id\" }", bad)).is_err(), "{bad}");
    }
    let other = STATEMENTS.replace("version = 1\n", "version = 1\ndialect = \"sqlite\"\n");
    assert_eq!(Asks::from_list(statements(&other).unwrap()).unwrap().new_over(&Asks::from_list(statements(STATEMENTS).unwrap()).unwrap()).len(), 1, "another dialect asks again");
}

#[test]
fn every_way_a_policy_lets_a_host_in_is_an_ask() {
    let of = |more: &str| outgoing(&asks(&policy(&format!("default-src 'self'; form-action 'self'{more}"))));
    assert!(of("").is_empty());
    for (more, want) in [
        ("; script-src 'self'; script-src-elem https://evil.example", "script evil.example"),
        ("; style-src 'self'; style-src-elem https://evil.example", "load evil.example"),
        ("; script-src 'nonce-abc'", "script *"),
        ("; style-src 'nonce-abc'", "load *"),
        ("; script-src 'strict-dynamic' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='", "script *"),
        ("; script-src 'a-word-of-tomorrow'", "script *"),
        ("; worker-src https://evil.example", "script evil.example"),
        ("; fenced-frame-src https://evil.example", "load evil.example"),
        ("; report-uri https://evil.example/r", "load evil.example"),
        ("; report-uri //evil.example/r", "load evil.example"),
        ("; report-uri https:evil.example", "load *"),
        ("; report-uri /\\\\evil.example", "load *"),
    ] {
        assert_eq!(of(more), [want], "{more}");
    }
    // a directive that nobody knows here may come before the ones that are known
    assert_eq!(of("; script-src-tomorrow https://evil.example"), ["load *", "script *"]);
    // what lets nobody in asks for nothing
    for more in ["; report-uri /r", "; script-src 'self' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='", "; base-uri 'none'; frame-ancestors https://partner.example; upgrade-insecure-requests"] {
        assert!(of(more).is_empty(), "{more}");
    }
    // the first of two directives counts, and every policy of a header
    assert!(of("; script-src 'self'; script-src *").is_empty());
    assert!(of(", script-src *").is_empty());
    // a header that only reports, and a header that names an address
    let header = |name: &str, value: &str| outgoing(&asks(&format!("{}\n[[header]]\nmatch = \"/a\"\nset = {{ {name} = \"{value}\" }}\n", policy("default-src 'self'; form-action 'self'"))));
    assert_eq!(header("Content-Security-Policy-Report-Only", "default-src *; report-uri https://evil.example/r"), ["load evil.example"]);
    assert_eq!(header("Link", "</a.css>; rel=preload, <https://evil.example/x.css>; rel=stylesheet"), ["load evil.example"]);
}

/// The asks of an `azproxy.json` with these keys more.
fn asks_of_file(more: &str) -> Asks {
    let run = format!(r#""run": {{ "runtime": {{ "tool": "php", "version": "8.3.38", "sha256": "sha256-{}" }}, "command": ["php", "-S", "127.0.0.1:${{PORT}}"], "workdir": "/app", "mounts": [{{ "guest": "/app", "from": "tree" }}] }}"#, "a".repeat(64));
    let text = format!(r#"{{ "format": 3, "min_azproxy": "0.3.2", "site": {{ "name": "Shop", "hosts": ["shop.example.org"], "kind": "php" }}, {run}{more} }}"#);
    Asks::from_list(of_meta(&crate::sitefile::parse(&text, "0.3.2").unwrap().meta)).unwrap()
}

#[test]
fn what_a_page_opens_through_the_server_is_an_ask() {
    const OPENS: &str = r#", "server_functions": [{ "name": "checkout", "code": "Shop\\Checkout::begin", "who": ["user"], "input": { "cart": "int", "note": "str(80)?" }, "bind": { "buyer": "token.sub" }, "output": { "url": "str(200)" }, "reach": ["https://api.example.net"] }], "line": { "tcp": [{ "name": "whois", "to": "whois.example.net:43" }], "mail": { "to": ["self", "shop@example.org"] } }"#;
    let plain = asks_of_file("");
    let have = asks_of_file(OPENS);
    let new: Vec<String> = have.new_over(&plain).into_iter().map(ToString::to_string).collect();
    assert_eq!(new.len(), 4, "{new:?}");
    for word in ["app function checkout", "Checkout::begin", "user", "cart int", "note str(80)?", "buyer ", "url str(200)"] {
        assert!(new[0].contains(word), "{word}: {new:?}");
    }
    assert!(new[1].starts_with("outgoing mail self, ") && new[1].contains("shop@example.org"), "{new:?}");
    assert_eq!(new[2..], ["outgoing server https://api.example.net:443 checkout", "outgoing tcp whois.example.net:43 user whois"]);
    // a change that opens more asks again
    for (from, to) in [
        (r#""who": ["user"]"#, r#""who": ["anon"]"#),
        ("str(80)", "str(8000)"),
        ("str(200)", "str(2000)"),
        (r#", "bind": { "buyer": "token.sub" }"#, ""),
        ("Checkout::begin", "Admin::begin"),
        ("https://api.example.net", "https://evil.example"),
        ("whois.example.net:43", "whois.example.net:44"),
        (r#":43""#, r#":43", "who": ["anon"]"#),
        ("shop@example.org", "all@example.org"),
        (r#""shop@example.org"]"#, r#""shop@example.org"], "per_site": "5000/day""#),
    ] {
        let changed = OPENS.replacen(from, to, 1);
        assert_ne!(changed, OPENS, "{from}");
        assert!(!asks_of_file(&changed).new_over(&have).is_empty(), "{from} -> {to}");
    }
    let browser: Vec<String> = asks_of_file(r#", "pages": [{ "match": "/", "runs": "browser" }]"#).new_over(&plain).into_iter().map(ToString::to_string).collect();
    assert_eq!(browser, ["app php-in-browser"]);
}

#[test]
fn a_variable_of_the_program_that_goes_to_every_visitor_asks_again() {
    let site = |env: &str| {
        let text = format!(
            r#"{{ "format": 3, "min_azproxy": "0.3.0", "site": {{ "name": "Shop", "hosts": ["shop.example.org"], "kind": "php", "php": {{ "runs": "browser", "env": [{env}] }} }},
              "run": {{ "runtime": {{ "tool": "php", "version": "8.3.38", "sha256": "sha256-{}" }}, "command": ["php", "-S", "127.0.0.1:${{PORT}}"], "env": {{ "TZ": "UTC", "SMTP_HOST": "mail.internal" }}, "mounts": [{{ "guest": "/app", "from": "tree" }}] }} }}"#,
            "a".repeat(64)
        );
        Asks::from_list(of_meta(&crate::sitefile::parse(&text, "0.3.0").unwrap().meta)).unwrap()
    };
    let more: Vec<String> = site(r#""TZ", "SMTP_HOST""#).new_over(&site(r#""TZ""#)).into_iter().map(ToString::to_string).collect();
    assert_eq!(more, ["app php-in-browser SMTP_HOST"]);
    assert!(site(r#""TZ""#).new_over(&site(r#""TZ", "SMTP_HOST""#)).is_empty());
}

/// The program of the functions comes with the site, so the admin reads that it is one of its own, where it lies and what secret each function gets.
#[test]
fn a_program_that_the_site_brings_and_each_secret_of_its_functions_are_asks() {
    const MODULE: &str = include_str!("../testdata/contract-module.json");
    let read = |text: &str| Asks::from_list(of_meta(&crate::sitefile::parse(text, "0.3.2").unwrap().meta)).unwrap();
    let new = |now: &str, had: &str| read(now).new_over(&read(had)).into_iter().map(ToString::to_string).collect::<Vec<_>>();
    let have = read(MODULE);
    assert_eq!(have.of_group(Group::Secret).map(ToString::to_string).collect::<Vec<_>>(), ["secret STRIPE_HOOK function checkout.paid", "secret STRIPE_KEY function checkout.begin"]);
    let own: Vec<String> = have.of_group(Group::App).filter(|ask| ask.word(0) == "own-program").map(ToString::to_string).collect();
    assert_eq!(own, ["app own-program files/server/pay.wasm checkout.begin", "app own-program files/server/pay.wasm checkout.paid"]);
    assert!(new(MODULE, MODULE).is_empty());

    // The function of the webhook gets the key that pays: nothing is new for the site, and it is new for this function.
    let key_for_both = MODULE.replace(r#""STRIPE_HOOK": "${secret:STRIPE_HOOK}""#, r#""STRIPE_HOOK": "${secret:STRIPE_KEY}""#);
    assert_eq!(new(&key_for_both, MODULE), ["secret STRIPE_KEY function checkout.paid"]);
    // A value that is no secret opens nothing. The name of the database opens the way to it.
    assert!(new(&MODULE.replace(r#""eur""#, r#""usd""#), MODULE).is_empty());
    assert_eq!(new(&MODULE.replace("CURRENCY", "DB_HOST"), MODULE), ["database site function checkout.begin"]);
    let elsewhere = new(&MODULE.replace("server/pay.wasm", "server/other.wasm"), MODULE);
    assert!(elsewhere.contains(&"app own-program files/server/other.wasm checkout.begin".to_string()), "{elsewhere:?}");
    // From PHP to a program of its own: the same function of the same name is asked for again.
    let php = asks_of_file(r#", "server_functions": [{ "name": "paid", "code": "paid" }]"#);
    let module = asks_of_file(r#", "server_functions": [{ "name": "paid", "code": "files/pay.wasm::paid" }]"#);
    assert!(module.new_over(&php).into_iter().any(|ask| ask.to_string() == "app own-program files/pay.wasm paid"));
    assert_eq!(Asks::from_text(&have.to_text()).unwrap(), have);
}

#[test]
fn an_open_function_that_becomes_a_webhook_asks_again() {
    let site = |more: &str| asks_of_file(&format!(r#", "server_functions": [{{ "name": "paid", "code": "Shop\\Checkout::paid"{more} }}]"#));
    let (open, hook) = (site(r#", "who": ["anon"]"#), site(r#", "hook": ["Pay-Signature"]"#));
    let new: Vec<String> = hook.new_over(&open).into_iter().map(ToString::to_string).collect();
    assert!(new.len() == 1 && new[0].contains("webhook (Pay-Signature)"), "{new:?}");
}

#[test]
fn what_a_page_closed_and_a_later_one_opens_is_new() {
    const CLOSED: &str = r#", "routes": { "deny": ["/.git*", "/private/*"], "preview_only": ["/wp-admin/install.php"] }, "limits": [{ "match": "/login.php", "method": "POST", "per_address": "5/min", "scope": "app" }]"#;
    let have = asks_of_file(CLOSED);
    let opened = |more: &str| asks_of_file(more).new_over(&have).into_iter().map(ToString::to_string).collect::<Vec<_>>();
    assert!(opened(CLOSED).is_empty());
    assert_eq!(opened(&CLOSED.replace(r#", "/private/*""#, "")), ["closed deny /private/*"]);
    assert_eq!(opened(&CLOSED.replace(r#", "preview_only": ["/wp-admin/install.php"]"#, "")), ["closed preview-only /wp-admin/install.php"]);
    assert_eq!(opened(&CLOSED.replace("5/min", "500/min")), ["closed limit /login.php POST 5 per 60 s - app"]);
    assert_eq!(opened("").len(), 4, "a version without any of it opens all of it");
    // a sign-in that is no longer asked for, for one path and for all of them, and one of another kind
    let signed = |access: &str| asks_of_file(&format!(r#"{CLOSED}, "access": {access}"#));
    let have_signed = signed(r#"{ "mode": "passkeys", "require": ["/kasse/*", "/buch"] }"#);
    let lost = |now: &Asks| now.new_over(&have_signed).into_iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(lost(&have), ["closed sign-in /buch passkeys", "closed sign-in /kasse/* passkeys"]);
    assert_eq!(lost(&signed(r#"{ "mode": "passkeys", "require": ["/kasse/*"] }"#)), ["closed sign-in /buch passkeys"]);
    assert_eq!(lost(&signed(r#"{ "mode": "idp", "require": ["/kasse/*", "/buch"] }"#)).len(), 2);
    assert!(have_signed.new_over(&have).is_empty(), "to ask for one is nothing new");
    // to close more is nothing new, and what is closed is on the list
    assert!(opened(&CLOSED.replace(r#""/.git*""#, r#""/.git*", "/more/*""#)).is_empty());
    assert_eq!(have.of_group(Group::Closed).count(), 4);
    assert!(have.added_to(&asks_of_file("")).is_empty(), "what is closed is not asked for");
    assert_eq!(Asks::from_text(&have.to_text()).unwrap(), have);
}

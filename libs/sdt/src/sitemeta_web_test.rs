use super::*;
use crate::{
    limits::Limits,
    sitefile,
    sitemeta::{self, Mode, Options},
};

/// The example of the contract (PAGES-NEXT.md), with the tables that a PHP site has to have.
const EXAMPLE: &str = include_str!("../testdata/contract.json");
/// A site of files only whose functions are in a program that it brings.
const MODULE: &str = include_str!("../testdata/contract-module.json");

const PHP_RUN: &str = r#""run": { "runtime": { "tool": "php", "version": "8.3.38", "sha256": "sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c" }, "command": ["php"] }"#;

fn php(more: &str) -> String {
    let more = if more.is_empty() { String::new() } else { format!(",\n{more}") };
    format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"php\" }},\n{PHP_RUN}{more} }}")
}

fn app(more: &str) -> String {
    let more = if more.is_empty() { String::new() } else { format!(",\n{more}") };
    format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"app\" }},\n\"client\": {{ \"app\": {{ \"shell\": \"/index.html\", \"state\": {{ \"persist\": \"none\" }} }} }}{more} }}")
}

/// A site of files only.
fn files(more: &str) -> String {
    format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\" }},\n{more} }}")
}

fn web(text: &str) -> Web {
    sitefile::parse(text, "0.3.0").unwrap_or_else(|error| panic!("{error}\n{text}")).meta.web
}

fn refused(text: &str, code: &str, place: &str, part: &str) {
    let error = sitefile::parse(text, crate::pack::AZPROXY_VERSION).expect_err(text);
    assert_eq!(error.code, code, "{error}\n{text}");
    assert!(error.detail.contains(&format!(", {place}: ")), "{place} is not the place in {}", error.detail);
    assert!(error.detail.contains(part), "{part:?} is not in {}", error.detail);
}

#[test]
fn the_example_of_the_contract_is_read_in_full() {
    let web = web(EXAMPLE);
    assert_eq!(web.php, Some(Php { runs: Runs::Browser, env: vec!["TZ".to_string()] }));
    assert_eq!((web.prerender, web.prerender_max, web.app), (Prerender::Auto, 200, false));
    assert_eq!(web.pages.len(), 5);
    assert_eq!(web.pages[1], PageRule { pattern: "/blog/*".to_string(), render: Some(Render::Every(3600)), on_write: Some(true), runs: None, pick: None, query: Vec::new() });
    let function = web.function("checkout.begin").unwrap();
    assert_eq!(function.code, Code::Method { class: "Shop\\Checkout".to_string(), method: "begin".to_string() });
    assert_eq!(function.who, [Who::User]);
    assert_eq!(function.input, [Field { name: "cart_id".to_string(), kind: FieldKind::Int, optional: false }]);
    assert_eq!(function.bind, [("user_id".to_string(), "sub".to_string())]);
    assert_eq!(function.output[0].kind, FieldKind::Url(vec!["https://checkout.stripe.com/*".to_string()]));
    assert_eq!(function.reach, [Reach { scheme: Scheme::Https, host: "api.stripe.com".to_string(), port: 443 }]);
    assert_eq!(function.limits, FunctionLimits { rate: Rate { count: 10, per_seconds: 60 }, time_ms: 5000, memory_bytes: 128 * MB, ..FunctionLimits::default() });
    assert_eq!(web.line.tcp_of("whois"), Some(&Target { name: "whois".to_string(), host: "whois.denic.de".to_string(), port: 43, who: vec![Who::User] }));
    assert!(web.line.udp.is_empty() && web.line.udp_of("whois").is_none());
    let mail = web.line.mail.unwrap();
    assert_eq!(mail.to, [MailTo::Visitor, MailTo::Address("office@blog.example".to_string())]);
    assert_eq!((mail.per_visitor, mail.per_site), (Rate { count: 3, per_seconds: 3600 }, Rate { count: 200, per_seconds: 86_400 }));
}

#[test]
fn a_name_for_php_in_the_browser_is_one_of_run_env() {
    refused(&EXAMPLE.replace("[\"TZ\"]", "[\"TZ\", \"DB_HOST\"]"), "sdt-toml-value", "site.php", "env names \"DB_HOST\", and run.env has no such name");
}

#[test]
fn the_plan_of_a_page_has_the_defaults_of_the_contract() {
    let plans = PagePlans::new(&web(EXAMPLE));
    let plan = |path: &str| plans.of(path);
    assert_eq!(plan("/"), PagePlan { render: Render::Every(300), on_write: false, runs: Runs::Browser, first: Some(0), route: Some(0) });
    assert_eq!(plan("/blog/x"), PagePlan { render: Render::Every(3600), on_write: true, runs: Runs::Browser, first: Some(1), route: Some(1) });
    assert_eq!(plan("/impressum").render, Render::Deploy);
    assert_eq!(plan("/konto/a"), PagePlan { render: Render::Never, on_write: false, runs: Runs::Browser, first: Some(3), route: Some(3) });
    assert_eq!(plan("/wp-admin/"), PagePlan { render: Render::Never, on_write: false, runs: Runs::Server, first: Some(4), route: Some(4) }, "an admin area is never kept unless the file says so");
    assert_eq!(plan("/other"), PagePlan { render: Render::Every(3600), on_write: true, runs: Runs::Browser, first: None, route: None });
    let usual = PagePlans::new(&web(&php("")));
    assert_eq!(usual.of("/"), PagePlan { render: Render::Every(3600), on_write: true, runs: Runs::Server, first: None, route: None }, "server is the default");
    let old = PagePlans::new(&Web::default());
    assert_eq!(old.of("/").render, Render::Never, "a package of before keeps nothing that it did not ask for");
}

#[test]
fn the_closest_entry_shows_an_address_and_the_first_one_says_how_long_it_is_kept() {
    let text = php(r#""pages": [
      { "match": "/*", "render": "10m" },
      { "match": "/shop/:item", "runs": "browser", "render": "1h", "paths": ["/shop/map", "/shop/atlas"] },
      { "match": "/shop/map", "render": "deploy", "runs": "server" },
      { "match": "/about" },
      { "match": "/blog/*", "render": "10m", "from": "sitemap" }
    ]"#);
    let web = web(&text);
    let plans = PagePlans::new(&web);
    assert_eq!(plans.route_of("/shop/map"), Some(2));
    assert_eq!(plans.of("/shop/map"), PagePlan { render: Render::Every(600), on_write: false, runs: Runs::Server, first: Some(0), route: Some(2) });
    assert_eq!(plans.of("/shop/globe").runs, Runs::Browser);
    let entries = web.entries();
    assert_eq!(entries.iter().map(|entry| entry.at).collect::<Vec<_>>(), [0, 1, 2, 3, 4], "no entry is left out because a closer one stands beside it");
    assert!(entries[0].pages.is_empty() && entries[0].pick.is_none());
    assert_eq!(entries[1].pages, ["/shop/map", "/shop/atlas"]);
    assert_eq!(entries[2].pages, ["/shop/map"]);
    assert_eq!(entries[4].pick, Some(&Pick::Sitemap));
    assert_eq!(web.listed().iter().map(|(path, plan)| (*path, plan.route)).collect::<Vec<_>>(), [("/shop/map", Some(2)), ("/shop/atlas", Some(1)), ("/about", Some(3))], "each page once, shown by its closest entry");
    assert_eq!(
        web.warnings(),
        [
            "pages[1] (\"/shop/:item\") never says how long its pages are kept: pages[0] (\"/*\") stands before it and covers them all. Put the closer one first",
            "pages[2] (\"/shop/map\") never says how long its pages are kept: pages[0] (\"/*\") stands before it and covers them all. Put the closer one first",
            "pages[3] (\"/about\") never says how long its pages are kept: pages[0] (\"/*\") stands before it and covers them all. Put the closer one first",
        ],
        "the last one says the same as the first, so nothing is lost"
    );
    let off = Web { prerender: Prerender::Off, ..web };
    assert!(off.listed().is_empty());
}

#[test]
fn the_pages_of_an_app_are_rendered_when_it_is_packed() {
    let web = web(&app(r#""pages": [{ "match": "/" }, { "match": "/user/:id", "render": "deploy", "paths": ["/user/1"] }], "idle_controls": 12"#));
    assert!(web.app && web.php.is_none());
    assert_eq!(web.idle_controls, 12);
    assert_eq!(web.listed().iter().map(|(path, plan)| (*path, plan.render, plan.runs)).collect::<Vec<_>>(), [("/", Render::Deploy, Runs::Browser), ("/user/1", Render::Deploy, Runs::Browser)]);
    assert_eq!(PagePlans::new(&web).of("/nowhere").render, Render::Never);
    let plain = self::web(&app(""));
    assert!(plain.app, "an app is one also when it says nothing of its pages");
    assert_eq!(PagePlans::new(&plain).of("/").runs, Runs::Browser);
    let kind = "sdt-toml-kind";
    refused(&app(r#""pages": [{ "match": "/" }, { "match": "/a", "render": "5m" }]"#), kind, "pages[1].render", "A time needs the program on the server");
    refused(&app(r#""pages": [{ "match": "/", "on_write": true }]"#), kind, "pages[0].on_write", "remove it");
    refused(&app(r#""pages": [{ "match": "/", "runs": "server" }]"#), kind, "pages[0].runs", "an app runs in the browser");
    refused(&app(r#""pages": [{ "match": "/a/*", "from": "links" }]"#), kind, "pages[0].from", "name them");
    refused(&app(r#""server_functions": [{ "name": "a", "code": "a" }]"#), kind, "server_functions", "a program on the server");
}

#[test]
fn a_site_of_files_has_no_pages_to_render_and_only_a_php_site_says_where_php_runs() {
    let site = |kind: &str, more: &str| format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"{kind}\" }}, {more} }}");
    refused(&site("static", r#""pages": [{ "match": "/" }]"#), "sdt-toml-kind", "pages", "files only");
    refused(&site("static", r#""prerender": "off""#), "sdt-toml-kind", "prerender", "files only");
    let other = r#""run": { "module": "files/app.wasm", "command": ["app"] }"#;
    assert_eq!(web(&site("wasix", &format!("{other}, \"pages\": [{{ \"match\": \"/\", \"render\": \"5m\" }}]"))).pages.len(), 1, "any app may have its pages kept");
    refused(&site("wasix", &format!("{other}, \"pages\": [{{ \"match\": \"/\", \"runs\": \"browser\" }}]")), "sdt-toml-kind", "pages", "this site is no PHP site");
    refused(&site("wasix", &format!("{other}, \"server_functions\": [{{ \"name\": \"a\", \"code\": \"a\" }}]")), "sdt-toml-kind", "server_functions", "server functions are PHP");
    refused(&site("php", other), "sdt-toml-kind", "site.kind", "runs PHP");
}

#[test]
fn a_wrong_page_entry_is_refused_at_its_key() {
    let page = |text: &str| php(&format!("\"pages\": [{{ \"match\": \"/first\" }}, {text}]"));
    let value = "sdt-toml-value";
    refused(&page(r#"{ "match": "/a", "render": "0" }"#), value, "pages[1].render", "at least 1s");
    refused(&page(r#"{ "match": "/a", "render": "0s" }"#), value, "pages[1].render", "at least 1s");
    refused(&page(r#"{ "match": "/a", "render": "sometimes" }"#), value, "pages[1].render", "\"render\": \"sometimes\"");
    refused(&page(r#"{ "match": "/a", "render": 5 }"#), "sdt-toml-type", "pages[1].render", "a whole number");
    refused(&page(r#"{ "match": "/a", "render": "never", "on_write": true }"#), value, "pages[1].on_write", "keeps none");
    refused(&page(r#"{ "match": "/a", "runs": "client" }"#), value, "pages[1].runs", "browser or server");
    refused(&page(r#"{ "render": "1h" }"#), "sdt-toml-missing", "pages[1]", "match is missing (example: \"match\": \"/blog/*\")");
    refused(&page(r#"{ "match": "*.html" }"#), value, "pages[1].match", "does not start with /");
    refused(&page(r#"{ "match": "/first" }"#), value, "pages[1].match", "written twice (pages[0]");
    refused(&page(r#"{ "match": "/a", "paths": ["/a"] }"#), value, "pages[1].paths", "names its one page itself");
    refused(&page(r#"{ "match": "/a", "from": "links" }"#), value, "pages[1].from", "names its one page itself");
    for (key, more) in [("paths", r#""paths": ["/a/b"]"#), ("from", r#""from": "links""#), ("query", r#""query": ["s"]"#), ("on_write", r#""on_write": true"#)] {
        refused(&page(&format!(r#"{{ "match": "/a/*", "runs": "server", {more} }}"#)), value, &format!("pages[1].{key}"), "write render as well");
        assert_eq!(web(&page(&format!(r#"{{ "match": "/a/*", "runs": "server", "render": "1h", {more} }}"#))).pages.len(), 2, "{key}");
    }
    refused(&page(r#"{ "match": "/a", "query": ["a b"] }"#), value, "pages[1].query", "the name of a part");
    refused(&page(r#"{ "match": "/a", "query": ["s", "s"] }"#), value, "pages[1].query", "twice");
    refused(&page(r#"{ "match": "/a", "query": ["s"], "render": "never" }"#), value, "pages[1].query", "keeps none");
    assert_eq!(web(&page(r#"{ "match": "/a", "query": ["page", "f[x]"] }"#)).pages[1].query, ["page", "f[x]"]);
    refused(&page(r#"{ "match": "/a/*", "from": "menu" }"#), value, "pages[1].from", "sitemap");
    refused(&page(r#"{ "match": "/a/*", "from": "links", "paths": ["/a/b"] }"#), value, "pages[1].from", "both written");
    refused(&page(r#"{ "match": "/a/*", "paths": ["/b"] }"#), value, "pages[1].paths", "is no page of \"/a/*\"");
    refused(&page(r#"{ "match": "/a/*", "paths": ["/a/b?c=1"] }"#), value, "pages[1].paths", "the path of one page");
    refused(&page(r#"{ "match": "/a/*", "paths": ["/a/b"], "render": "never" }"#), value, "pages[1].paths", "keeps none");
    let many = |count: usize| (0..count).map(|at| format!("\"/a/{at}\"")).collect::<Vec<_>>().join(", ");
    refused(&page(&format!(r#"{{ "match": "/a/*", "paths": [{}] }}"#, many(201))), value, "pages[1].paths", "prerender_max is 200");
    assert_eq!(web(&php(&format!(r#""prerender_max": 300, "pages": [{{ "match": "/a/*", "paths": [{}] }}]"#, many(201)))).listed().len(), 201);
    refused(&php(r#""prerender_max": 2001"#), value, "prerender_max", "from 1 to 2000");
    refused(&php(r#""prerender": "all""#), value, "prerender", "auto");
    let rules = (0..=MAX_PAGES).map(|at| format!("{{ \"match\": \"/{at}\" }}")).collect::<Vec<_>>().join(", ");
    refused(&php(&format!("\"pages\": [{rules}]")), value, "pages", "the most is 256");
}

#[test]
fn a_server_function_never_takes_what_the_server_has_to_know() {
    let function = |more: &str| php(&format!("\"server_functions\": [{{ \"name\": \"a\", \"code\": \"a\", {more} }}]"));
    let place = "server_functions[0].input";
    for name in ["price", "unit_price", "unitPrice", "TOTAL", "is_admin", "isAdmin", "user_role", "user_id", "userId", "amount", "paid", "discount_code", "price1", "userid"] {
        refused(&function(&format!("\"input\": {{ \"{name}\": \"int\" }}")), "sdt-toml-value", place, "a visitor could send any value");
    }
    for name in ["cart_id", "map_id", "checksum", "subtotals", "user_name", "identity", "count"] {
        assert_eq!(web(&function(&format!("\"input\": {{ \"{name}\": \"int\" }}"))).functions[0].input.len(), 1, "{name}");
    }
    refused(&function(r#""input": { "who": "int" }, "bind": { "who": "token.sub" }"#), "sdt-toml-value", place, "in input and in bind");
    refused(&function(r#""bind": { "user_id": "7" }"#), "sdt-toml-value", "server_functions[0].bind", "a claim of the token");
    assert_eq!(web(&function(r#""bind": { "mail": "token.user.email" }"#)).functions[0].bind, [("mail".to_string(), "user.email".to_string())]);
}

#[test]
fn code_is_php_or_a_module_and_nothing_else() {
    let code = |text: &str| format!("\"server_functions\": [{{ \"name\": \"a\", \"code\": \"{text}\" }}]");
    let module = |file: &str, function: &str| Code::Module { file: file.to_string(), function: function.to_string() };
    for (text, wanted) in [
        ("files/server/pay.wasm::checkout_begin", module("files/server/pay.wasm", "checkout_begin")),
        ("files/a b.v2.wasm::_x9", module("files/a b.v2.wasm", "_x9")),
    ] {
        let read = web(&php(&code(text))).functions.remove(0);
        assert_eq!(read.code, wanted);
        assert_eq!(read.code.program(), CodeProgram::Module(if text.starts_with("files/s") { "files/server/pay.wasm" } else { "files/a b.v2.wasm" }));
    }
    for text in ["Shop\\\\Checkout::begin", "begin_checkout"] {
        assert_eq!(web(&php(&code(text))).functions[0].code.program(), CodeProgram::Php, "{text}");
    }
    for text in [
        "files/server/pay.wasm",
        "files/server/pay.wasm::",
        "files/server/pay.wasm::a::b",
        "files/server/pay.wasm::a-b",
        "files/server/pay.wasm::1a",
        "files/server/pay.wasm::a b",
        "files/server/pay.php::a",
        "files/server/pay.WASM::a",
        "files/../pay.wasm::a",
        "files/./pay.wasm::a",
        "files//pay.wasm::a",
        "/files/pay.wasm::a",
        "server/pay.wasm::a",
        "https://pay.example/pay.wasm::a",
        "files/a\\\\b.wasm::a",
        "files/a\\nb.wasm::a",
    ] {
        refused(&php(&code(text)), "sdt-toml-value", "server_functions[0].code", "a function of a program that the site brings");
    }
    let long = format!("files/pay.wasm::{}", "a".repeat(65));
    refused(&php(&code(&long)), "sdt-toml-value", "server_functions[0].code", "a function of a program that the site brings");
    assert!(sitefile::parse(&php(&code(&long[..long.len() - 1])), "0.3.0").is_ok(), "64 letters are the most");
}

#[test]
fn php_and_a_module_in_one_version_are_refused() {
    let two = |first: &str, second: &str| php(&format!("\"server_functions\": [{{ \"name\": \"a\", \"code\": \"{first}\" }}, {{ \"name\": \"b\", \"code\": \"{second}\" }}]"));
    let place = "server_functions[1].code";
    let sentence = "the functions of a site have one program";
    refused(&two("pay", "files/pay.wasm::pay"), "sdt-toml-value", place, sentence);
    refused(&two("files/pay.wasm::pay", "pay"), "sdt-toml-value", place, "b is in PHP while a is in files/pay.wasm");
    refused(&two("files/pay.wasm::pay", "files/mail.wasm::send"), "sdt-toml-value", place, sentence);
    assert_eq!(web(&two("files/pay.wasm::pay", "files/pay.wasm::pay")).functions.len(), 2, "one function of the program may have two names");
}

#[test]
fn a_site_of_files_only_has_functions_of_a_module() {
    let web = web(MODULE);
    assert_eq!(web.program(), Some(CodeProgram::Module("files/server/pay.wasm")));
    let [begin, paid] = web.functions.as_slice() else { panic!("{:?}", web.functions) };
    assert_eq!(begin.code, Code::Module { file: "files/server/pay.wasm".to_string(), function: "checkout_begin".to_string() });
    assert_eq!(begin.limits.memory_bytes, 64 * MB);
    assert_eq!(paid.hook, Some(vec!["Stripe-Signature".to_string()]));
    // An app and an app of its own have them as well, and no other kind of site is needed to run them.
    let one = r#""server_functions": [{ "name": "a", "code": "files/pay.wasm::pay" }]"#;
    for text in [app(one), files(one), php(one), format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"wasix\" }}, \"run\": {{ \"module\": \"files/app.wasm\", \"command\": [\"app\"] }}, {one} }}")] {
        assert_eq!(self::web(&text).program(), Some(CodeProgram::Module("files/pay.wasm")), "{text}");
    }
    let meta = sitefile::parse(&files(one), "0.3.0").unwrap().meta;
    assert!(meta.run.is_none(), "a site of files needs no [run] for them");
    refused(&files(r#""server_functions": [{ "name": "a", "code": "pay" }]"#), "sdt-toml-kind", "server_functions", "bring a program for the functions");
}

#[test]
fn the_variables_of_a_function_are_its_own() {
    let functions = web(MODULE).functions;
    assert_eq!(functions[0].secrets(), ["STRIPE_KEY"]);
    assert_eq!(functions[1].secrets(), ["STRIPE_HOOK"], "the function of the webhook does not get the key that pays");
    assert_eq!(web(MODULE).secrets(), ["STRIPE_HOOK", "STRIPE_KEY"]);
    let mut names: Vec<&str> = functions[0].env.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["CURRENCY", "STRIPE_KEY"]);

    let with = |code: &str, env: &str| php(&format!("\"server_functions\": [{{ \"name\": \"a\", \"code\": \"{code}\", \"env\": {env} }}]"));
    let module = |env: &str| with("files/pay.wasm::pay", env);
    let place = "server_functions[0].env";
    refused(&with("pay", r#"{ "TZ": "UTC" }"#), "sdt-toml-value", place, "the functions of PHP have the variables of");
    refused(&module(r#"{ "HOME_URL": "http://127.0.0.1:${PORT}/" }"#), "sdt-toml-value", place, "a function has no port");
    let refuses = |env: &str, code: &str, part: &str| {
        let error = sitefile::parse(&module(env), "0.3.0").expect_err(env);
        assert!(error.code == code && error.detail.contains(part), "{error}");
    };
    refuses(r#"{ "STRIPE_KEY": "sk_live_1" }"#, "sdt-toml-secret", "${secret:STRIPE_KEY}");
    refuses(r#"{ "stripe": "x" }"#, "sdt-toml-value", "is written with A-Z");
    refuses(r#"{ "A": "${env:HOME}" }"#, "sdt-toml-value", "the placeholders are");
}

#[test]
fn a_function_of_a_module_has_the_database_when_its_variables_name_one() {
    let function = |more: &str| web(&files(&format!("\"server_functions\": [{{ \"name\": \"a\", \"code\": \"files/pay.wasm::pay\"{more} }}]"))).functions.remove(0);
    let plain = function("");
    assert!(!plain.uses_database() && !plain.has_a_way_out());
    let reaches = function(r#", "reach": ["tcp://db.example.net:3306"]"#);
    assert!(!reaches.uses_database() && reaches.has_a_way_out(), "a host of the list may be a database");
    for name in DATABASE_NAMES {
        assert!(function(&format!(r#", "env": {{ "{name}": "x" }}"#)).uses_database(), "{name}");
    }
    assert!(!function(r#", "env": { "DB_HOSTS": "x" }"#).uses_database());
    assert!(web(&php(r#""server_functions": [{ "name": "a", "code": "pay" }]"#)).functions[0].uses_database(), "PHP finds it by itself");
}

#[test]
fn the_types_of_a_field() {
    let read = |text: &str| FieldKind::parse(text);
    assert_eq!(read("str").unwrap(), (FieldKind::Str(256), false));
    assert_eq!(read("str(32)?").unwrap(), (FieldKind::Str(32), true));
    assert_eq!(read("enum(card, pay-pal)").unwrap().0, FieldKind::Enum(vec!["card".to_string(), "pay-pal".to_string()]));
    assert_eq!(read("url(https://a.example/x*,https://b.example/)").unwrap().0, FieldKind::Url(vec!["https://a.example/x*".to_string(), "https://b.example/".to_string()]));
    for wrong in ["", "?", "string", "str()", "str(0)", "str(65537)", "str(-1)", "str(007)", "enum()", "enum(a,,b)", "enum(a b)", "url()", "int(5)", "Int"] {
        assert!(read(wrong).is_err(), "{wrong}");
    }
    for wrong in ["https://host*", "https://host", "https://*/", "https://a.example*/x", "http://a.example/*", "https://a.example/*x", "https://a.example/**", "https://user@a.example/*", "https://A.example/*", "https://a.example:0/*", "//a.example/*"] {
        assert!(read(&format!("url({wrong})")).is_err(), "{wrong} would let another host through, or is no address");
    }
}

#[test]
fn a_function_is_named_and_limited() {
    let with = |text: &str| php(&format!("\"server_functions\": [{text}]"));
    let value = "sdt-toml-value";
    let ok = web(&with(r#"{ "name": "mail.reset", "code": "\\send_reset", "who": ["anon", "group:Staff"], "reach": ["tcp://smtp.example.org:587", "https://a.example:8443"] }"#)).functions.remove(0);
    assert_eq!(ok.code, Code::Function("send_reset".to_string()));
    assert_eq!(ok.who, [Who::Anyone, Who::Group("Staff".to_string())]);
    assert_eq!(ok.reach.iter().map(|reach| (reach.scheme, reach.port)).collect::<Vec<_>>(), [(Scheme::Tcp, 587), (Scheme::Https, 8443)]);
    assert_eq!(ok.limits, FunctionLimits::default());
    assert_eq!(web(&with(r#"{ "name": "a", "code": "a" }"#)).functions[0].who, [Who::User], "anon has to be named");
    refused(&with(r#"{ "name": "A", "code": "a" }"#), value, "server_functions[0].name", "a-z");
    refused(&with(r#"{ "name": "a..b", "code": "a" }"#), value, "server_functions[0].name", "a-z");
    refused(&with(r#"{ "name": "a", "code": "a" }, { "name": "a", "code": "b" }"#), value, "server_functions[1].name", "written twice");
    for code in ["system('x')", "a::b::c", "a b", "../x.php", "", "\\\\\\\\a", "1a", "A::"] {
        refused(&with(&format!("{{ \"name\": \"a\", \"code\": \"{code}\" }}")), value, "server_functions[0].code", "of the site's PHP");
    }
    refused(&with(r#"{ "name": "a", "code": "a", "who": [] }"#), value, "server_functions[0].who", "nobody may use it");
    refused(&with(r#"{ "name": "a", "code": "a", "who": ["admin"] }"#), value, "server_functions[0].who", "group:NAME");
    for reach in ["http://a.example", "https://a.example/x", "https://127.0.0.1", "https://localhost", "tcp://10.0.0.1:80", "tcp://a.example", "a.example"] {
        refused(&with(&format!("{{ \"name\": \"a\", \"code\": \"a\", \"reach\": [\"{reach}\"] }}")), value, "server_functions[0].reach", "");
    }
    for (key, wrong) in [("time", "99ms"), ("time", "61s"), ("memory", "8MB"), ("memory", "128mb"), ("memory", "128"), ("input", "2MB"), ("output", "0KB"), ("rate", "0/s"), ("rate", "5/week")] {
        refused(&with(&format!("{{ \"name\": \"a\", \"code\": \"a\", \"limits\": {{ \"{key}\": \"{wrong}\" }} }}")), value, &format!("server_functions[0].limits.{key}"), "");
    }
    assert_eq!(web(&with(r#"{ "name": "a", "code": "a", "limits": { "time": "500ms" } }"#)).functions[0].limits.time_ms, 500);
}

#[test]
fn the_line_is_closed_but_for_public_hosts_that_need_no_password() {
    let tcp = |to: &str| php(&format!("\"line\": {{ \"tcp\": [{{ \"name\": \"x\", \"to\": \"{to}\" }}] }}"));
    for to in ["whois.denic.de:43", "192.0.33.8:53", "[2606:4700::1111]:53", "a.example:65535"] {
        assert_eq!(web(&tcp(to)).line.tcp.len(), 1, "{to}");
    }
    let place = "line.tcp[0].to";
    for to in ["127.0.0.1:80", "10.1.2.3:80", "192.168.0.1:80", "172.16.0.1:80", "169.254.169.254:80", "[::1]:80", "[::ffff:10.0.0.1]:80", "[fd00::1]:80", "[fe80::1]:80", "0.0.0.0:80", "100.64.0.1:80", "localhost:80", "db.internal:80", "printer.local:80"] {
        refused(&tcp(to), "sdt-toml-value", place, "public");
    }
    for to in ["127.1:80", "2130706433:80", "0x7f.1:80", "0177.0.0.1:80", "a.example", "a.example:0", "a.example:65536", "a.example:080", "::1:80", "[127.0.0.1]:80", "https://a.example:80", "user@a.example:80", "A.example:80", ":80", "a.example:"] {
        refused(&tcp(to), "sdt-toml-value", place, "a host and a port");
    }
    for (port, way) in [(25, "line.mail"), (465, "line.mail"), (587, "line.mail"), (3306, "the relay"), (5432, "the relay"), (22, "a server function")] {
        refused(&tcp(&format!("a.example:{port}")), "sdt-toml-value", place, way);
    }
    refused(&php(r#""line": { "udp": [{ "name": "x", "to": "a.example:53" }, { "name": "x", "to": "b.example:53" }] }"#), "sdt-toml-value", "line.udp[1].name", "written twice");
    let none = web(&php("")).line;
    assert_eq!(none, Line::default(), "nothing is open that the file does not name");
}

#[test]
fn addresses_that_are_not_public_are_known_in_every_dress() {
    for text in ["127.0.0.1", "127.255.255.255", "10.0.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "255.255.255.255", "224.0.0.1", "198.18.0.1", "203.0.113.1", "168.63.129.16", "::ffff:0:127.0.0.1", "::ffff:0:8.8.8.8", "1fff::1", "4000::1", "5f00::1", "2001:20::1", "3fff::1", "2002:808:808::1", "::", "::1", "::ffff:127.0.0.1", "::127.0.0.1", "64:ff9b::a00:1", "64:ff9b:1::1", "2002:7f00:1::", "2002:a00:1::1", "fc00::1", "fdff::1", "fe80::1", "febf::1", "fec0::1", "ff02::1", "2001:db8::1", "2001::1", "100::1"] {
        assert!(not_public(text.parse().unwrap()).is_some(), "{text}");
    }
    for text in ["8.8.8.8", "1.1.1.1", "172.32.0.1", "172.15.0.1", "100.63.0.1", "100.128.0.1", "192.167.1.1", "2606:4700::1111", "2a00:1450::1", "64:ff9b::808:808", "2001:200::1", "3ffe::1"] {
        assert_eq!(not_public(text.parse().unwrap()), None, "{text}");
    }
}

#[test]
fn the_mail_of_a_page_goes_to_the_visitor_or_to_an_address_of_the_file() {
    let mail = |text: &str| php(&format!("\"line\": {{ \"mail\": {{ {text} }} }}"));
    let read = web(&mail(r#""to": ["Office@Example.ORG"]"#)).line.mail.unwrap();
    assert_eq!(read.to, [MailTo::Address("office@example.org".to_string())]);
    assert_eq!((read.per_visitor.count, read.per_site.count), (3, 200), "the limits are there without being written");
    refused(&mail(r#""per_visitor": "3/h""#), "sdt-toml-missing", "line.mail", "its receivers");
    refused(&mail(r#""to": []"#), "sdt-toml-missing", "line.mail.to", "its receivers");
    for to in ["*", "*@example.org", "a@b", "a b@example.org", "a@example.org, b@example.org", "<a@example.org>", "a@example.org\\nBcc: x@y.z", "@example.org", "a@", "a..b@example.org", "\u{e4}@example.org", "a@-example.org", "visitor"] {
        let error = sitefile::parse(&mail(&format!("\"to\": [\"{to}\"]")), "0.3.0").expect_err(to);
        assert!(error.detail.contains("line.mail.to"), "{error}");
    }
    refused(&mail(r#""to": ["self", "self"]"#), "sdt-toml-value", "line.mail.to", "twice");
}

#[test]
fn the_title_the_icon_and_the_languages() {
    let site = |more: &str| format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\", {more} }} }}");
    let read = web(&site(r#""title": "Start", "icon": "/az/icon.png", "languages": ["en", "de-AT", "zh-Hant-TW"]"#));
    assert_eq!((read.title.as_deref(), read.icon.as_deref(), read.languages.len()), (Some("Start"), Some("/az/icon.png"), 3));
    refused(&site(r#""icon": "icon.png""#), "sdt-toml-value", "site.icon", "/icon.png");
    refused(&site(r#""languages": ["english"]"#), "sdt-toml-value", "site.languages", "no language tag");
    refused(&site(r#""languages": ["de", "de"]"#), "sdt-toml-value", "site.languages", "twice");
    refused(&site(r#""title": """#), "sdt-toml-value", "site.title", "1 to 256 bytes");
}

#[test]
fn a_site_says_which_kinds_of_database_it_can_use() {
    let site = |more: &str, tables: &str| format!("{{ \"format\": 3, \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\"{more} }}{tables} }}");
    let of = |text: &str| sitefile::parse(text, crate::pack::AZPROXY_VERSION).unwrap().meta.databases();
    assert_eq!(of(&site(r#", "databases": ["libsql", "mysql"]"#, "")), [DatabaseKind::LibSql, DatabaseKind::MySql]);
    assert!(of(&site("", "")).is_empty(), "no part of it uses a database");
    assert_eq!(of(&app(r#""relay": {}"#)), DatabaseKind::ALL, "its pages take either");
    assert_eq!(of(&app(r#""relay": {}"#).replace(r#""kind""#, r#""databases": ["libsql"], "kind""#)), [DatabaseKind::LibSql]);
    refused(&site(r#", "databases": []"#, ""), "sdt-toml-value", "site.databases", "at least one");
    refused(&site(r#", "databases": ["postgres"]"#, ""), "sdt-toml-value", "site.databases", "libsql (Turso)");
    refused(&site(r#", "databases": ["mysql", "mysql"]"#, ""), "sdt-toml-value", "site.databases", "twice");
}

#[test]
fn every_older_proxy_says_update_and_not_that_a_key_is_unknown() {
    let site = sitefile::parse(EXAMPLE, "0.3.0").unwrap();
    assert!(site.signed.starts_with("format = 2\nmin_azproxy = \"0.3.0\"\n"), "{}", site.signed);
    // An older proxy looked at the names of the top tables first: the new keys are none of them. (`relay` is
    // a table of its own from before: a proxy that does not know it says so, and serves the site as little.)
    let top: Vec<&str> = site.signed.lines().filter(|line| line.starts_with('[')).collect();
    assert_eq!(top, ["[site]", "[run]", "[routes]", "[relay]"]);
    let old = Options { mode: Mode::Author, program_version: "0.2.0".to_string() };
    let error = sitemeta::parse(&site.signed, &old, &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-toml-version");
    assert!(error.detail.contains("asks for a newer azproxy than 0.2.0: azproxy update"), "{error}");
}

#[test]
fn the_framework_is_known_by_its_folder() {
    assert!(is_framework("/_azl/rt/0011/php.wasm") && is_framework("/az/fw/engine-1a2b.wasm"));
    assert!(!is_framework("/az/app.js") && !is_framework("/x/az/fw/a"));
}

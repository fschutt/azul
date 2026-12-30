use super::*;
use crate::{sitemeta::{First, Kind}, sitemeta_run::{MountSource, Processes}, templates::TEMPLATES};

const EXAMPLE: &str = include_str!("../testdata/contract.json");
const NOW: &str = crate::pack::AZPROXY_VERSION;

/// The `sdt.toml` of every template of before, with the placeholders filled in.
static OLD: [(&str, &str); 12] = [
    ("static", include_str!("../testdata/sdt-toml/static.toml")),
    ("spa", include_str!("../testdata/sdt-toml/spa.toml")),
    ("astro", include_str!("../testdata/sdt-toml/astro.toml")),
    ("svelte", include_str!("../testdata/sdt-toml/svelte.toml")),
    ("next", include_str!("../testdata/sdt-toml/next.toml")),
    ("remix", include_str!("../testdata/sdt-toml/remix.toml")),
    ("gatsby", include_str!("../testdata/sdt-toml/gatsby.toml")),
    ("angular", include_str!("../testdata/sdt-toml/angular.toml")),
    ("az-app", include_str!("../testdata/sdt-toml/az-app.toml")),
    ("php", include_str!("../testdata/sdt-toml/php.toml")),
    ("wordpress", include_str!("../testdata/sdt-toml/wordpress.toml")),
    ("laravel", include_str!("../testdata/sdt-toml/laravel.toml")),
];

fn read(text: &str) -> Site {
    parse(text, NOW).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

fn old(text: &str) -> Site {
    from_toml(text, NOW, &Limits::default()).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

fn refused(text: &str, code: &str, detail: &str) {
    let error = parse(text, NOW).expect_err(text);
    assert_eq!((error.code, error.detail.as_str()), (code, detail), "{text}");
}

/// A site of files with `more` after the site.
fn site(more: &str) -> String {
    format!("{{\n  \"format\": 3,\n  \"site\": {{ \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\" }}{}\n}}\n", if more.is_empty() { String::new() } else { format!(",\n  {more}") })
}

#[test]
fn every_template_of_before_says_the_same_in_the_new_form_and_gives_the_same_signed_bytes() {
    for (name, text) in OLD {
        let text = crate::templates::fill(text, "my-site", "my-site");
        let from_toml = old(&text);
        let json = from_toml.made.clone().unwrap();
        let from_json = read(&json);
        assert_eq!(from_json.signed, from_toml.signed, "{name}");
        // The old text and the signed one are one tree: read by the reader of the packages, both are the same site.
        let options = Options { mode: Mode::Author, program_version: NOW.to_string() };
        let (before, after) = (sitemeta::parse(&text, &options, &Limits::default()).unwrap(), sitemeta::parse(&from_json.signed, &options, &Limits::default()).unwrap());
        assert_eq!(before, after, "{name}");
        assert_eq!(before, from_json.meta, "{name}");
        let tree = crate::tomlite::parse(&from_json.signed).unwrap();
        let Some(Value::Table(about)) = tree.get("site") else { panic!("{name}: no table of the site:\n{}", from_json.signed) };
        assert!(about.get("web").is_none(), "{name}: a site without a new key is for every proxy:\n{}", from_json.signed);
        // The text that is written is the text that is read: converting it back and forth changes nothing.
        assert_eq!(json_of_signed(&from_json.signed).unwrap(), json, "{name}");
    }
}

#[test]
fn a_site_that_wants_nothing_asked_ahead_needs_a_proxy_that_knows_the_word() {
    let template = TEMPLATES.iter().find(|template| template.name == "wordpress").unwrap();
    let text = crate::templates::fill(template.files.iter().find(|file| file.path == FILE).unwrap().text, "x", "x");
    let site = read(&text.replacen("\"overlap\": false,", "\"overlap\": false, \"ask_ahead\": false,", 1));
    assert_eq!((site.meta.min_azproxy.as_deref(), site.meta.run.map(|run| run.ask_ahead)), (Some("0.3.2"), Some(false)));
    let site = read(&text.replacen("\"overlap\": false,", "\"overlap\": false, \"reach\": [\"https://api.stripe.com\"],", 1));
    assert_eq!((site.meta.min_azproxy.as_deref(), site.meta.run.map(|run| run.reach)), (Some("0.3.2"), Some(vec!["api.stripe.com".to_string()])));
    let site = read(&text.replacen("\"memory_mb\": 1024", "\"memory_mb\": 1024, \"site_memory_mb\": 4096", 1));
    assert_eq!((site.meta.min_azproxy.as_deref(), site.meta.run.map(|run| run.limits.site_memory_mb)), (Some("0.3.2"), Some(Some(4096))));
}

#[test]
fn a_site_that_names_its_cookies_needs_a_proxy_that_reads_them() {
    let template = TEMPLATES.iter().find(|template| template.name == "php").unwrap();
    let text = crate::templates::fill(template.files.iter().find(|file| file.path == FILE).unwrap().text, "x", "x");
    let site = read(&text.replacen("\"workdir\": \"/app\",", "\"workdir\": \"/app\", \"cookies\": { \"person\": [\"sid\"], \"visitor\": [\"currency\", \"cart_*\"] },", 1));
    let cookies = site.meta.run.map(|run| (run.cookies.person, run.cookies.visitor)).unwrap();
    assert_eq!((site.meta.min_azproxy.as_deref(), cookies), (Some("0.3.2"), (vec!["sid".to_string()], vec!["currency".to_string(), "cart_*".to_string()])));
}

#[test]
fn a_site_with_several_processes_needs_a_proxy_that_knows_the_word() {
    let template = TEMPLATES.iter().find(|template| template.name == "php").unwrap();
    let text = crate::templates::fill(template.files.iter().find(|file| file.path == FILE).unwrap().text, "x", "x");
    assert_eq!(read(&text).meta.run.map(|run| run.processes), Some(Processes::One), "nobody promised anything");
    let site = read(&text.replacen("\"workdir\": \"/app\",", "\"workdir\": \"/app\", \"processes\": \"several\",", 1));
    assert_eq!((site.meta.min_azproxy.as_deref(), site.meta.run.map(|run| run.processes)), (Some("0.3.2"), Some(Processes::Several)));
}

#[test]
fn the_templates_are_the_old_ones_in_the_new_form() {
    for (name, text) in OLD {
        let template = TEMPLATES.iter().find(|template| template.name == name).unwrap();
        let now = read(&crate::templates::fill(template.files.iter().find(|file| file.path == FILE).unwrap().text, "x", "x"));
        let mut before = old(&crate::templates::fill(text, "x", "x")).meta;
        // What is new in them on purpose: the kind php with its pages, and no min_azproxy written by hand.
        if name == "php" || name == "wordpress" || name == "laravel" {
            assert!(now.meta.web.php.is_some() && now.meta.site.kind == Kind::Wasix, "{name}");
            assert_eq!(now.meta.min_azproxy.as_deref(), Some(if name == "php" { "0.3.0" } else { "0.3.2" }), "{name}: raised by the packager");
            before.web = now.meta.web.clone();
        }
        // The router that sends no source file as text.
        if let Some((now, before)) = now.meta.run.as_ref().zip(before.run.as_mut()).filter(|_| name == "php") {
            assert_eq!(now.command.last().map(String::as_str), Some("/app/azrun-router.php"));
            before.command.clone_from(&now.command);
        }
        // The proxy knows no cookie of WordPress by itself.
        if let Some((now, before)) = now.meta.run.as_ref().zip(before.run.as_mut()).filter(|_| name == "wordpress") {
            assert_eq!((&now.cookies.person[..], now.processes), (&["wordpress_logged_in_*".to_string()][..], Processes::Several));
            before.cookies.clone_from(&now.cookies);
            before.processes = now.processes;
        }
        // The app runner fills in the names of the mail that the version has.
        if let Some((now, before)) = now.meta.run.as_ref().zip(before.run.as_mut()).filter(|_| name == "laravel") {
            assert!(now.env.iter().filter(|(name, _)| !name.starts_with("MAIL_")).eq(&before.env) && now.env.len() == before.env.len() + 6);
            before.env.clone_from(&now.env);
        }
        // The deploy sets the site up, so no page of it does: the installer of WordPress is in no version, and nobody is asked for it.
        if let Some((now_run, before_run)) = now.meta.run.as_ref().zip(before.run.as_mut()).filter(|_| name == "laravel" || name == "wordpress") {
            assert!(now_run.setup.as_ref().is_some_and(|setup| setup.secrets == ["password"]) && before_run.setup.is_none(), "{name}");
            before_run.setup.clone_from(&now_run.setup);
            let left_out: &[&str] = if name == "laravel" { &["setup.json"] } else { &["wp-admin/install.php", "wp-admin/setup-config.php"] };
            let (new, kept): (Vec<String>, Vec<String>) = now.meta.package.exclude.iter().cloned().partition(|one| left_out.contains(&one.as_str()));
            assert_eq!((new, &kept), (left_out.iter().map(|one| (*one).to_string()).collect::<Vec<String>>(), &before.package.exclude), "{name}");
            before.package.exclude.clone_from(&now.meta.package.exclude);
            if name == "wordpress" {
                before_run.env.retain(|(name, _)| name != "WP_TITLE" && name != "WP_ADMIN_EMAIL");
                let denied = left_out.iter().map(|one| format!("/{one}")).chain(std::mem::take(&mut before.routes.deny)).collect::<Vec<String>>();
                (before.routes.deny, before.routes.preview_only, before.deploy.first) = (denied, Vec::new(), First::Live);
            }
        }
        // What the builds of these write has its rules since then.
        if ["svelte", "next", "remix", "angular"].contains(&name) {
            assert!(!now.meta.rewrites.is_empty(), "{name}");
            before.rewrites.clone_from(&now.meta.rewrites);
            before.routes.index.clone_from(&now.meta.routes.index);
        }
        // The pictures of WordPress are on every server.
        for mount in before.run.iter_mut().flat_map(|run| &mut run.mounts) {
            match &mut mount.source {
                MountSource::Persist { name: folder, everywhere, .. } if name == "wordpress" && folder == "uploads" => *everywhere = true,
                _ => {}
            }
        }
        before.min_azproxy.clone_from(&now.meta.min_azproxy);
        assert_eq!(now.meta, before, "{name}");
    }
}

#[test]
fn the_example_of_the_contract_goes_through_the_signed_text_and_back() {
    let first = read(EXAMPLE);
    let options = Options { mode: Mode::Author, program_version: NOW.to_string() };
    assert_eq!(sitemeta::parse(&first.signed, &options, &Limits::default()).unwrap(), first.meta);
    let back = json_of_signed(&first.signed).unwrap();
    let again = read(&back);
    assert_eq!((again.signed, again.meta), (first.signed, first.meta), "{back}");
    assert!(back.contains("\"php\": { \"runs\": \"browser\", \"env\": [\"TZ\"] }") && back.contains("\"kind\": \"php\""), "{back}");
}

#[test]
fn the_order_of_the_keys_does_not_change_what_is_signed() {
    let one = read("{ \"format\": 3, \"site\": { \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\" }, \"cache\": [{ \"match\": \"/*\", \"ttl\": \"1h\" }], \"package\": { \"root\": \"dist\" }, \"min_azproxy\": \"0.2.0\" }");
    let two = read("{ \"$schema\": \"./azproxy.schema.json\", \"min_azproxy\": \"0.2.0\", \"package\": { \"root\": \"dist\" }, \"cache\": [{ \"match\": \"/*\", \"ttl\": \"1h\" }], \"format\": 3, \"site\": { \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\" } }");
    assert_eq!(one.signed, two.signed);
    assert_eq!(one.signed, "format = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = \"T\"\nhosts = [\"t.test\"]\nkind = \"static\"\n\n[package]\nroot = \"dist\"\n\n[[cache]]\nmatch = \"/*\"\nttl = \"1h\"\n");
}

#[test]
fn text_with_every_kind_of_character_survives_both_forms() {
    let odd = "a \"quote\" \\ back\u{e4}\u{1f600} 'x' # no comment = [x] {y}";
    let json = site(&format!("\"headers\": [{{ \"match\": \"/*\", \"set\": {{ \"Link\": \"<https://a.example/\\\"x\\\"\\\\>; rel=x\" }} }}],\n  \"types\": {{ \"x-1\": \"text/x\" }}")).replace("\"T\"", &crate::json::to_text(&crate::json::Json::Str(odd.to_string())));
    let read = read(&json);
    assert_eq!(read.meta.site.name, odd);
    let options = Options { mode: Mode::Author, program_version: NOW.to_string() };
    let signed = sitemeta::parse(&read.signed, &options, &Limits::default()).unwrap();
    assert_eq!(signed, read.meta);
    assert_eq!(signed.headers[0].set[0].1, "<https://a.example/\"x\"\\>; rel=x");
    // A line of the signed text never starts a table of its own from a text of the person.
    assert_eq!(read.signed.lines().filter(|line| line.starts_with('[')).count(), 3);
}

#[test]
fn a_text_that_looks_like_the_end_of_the_file_stays_a_text() {
    // The tables of the build come after a marker line, and only the packager writes it. A line break in a value is written as an escape.
    let json = site("\"run\": {}").replace("\"T\"", &crate::json::to_text(&crate::json::Json::Str(format!("x\n{}\n[build]\nversion = 9", sitemeta::MARKER))));
    let error = parse(&json, NOW).unwrap_err();
    assert!(error.detail.contains("site.name") && error.detail.contains("without control characters"), "{error}");
    let mut out = String::new();
    toml_text("a\nb\r\t\u{1}\u{7f}\"\\", &mut out);
    assert_eq!(out, "\"a\\nb\\r\\t\\u0001\\u007F\\\"\\\\\"");
    assert_eq!(tomlite::value_at(&out), Some((Value::Str("a\nb\r\t\u{1}\u{7f}\"\\".to_string()), out.len())));
}

#[test]
fn a_refusal_names_the_line_and_the_path_of_the_key_in_the_words_of_the_file() {
    refused(&site("\"package\": { \"rot\": \"dist\" }"), "sdt-toml-key", "azproxy.json line 4, package.rot: the key rot is not known here; the nearest is root (example: \"root\": \"dist\")");
    refused(&site("\"redirect\": []"), "sdt-toml-key", "azproxy.json line 4, redirect: the key redirect is written redirects here (example: \"redirects\": [{ \"from\": \"/old/*\", \"to\": \"/new/*\" }])");
    refused(&site("\"zzzzzzzz\": 1"), "sdt-toml-key", &format!("azproxy.json line 4, zzzzzzzz: the key zzzzzzzz is not known here; the keys are {}", ROOT.iter().map(|key| key.name).collect::<Vec<_>>().join(", ")));
    refused(&site("\"redirects\": [\n    { \"from\": \"/a\", \"to\": \"/b\" },\n    { \"from\": \"/c\",\n      \"to\": \"d\" }\n  ]"), "sdt-toml-value", "azproxy.json line 7, redirects[1].to: \"to\": \"d\" is a path that starts with / or a web address that starts with https:// (example: \"to\": \"/new/*\")");
    refused(&site("\"cache\": [{ \"match\": \"/*\" }]"), "sdt-toml-missing", "azproxy.json line 4, cache[0].match: ttl is missing (example: \"ttl\": \"1h\")");
    refused(&site("\"rewrites\": [{ \"to\": \"/x\" }]"), "sdt-toml-missing", "azproxy.json line 4, rewrites[0]: from is missing (example: \"from\": \"/*\")");
    refused(&site("\"deploy\": { \"percent\": 101 }"), "sdt-toml-value", "azproxy.json line 4, deploy.percent: \"percent\": 101 is outside its range: percent is from 0 to 100");
    refused(&site("\"deploy\": []"), "sdt-toml-type", "azproxy.json line 4, deploy: deploy is a list and must be an object");
    refused(&site("\"rewrites\": {}"), "sdt-toml-type", "azproxy.json line 4, rewrites: rewrites is an object and must be a list of objects");
    refused(&site("\"run\": { \"command\": [\"x\"], \"module\": \"files/x\" }"), "sdt-toml-kind", "azproxy.json line 4, run: \"kind\": \"static\" has no run: remove it, or set \"kind\": \"wasix\"");
    refused(&site("\"client\": { \"requires\": [] }"), "sdt-toml-kind", "azproxy.json line 4, client: \"kind\": \"static\" has no client: remove it, or set \"kind\": \"app\"");
    refused(&site("\"redirects\": [{ \"from\": \"/a\", \"to\": \"/b\" }, { \"from\": \"/b\", \"to\": \"/a\" }]"), "sdt-toml-route", "azproxy.json redirects[0]: /b and /a send visitors to each other (a loop of 2): change one target");
    refused("{ \"format\": 3 }", "sdt-toml-missing", "azproxy.json: site is missing (example: site with name, hosts and kind)");
    refused("{ \"format\": 3, \"site\": { \"name\": \"T\", \"kind\": \"static\" } }", "sdt-toml-missing", "azproxy.json line 1, site: hosts is missing (example: \"hosts\": [\"docs.example.org\"])");
    refused("{ \"format\": 3, \"site\": 5 }", "sdt-toml-type", "azproxy.json line 1, site: site is a whole number and must be an object");
    refused("[]", "sdt-toml-syntax", "azproxy.json: the file is one object: it starts with { and ends with }");
    refused("{\n  \"format\": 3,\n}", "sdt-toml-syntax", "azproxy.json line 2, column 14: a comma stands before }: remove it (JSON has no comma after the last key)");
}

#[test]
fn the_kinds_have_their_words_here() {
    let kind = |word: &str| site("").replace("static", word);
    refused(&kind("client-run"), "sdt-toml-value", "azproxy.json line 3, site.kind: the kind client-run is written \"app\" here");
    refused(&kind("PHP"), "sdt-toml-value", "azproxy.json line 3, site.kind: \"PHP\" is none of static, php, wasix, app");
    refused(&kind("app"), "sdt-toml-kind", "azproxy.json line 3, site: \"kind\": \"app\" needs a client.app with a shell (example: template init az-app)");
    refused(&kind("php"), "sdt-toml-kind", "azproxy.json line 3, site: \"kind\": \"php\" needs a run with a command (example: template init wordpress)");
}

#[test]
fn the_format_and_a_newer_file_are_looked_at_before_the_names() {
    refused("{ \"formt\": 3 }", "sdt-toml-missing", "azproxy.json: format is missing (write \"format\": 3 first)");
    refused("{ \"format\": 2, \"new_key\": 1 }", "sdt-toml-version", "azproxy.json line 1, format: write \"format\": 3");
    refused("{ \"format\": \"3\" }", "sdt-toml-version", "azproxy.json line 1, format: write \"format\": 3");
    refused("{ \"new_key\": 1, \"format\": 4 }", "sdt-toml-version", "azproxy.json line 1, format: this azproxy reads format 3, and the file has 4: azproxy update");
    refused("{ \"new_key\": 1, \"min_azproxy\": \"0.4.0\", \"format\": 3 }", "sdt-toml-version", "azproxy.json line 1, min_azproxy: the file asks for azproxy 0.4.0, and this one is 0.3.3: azproxy update");
    refused(&site("\"$schema\": 1"), "sdt-toml-type", "azproxy.json line 4, $schema: $schema is the address or the path of the schema, as text");
}

#[test]
fn the_version_that_a_new_key_needs_is_raised_and_a_higher_one_stays() {
    let with = |min: &str, more: &str| read(&site(&format!("{min}{more}"))).meta.min_azproxy;
    assert_eq!(with("", "\"line\": {}").as_deref(), Some("0.3.0"));
    assert_eq!(with("\"min_azproxy\": \"0.2.0\", ", "\"line\": {}").as_deref(), Some("0.3.0"));
    assert_eq!(with("\"min_azproxy\": \"0.2.0\", ", "\"cache\": []").as_deref(), Some("0.2.0"));
    assert_eq!(with("", "\"deploy\": { \"go_back\": false }").as_deref(), Some("0.3.0"));
    let relay = "{ \"format\": 3, \"site\": { \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"wasix\" }, \"run\": { \"module\": \"files/a\", \"command\": [\"a\"] }, \"relay\": {} }";
    assert_eq!(read(relay).meta.min_azproxy.as_deref(), Some("0.3.0"));
    assert_eq!(with("", "\"cache\": []"), None);
    let newer = parse(&site("\"min_azproxy\": \"1.0.0\", \"line\": {}"), "1.2.0").unwrap();
    assert_eq!(newer.meta.min_azproxy.as_deref(), Some("1.0.0"));
    refused(&site("\"min_azproxy\": \"new\""), "sdt-toml-value", "azproxy.json line 4, min_azproxy: \"min_azproxy\": \"new\" is a version of the form 0.2.0");
}

#[test]
fn a_hostile_file_is_refused_in_a_short_sentence() {
    let long = "k".repeat(4000);
    let error = parse(&site(&format!("\"{long}\": 1")), NOW).unwrap_err();
    assert_eq!(error.code, "sdt-toml-key");
    assert!(error.detail.len() < 1200, "{} bytes", error.detail.len());
    let error = parse(&site("\"\\u202e\\n[x] = 1\": 1"), NOW).unwrap_err();
    assert!(!error.detail.contains(['\u{202e}', '\n']), "{}", error.detail);
    let deep = format!("\"types\": {}1{}", "{\"a\":".repeat(20), "}".repeat(20));
    assert!(parse(&site(&deep), NOW).unwrap_err().detail.contains("nested deeper than 12 levels"));
    let wide = format!("\"cache\": [{}]", vec!["{\"match\":\"/x\",\"ttl\":\"1h\"}"; 20_000].join(","));
    let started = azul_storage::testing::Worked::new();
    let _ = parse(&site(&wide), NOW);
    assert!(started.elapsed().as_secs() < 30, "the time grows with the size and not with its square");
    for text in ["{", "{\"format\":3,\"site\":{\"kind\":[\"php\"],\"php\":5}}", "{\"format\":3,\"site\":[],\"pages\":{}}", "{\"format\":3,\"site\":{\"kind\":\"php\",\"php\":[]}}", "{\"format\":3,\"site\":{},\"line\":[{}],\"pages\":[[{}]]}"] {
        assert!(parse(text, NOW).is_err(), "{text}");
    }
}

#[test]
fn a_sentence_of_the_packager_is_said_in_the_words_of_the_file() {
    for (from, to) in [
        ("leave it out with [package] exclude", "leave it out with package.exclude"),
        ("leave it out with [package] exclude = [\"*.map\"], or allow = [\"/.env\"] in [package]", "leave it out with package.exclude: [\"*.map\"], or \"allow\": [\"/.env\"] in package"),
        ("sdt.toml [[cache]] 2: ttl = \"1h\" with revalidate = true", "azproxy.json cache[1]: \"ttl\": \"1h\" with \"revalidate\": true"),
        ("sdt.toml [routes] static /x/: add [[run.mount]] with persist = \"db\"", "azproxy.json routes.static /x/: add run.mounts with \"persist\": \"db\""),
        ("write mount = [{ guest = \"/app\", from = \"tree\" }]", "write \"mounts\": [{ \"guest\": \"/app\", \"from\": \"tree\" }]"),
        ("the file /blog/[slug].html is not there", "the file /blog/[slug].html is not there"),
        ("a = 5 and x.sdt.toml and sdt.tomlx", "a = 5 and x.sdt.toml and sdt.tomlx"),
        ("persist = NAME", "persist = NAME"),
        ("must be a table", "must be an object"),
        ("a tablet and data table", "a tablet and data table"),
        ("\u{e4}\u{1f600} [run.env] \u{e4}", "\u{e4}\u{1f600} run.env \u{e4}"),
    ] {
        assert_eq!(reword(from), to);
    }
}

#[test]
fn a_folder_of_before_gets_its_file_once_and_keeps_the_old_one() {
    let dir = azul_storage::testing::TempDir::new("sdt-sitefile");
    let folder = dir.path();
    let toml = "# the comment\nformat = 2\n[site]\nname = \"T\"\nhosts = [\"t.test\"]\nkind = \"static\"\n";
    assert!(!present(folder));
    let none = super::read(folder, NOW, &Limits::default()).unwrap_err();
    assert_eq!(none.code, "sdt-pack-folder");
    assert!(none.detail.contains("has no azproxy.json: azproxy template init static"), "{none}");
    fs::write(folder.join(OLD_FILE), toml).unwrap();
    assert!(present(folder));
    let first = super::read(folder, NOW, &Limits::default()).unwrap();
    assert!(!folder.join(FILE).exists(), "reading writes nothing");
    let made = first.made.clone().unwrap();
    assert_eq!(made, "{\n  \"format\": 3,\n  \"site\": { \"name\": \"T\", \"hosts\": [\"t.test\"], \"kind\": \"static\" }\n}\n");
    let path = keep(folder, &made, &mut crate::rng::OsRng).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), made);
    assert_eq!(fs::read_to_string(folder.join(OLD_FILE)).unwrap(), toml, "the old file stays");
    assert!(keep(folder, "{}", &mut crate::rng::OsRng).is_err() && fs::read_to_string(&path).unwrap() == made, "a file that is there is never replaced");
    let second = super::read(folder, NOW, &Limits::default()).unwrap();
    assert!(second.made.is_none() && second.old_beside);
    assert_eq!(second.signed, first.signed);
    // an old file of before the new one is only named, whatever it says
    let at = |name: &str, seconds: u64| {
        let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000 + seconds);
        fs::File::options().write(true).open(folder.join(name)).unwrap().set_modified(time).unwrap();
    };
    let write_old = |text: &str, seconds: u64| {
        fs::write(folder.join(OLD_FILE), text).unwrap();
        at(OLD_FILE, seconds);
    };
    at(FILE, 100);
    write_old("broken", 50);
    assert!(super::read(folder, NOW, &Limits::default()).unwrap().old_beside, "the old file is not read any more");
    // one that was changed later and says the same is named too
    write_old(&format!("{toml}# a comment\n"), 200);
    assert!(super::read(folder, NOW, &Limits::default()).unwrap().old_beside);
    // a rule that is written into it later is not lost without a word
    write_old(&toml.replace("hosts = [\"t.test\"]", "hosts = [\"t.test\", \"www.t.test\"]"), 200);
    let lost = super::read(folder, NOW, &Limits::default()).unwrap_err();
    assert_eq!(lost.code, "sdt-two-files");
    assert!(lost.detail.contains("only sdt.toml has `hosts = ") && lost.detail.contains("www.t.test") && lost.detail.ends_with("write the change there and remove sdt.toml"), "{lost}");
    write_old("broken", 200);
    let broken = super::read(folder, NOW, &Limits::default()).unwrap_err();
    assert!(broken.code == "sdt-two-files" && broken.detail.contains("cannot be read"), "{broken}");
    // the new file was changed after that: it is the file of the site
    at(FILE, 300);
    assert!(super::read(folder, NOW, &Limits::default()).is_ok());
}

#[test]
fn a_site_file_that_is_no_plain_text_file_is_refused() {
    let dir = azul_storage::testing::TempDir::new("sdt-sitefile-kind");
    let folder = dir.path();
    fs::write(folder.join(FILE), [0xff, 0xfe, b'{', 0]).unwrap();
    assert!(super::read(folder, NOW, &Limits::default()).unwrap_err().detail.contains("azproxy.json is not UTF-8 text: save it as UTF-8"));
    fs::write(folder.join(FILE), " ".repeat(jsontree::MAX_FILE_BYTES + 1)).unwrap();
    assert_eq!(super::read(folder, NOW, &Limits::default()).unwrap_err().code, "sdt-too-large");
    fs::remove_file(folder.join(FILE)).unwrap();
    fs::create_dir(folder.join(FILE)).unwrap();
    assert!(super::read(folder, NOW, &Limits::default()).unwrap_err().detail.contains("is a link or a folder: azproxy.json is a plain file"));
    assert!(super::read(&folder.join("missing"), NOW, &Limits::default()).unwrap_err().detail.contains("is not a folder that can be read"));
}

#[test]
fn the_line_of_a_path() {
    let text = "{\n  \"format\": 3,\n  \"pages\": [\n    { \"match\": \"/\" },\n    { \"match\": \"/a\",\n      \"render\": \"5m\" }\n  ]\n}\n";
    assert_eq!(line_of(text, "pages[1].render", NOW), Some(6));
    assert_eq!(line_of(text, "pages[1]", NOW), Some(5));
    assert_eq!(line_of(text, "pages[2]", NOW), None);
    assert!(check_names(text, NOW).is_ok(), "a file that is filled in later may lack the site");
    assert!(check_names("{ \"format\": 3, \"page\": [] }", NOW).is_err());
}

#[test]
fn one_word_turns_the_optimizer_off() {
    let all = read(&site(""));
    assert!(all.meta.optimize.pictures && all.meta.optimize.texts && all.meta.optimize.variants.len() == 2);
    let off = read(&site(r#""optimize": false"#));
    assert!(!off.meta.optimize.pictures && !off.meta.optimize.texts && off.meta.optimize.variants.is_empty());
    assert_eq!(off.signed, read(&site(r#""optimize": { "pictures": false, "texts": false, "variants": [] }"#)).signed);
    assert_eq!(parse(&site(r#""optimize": true"#), NOW).expect_err("true says nothing").code, "sdt-toml-type");
}

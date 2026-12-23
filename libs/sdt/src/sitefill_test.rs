use super::*;
use crate::sitemeta_web::{PagePlans, Render};

const NOW: &str = "0.3.0";
/// What the packer of an app makes besides the facts.
const MORE: &str = r#"{ "format": 3,
  "rewrites": [{ "from": "/about", "to": "/pages/about.html", "only_if_missing": false }, { "from": "/user/:id", "to": "/index.html" }],
  "headers": [{ "match": "/*", "set": { "X-Content-Type-Options": "nosniff", "Referrer-Policy": "same-origin" } }],
  "client": { "app": { "shell": "/index.html", "state": { "persist": "none" }, "network": "none" }, "runtimes": [{ "id": "engine", "src": "/az/fw/engine.wasm", "load": "eager" }] },
  "optimize": { "variants": ["br", "gzip"] }
}"#;

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_string()).collect()
}

fn filled(base: Option<&str>) -> Filled {
    let (hosts, languages, routes) = (words(&["app.example.org"]), words(&["en", "de"]), words(&["/", "/about", "/user/:id"]));
    let facts = AppFacts { name: "MyApp", title: Some("My App"), hosts: &hosts, icon: Some("/az/icon.png"), languages: &languages, routes: &routes, idle_controls: 12 };
    fill_from_app(base, &facts, Some(MORE), NOW).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn an_app_without_a_file_gets_a_whole_one() {
    let made = filled(None);
    assert_eq!(made.added, ["/", "/about", "/user/:id"]);
    assert!(made.text.starts_with("{\n  \"format\": 3,\n  \"site\": {"), "{}", made.text);
    let site = sitefile::parse(&made.text, NOW).unwrap();
    assert!(site.meta.web.app && site.meta.client.is_some());
    assert_eq!((site.meta.site.name.as_str(), site.meta.web.title.as_deref(), site.meta.web.idle_controls), ("MyApp", Some("My App"), 12));
    assert_eq!(site.meta.rewrites.len(), 2);
    assert_eq!(filled(None), made, "the same app gives the same text");
}

#[test]
fn the_keys_of_the_person_stay_in_their_order_and_with_their_values() {
    let base = r#"{
  "pages": [
    { "match": "/user/:id", "paths": ["/user/1", "/user/2"] },
    { "match": "/extra", "render": "deploy" }
  ],
  "headers": [{ "match": "/extra", "set": { "Referrer-Policy": "no-referrer" } }, { "match": "/*", "set": { "Referrer-Policy": "origin" } }],
  "site": { "hosts": ["mine.example.org"], "name": "Mine", "languages": ["fr"] },
  "rewrites": [{ "from": "/about", "to": "/index.html" }],
  "client": { "runtimes": [{ "id": "engine", "load": "idle" }] },
  "format": 3
}"#;
    let made = filled(Some(base));
    assert_eq!(made.added, ["/", "/about"], "only the routes that the person's file does not name");
    let site = sitefile::parse(&made.text, NOW).unwrap().meta;
    assert_eq!((site.site.name.as_str(), site.site.hosts.as_slice(), site.web.languages.as_slice()), ("Mine", ["mine.example.org".to_string()].as_slice(), ["fr".to_string()].as_slice()));
    assert_eq!((site.web.title.as_deref(), site.web.icon.as_deref()), (Some("My App"), Some("/az/icon.png")), "what the file does not say comes from the app");
    assert_eq!(site.web.pages.iter().map(|page| page.pattern.as_str()).collect::<Vec<_>>(), ["/user/:id", "/extra", "/", "/about"]);
    assert_eq!(PagePlans::new(&site.web).of("/user/1").render, Render::Deploy);
    assert_eq!(site.rewrites.iter().map(|rule| (rule.from.as_str(), rule.to.as_str())).collect::<Vec<_>>(), [("/about", "/index.html"), ("/user/:id", "/index.html")]);
    assert_eq!(site.headers.iter().map(|rule| rule.pattern.as_str()).collect::<Vec<_>>(), ["/extra", "/*"]);
    assert_eq!(site.headers[1].set, [("Referrer-Policy".to_string(), "origin".to_string()), ("X-Content-Type-Options".to_string(), "nosniff".to_string())]);
    let runtime = &site.client.unwrap().runtimes[0];
    assert_eq!((runtime.src.as_str(), runtime.load.word()), ("/az/fw/engine.wasm", "idle"));
    let order: Vec<usize> = ["\"pages\"", "\"headers\"", "\"site\"", "\"rewrites\"", "\"client\"", "\"format\"", "\"idle_controls\"", "\"optimize\""].iter().map(|key| made.text.find(key).unwrap_or_else(|| panic!("no {key}"))).collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{}", made.text);
    assert_eq!(filled(Some(&made.text)), Filled { text: made.text.clone(), added: Vec::new() }, "a second run changes nothing");
}

#[test]
fn a_header_rule_of_the_app_never_replaces_one_of_the_person() {
    let made = filled(Some(r#"{ "format": 3, "headers": [{ "match": "/a", "set": { "Referrer-Policy": "origin" } }] }"#));
    let headers = sitefile::parse(&made.text, NOW).unwrap().meta.headers;
    assert_eq!(headers.iter().map(|rule| rule.pattern.as_str()).collect::<Vec<_>>(), ["/*", "/a"], "a later rule replaces an earlier one, so the person's comes last");
}

#[test]
fn the_count_of_the_idle_controls_is_the_one_of_this_run() {
    let made = filled(Some(r#"{ "format": 3, "idle_controls": 99 }"#));
    assert_eq!(sitefile::parse(&made.text, NOW).unwrap().meta.web.idle_controls, 12);
    let hosts = words(&["a.test"]);
    let none = fill_from_app(Some(&made.text), &AppFacts { name: "A", hosts: &hosts, ..AppFacts::default() }, Some(MORE), NOW).unwrap();
    assert!(!none.text.contains("idle_controls"), "{}", none.text);
}

#[test]
fn an_error_names_the_line_of_the_persons_file() {
    let routes = words(&["/"]);
    let hosts = words(&["a.test"]);
    let facts = AppFacts { name: "A", hosts: &hosts, routes: &routes, ..AppFacts::default() };
    let fails = |base: &str| fill_from_app(Some(base), &facts, Some(MORE), NOW).unwrap_err().detail;
    let time = fails("{ \"format\": 3,\n\n\n  \"pages\": [{ \"match\": \"/live\",\n    \"render\": \"5m\" }] }");
    assert!(time.starts_with("azproxy.json line 5, pages[0].render: the pages of an app are rendered when it is packed"), "{time}");
    let name = fails("{ \"format\": 3,\n  \"page\": [] }");
    assert!(name.starts_with("azproxy.json line 2, page: the key page is not known here; the nearest is pages"), "{name}");
    let broken = fails("{ \"format\": 3,\n  \"pages\": [,] }");
    assert!(broken.starts_with("azproxy.json line 2, column 13: a value was expected"), "{broken}");
    assert!(fails("{}").contains("format is missing"));
}

#[test]
fn an_app_without_routes_has_its_front_page() {
    let hosts = words(&["a.test"]);
    let facts = AppFacts { name: "A", title: Some("A"), hosts: &hosts, ..AppFacts::default() };
    assert_eq!(of_app(&facts), "{\n  \"format\": 3,\n  \"site\": { \"name\": \"A\", \"hosts\": [\"a.test\"], \"kind\": \"app\" },\n  \"pages\": [{ \"match\": \"/\", \"render\": \"deploy\" }]\n}\n");
}

#[test]
fn the_paths_of_a_pattern_are_known_before_the_pages_are_rendered() {
    let base = r#"{ "format": 3, "pages": [{ "match": "/user/:id", "paths": ["/user/1", "/user/2"] }, { "match": "/a/:b" }] }"#;
    assert_eq!(paths_of(Some(base), "/user/:id", NOW).unwrap(), ["/user/1", "/user/2"]);
    assert!(paths_of(Some(base), "/a/:b", NOW).unwrap().is_empty() && paths_of(Some(base), "/x", NOW).unwrap().is_empty() && paths_of(None, "/x", NOW).unwrap().is_empty());
    assert!(paths_of(Some("{ \"format\": 3, \"pges\": [] }"), "/x", NOW).is_err());
}

#[test]
fn the_site_file_of_a_project_is_its_template_with_the_host_the_folder_and_the_rules_of_the_project() {
    let redirects = [Redirect { from: "/old/*".to_string(), to: "/new/*".to_string(), status: 301 }];
    let pair = |from: &str, to: &str| (from.to_string(), to.to_string());
    let rewrites = [pair("/*", "/index.html"), pair("/app/*", "/app/index.html")];
    let headers = [("/*".to_string(), vec![pair("X-Frame-Options", "DENY")])];
    let exclude = words(&["/_redirects", "/_headers"]);
    let facts = ProjectFacts { name: "docs", host: "docs.a.test", root: "website/build", exclude: &exclude, not_found: Some("/missing.html"), redirects: &redirects, rewrites: &rewrites, headers: &headers };
    let made = of_project(templates::find("docusaurus").unwrap(), &facts, NOW).unwrap();
    let meta = sitefile::parse(&made, NOW).unwrap().meta;
    assert_eq!((meta.site.name.as_str(), meta.site.hosts.as_slice(), meta.package.root.as_str()), ("docs", words(&["docs.a.test"]).as_slice(), "website/build"));
    assert_eq!((meta.package.exclude.as_slice(), meta.routes.not_found.as_str(), meta.redirects.as_slice()), (exclude.as_slice(), "/missing.html", redirects.as_slice()));
    let froms: Vec<&str> = meta.rewrites.iter().map(|rule| rule.to.as_str()).collect();
    assert_eq!(froms, ["/app/index.html", "/*.html", "/index.html"], "the page for every address comes last");
    assert_eq!((meta.headers[0].pattern.as_str(), meta.headers[0].set.as_slice()), ("/*", headers[0].1.as_slice()));
    // The names of a template stay.
    let sphinx = of_project(templates::find("sphinx").unwrap(), &ProjectFacts { name: "a", host: "a.test", root: "docs/_build/html", exclude: &exclude, ..ProjectFacts::default() }, NOW).unwrap();
    assert_eq!(sitefile::parse(&sphinx, NOW).unwrap().meta.package.exclude, ["/.buildinfo", "/_redirects", "/_headers"]);
    let plain = of_project(templates::find("hugo").unwrap(), &ProjectFacts { name: "a", host: "a.test", root: "public", ..ProjectFacts::default() }, NOW).unwrap();
    assert!(!plain.contains("redirects") && !plain.contains("exclude") && !plain.contains("headers"), "{plain}");
    assert!(of_project(templates::find("hugo").unwrap(), &ProjectFacts { name: "a", host: "no host", root: "public", ..ProjectFacts::default() }, NOW).is_err());
}

#[test]
fn a_part_that_is_turned_off_is_written_and_what_else_stands_there_stays() {
    let of = |more: &str| format!("{{ \"format\": 3, \"site\": {{ \"name\": \"A\", \"hosts\": [\"a.test\"], \"kind\": \"static\" }}{more} }}");
    let set = |more: &str, on: &[Part]| {
        let text = optimize(&of(more), on, NOW).unwrap();
        assert_eq!(optimized(&text, NOW).unwrap(), on, "{text}");
        text
    };
    assert_eq!(optimized(&of(""), NOW).unwrap(), Part::ALL);
    assert_eq!(set("", &Part::ALL), of(""), "everything is on without a word, and the file stays as it is");
    assert!(set("", &[]).contains("\"optimize\": false"));
    assert!(set("", &[Part::Texts, Part::Copies]).contains("\"optimize\": { \"pictures\": false }"));
    assert!(set(", \"optimize\": false", &[Part::Pictures, Part::Texts]).contains("\"optimize\": { \"variants\": [] }"));
    assert!(!set(", \"optimize\": { \"texts\": false }", &Part::ALL).contains("optimize"));
    let named = ", \"optimize\": { \"variants\": [\"gzip\"], \"hashed_names\": [\"/assets/*\"], \"texts\": false }";
    let off = set(named, &[]);
    assert!(off.contains("\"hashed_names\": [\"/assets/*\"]") && off.contains("\"variants\": []"), "{off}");
    let on = set(named, &Part::ALL);
    assert!(on.contains("[\"gzip\"]") && !on.contains("texts"), "a list of copies that the person wrote stays: {on}");
    assert!(optimize("{ \"format\": 3,\n  \"page\": [] }", &[], NOW).unwrap_err().detail.starts_with("azproxy.json line 2"));
}

#[test]
fn a_site_of_a_template_gets_its_address_and_keeps_the_rest() {
    let base = "{\n  \"format\": 3,\n  \"site\": { \"name\": \"Garden\", \"hosts\": [\"garden.example.org\"], \"kind\": \"static\" },\n  \"package\": { \"root\": \"dist\" }\n}\n";
    let text = hosted(base, "www.garden.test", NOW).unwrap();
    let meta = sitefile::parse(&text, NOW).unwrap().meta;
    assert_eq!((meta.site.hosts, meta.site.name.as_str(), meta.package.root.as_str()), (vec!["www.garden.test".to_string()], "Garden", "dist"));
    assert!(hosted("[1]", "www.garden.test", NOW).is_err());
}

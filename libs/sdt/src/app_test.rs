use super::*;
use crate::{
    json,
    manifest::{Body, Enc},
};

const FULL: &str = r#"{
  "app": {"shell": "/app.html", "state": {"persist": "opfs", "quota_mb": 512}, "network": ["api.example.org", "*.cdn.example.org"]},
  "requires": ["own-service-worker", "cross-origin-isolation", "opfs"],
  "runtimes": [{"id": "php", "src": "/runtime/php.wasm", "load": "interaction", "requires": ["wasm"]}]
}"#;

fn parse(text: &str) -> Json {
    json::parse(text.as_bytes(), 1 << 16).unwrap()
}

fn declared(text: &str) -> Declared {
    declared_from_json(&parse(text)).unwrap()
}

fn refused(text: &str) -> String {
    declared_from_json(&parse(text)).unwrap_err()
}

fn row(path: &str, content_type: &str, length: u64) -> FileRow {
    FileRow {
        path: path.to_string(),
        content_type: content_type.to_string(),
        bodies: vec![Body { enc: Enc::Identity, block: 0, offset: 0, length, sha256: [3; 32] }],
        etag: FileRow::etag_of(&[3; 32]),
        hot: false,
        immutable: false,
    }
}

fn member(declared: &Declared, name: &str) -> Json {
    declared.members().into_iter().find(|(found, _)| found == name).map(|(_, value)| value).unwrap_or_else(|| panic!("no member {name}"))
}

#[test]
fn the_full_declaration_reads_and_its_members_read_back_as_they_were_written() {
    let mut full = declared(FULL);
    let app = full.app.clone().unwrap();
    assert_eq!((app.shell.as_str(), app.persist, app.quota_mb), ("/app.html", Persist::Opfs, 512));
    assert_eq!(app.network, Network::Hosts(vec!["api.example.org".to_string(), "*.cdn.example.org".to_string()]));
    assert_eq!(full.requires, ["own-service-worker", "cross-origin-isolation", "opfs"]);
    assert_eq!((full.runtimes[0].id.as_str(), full.runtimes[0].load, full.runtimes[0].size), ("php", Load::Interaction, 0));
    full.runtimes[0].size = 31_457_280;
    assert_eq!(parse_app(&member(&full, "app")).unwrap(), app);
    assert_eq!(parse_runtimes(&member(&full, "runtimes"), true).unwrap(), full.runtimes);
    assert_eq!(parse_words(&member(&full, "requires"), "requires", &REQUIRES).unwrap(), full.requires);
    assert_eq!(full.critical(), ["app", "requires", "runtimes"]);
}

#[test]
fn an_empty_declaration_is_a_site_and_a_site_may_have_runtimes_and_requires_without_an_app() {
    let none = declared("{}");
    assert!(none.is_empty() && none.members().is_empty() && none.critical().is_empty());
    let site = declared(r#"{"requires": ["opfs"], "runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle"}]}"#);
    assert!(site.app.is_none() && !site.is_empty());
    assert_eq!(site.critical(), ["requires", "runtimes"]);
}

#[test]
fn an_app_with_no_network_and_no_state_says_so_by_default() {
    let app = declared(r#"{"app": {"shell": "/a.html", "state": {"persist": "none"}}}"#).app.unwrap();
    assert_eq!((app.network, app.persist, app.quota_mb), (Network::None, Persist::None, 0));
    let named = declared(r#"{"app": {"kind": "client-run", "shell": "/a.html", "state": {"persist": "idb"}, "network": "none"}}"#).app.unwrap();
    assert_eq!((named.network, named.persist), (Network::None, Persist::Idb));
}

#[test]
fn an_app_that_is_not_well_formed_is_refused_with_the_member_in_the_sentence() {
    let state = r#""state": {"persist": "none"}"#;
    for (text, word) in [
        (format!(r#"{{"app": {{"kind": "server-run", "shell": "/a.html", {state}}}}}"#), "client-run"),
        (format!(r#"{{"app": {{"shell": "a.html", {state}}}}}"#), "app.shell"),
        (format!(r#"{{"app": {{{state}}}}}"#), "app.shell"),
        (r#"{"app": {"shell": "/a.html"}}"#.to_string(), "app.state"),
        (r#"{"app": {"shell": "/a.html", "state": {"persist": "cloud"}}}"#.to_string(), "persist"),
        (r#"{"app": {"shell": "/a.html", "state": {"persist": "none", "quota_mb": 5}}}"#.to_string(), "quota_mb"),
        (r#"{"app": {"shell": "/a.html", "state": {"persist": "idb", "quota_mb": 1048577}}}"#.to_string(), "quota_mb"),
        (r#"{"app": []}"#.to_string(), "app must be an object"),
        (format!(r#"{{"app": {{"shell": "/a.html", {state}, "network": "all"}}}}"#), "app.network"),
        (format!(r#"{{"app": {{"shell": "/a.html", {state}, "network": []}}}}"#), "app.network"),
    ] {
        let message = refused(&text);
        assert!(message.contains(word), "{text}: {message}");
    }
}

#[test]
fn a_host_that_is_more_than_a_host_name_never_reaches_the_policy() {
    for good in ["example.org", "api.example.org", "*.example.org", "a-b.example.org", "localhost", "127.0.0.1"] {
        assert!(host_is_plain(good), "{good}");
    }
    for bad in ["", "*", "*.", "https://example.org", "example.org:8080", "example.org/path", "Example.org", "-a.example.org", "a-.example.org", "a..b", "a b.org", "a;b.org", "a'b.org", "*.*.org", "example.org."] {
        assert!(!host_is_plain(bad), "{bad:?}");
        let text = format!(r#"{{"app": {{"shell": "/a.html", "state": {{"persist": "none"}}, "network": [{bad:?}]}}}}"#);
        assert!(refused(&text).contains("plain host name"), "{bad:?}");
    }
    let twice = r#"{"app": {"shell": "/a.html", "state": {"persist": "none"}, "network": ["a.org", "a.org"]}}"#;
    assert!(refused(twice).contains("twice"));
    let hosts: Vec<String> = (0..=MAX_HOSTS).map(|number| format!("\"h{number}.org\"")).collect();
    let many = format!(r#"{{"app": {{"shell": "/a.html", "state": {{"persist": "none"}}, "network": [{}]}}}}"#, hosts.join(","));
    assert!(refused(&many).contains("1 to 32"));
}

#[test]
fn requires_and_runtimes_that_are_not_well_formed_are_refused() {
    let run = r#""id": "m", "src": "/m.wasm", "load": "idle""#;
    for (text, word) in [
        (r#"{"requires": ["gps"]}"#.to_string(), "none of"),
        (r#"{"requires": ["opfs", "opfs"]}"#.to_string(), "twice"),
        (r#"{"requires": ["opfs", "own-service-worker", "cross-origin-isolation", "opfs"]}"#.to_string(), "at most 3"),
        (r#"{"requires": "opfs"}"#.to_string(), "list"),
        (format!(r#"{{"runtimes": [{{{run}}}, {{{run}}}]}}"#), "twice"),
        (r#"{"runtimes": [{"id": "m", "src": "/m.wasm"}]}"#.to_string(), "when it loads"),
        (r#"{"runtimes": [{"id": "m", "src": "/m.wasm", "load": "soon"}]}"#.to_string(), "when it loads"),
        (r#"{"runtimes": [{"id": "m", "src": "m.wasm", "load": "idle"}]}"#.to_string(), "src of runtime m"),
        (r#"{"runtimes": [{"id": "m x", "src": "/m.wasm", "load": "idle"}]}"#.to_string(), "no id"),
        (r#"{"runtimes": [{"src": "/m.wasm", "load": "idle"}]}"#.to_string(), "no id"),
        (r#"{"runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle", "size": 5}]}"#.to_string(), "build counts it"),
        (r#"{"runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle", "requires": ["gps"]}]}"#.to_string(), "none of"),
        (r#"{"runtimes": {}}"#.to_string(), "list"),
        (r#"{"runtimes": [1]}"#.to_string(), "must be an object"),
    ] {
        let message = refused(&text);
        assert!(message.contains(word), "{text}: {message}");
    }
    let many: Vec<String> = (0..=MAX_RUNTIMES).map(|number| format!(r#"{{"id": "r{number}", "src": "/r{number}.wasm", "load": "idle"}}"#)).collect();
    assert!(refused(&format!(r#"{{"runtimes": [{}]}}"#, many.join(","))).contains("at most 64"));
}

#[test]
fn a_declaration_is_strict_about_names_so_a_misspelling_is_not_a_default() {
    for (text, word) in [
        (r#"{"serviceworker": {"src": "/sw.js"}}"#, "serviceworker"),
        (r#"{"runtime": []}"#, "runtime"),
        (r#"{"app": {"shell": "/a.html", "state": {"persist": "none"}, "networks": "none"}}"#, "networks"),
        (r#"{"app": {"shell": "/a.html", "state": {"persist": "none", "quota": 1}}}"#, "quota"),
        (r#"{"runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle", "preload": true}]}"#, "preload"),
        (r#"[]"#, "must be an object"),
    ] {
        let message = refused(text);
        assert!(message.contains(word), "{text}: {message}");
    }
}

#[test]
fn a_runtime_needs_the_site_to_require_what_it_requires_and_opfs_state_needs_opfs() {
    let run = refused(r#"{"runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle", "requires": ["wasm", "cross-origin-isolation"]}]}"#);
    assert!(run.contains("runtime m requires \"cross-origin-isolation\""), "{run}");
    let ok = declared(r#"{"requires": ["cross-origin-isolation"], "runtimes": [{"id": "m", "src": "/m.wasm", "load": "idle", "requires": ["wasm", "cross-origin-isolation"]}]}"#);
    assert_eq!(ok.runtimes[0].requires, ["wasm", "cross-origin-isolation"]);
    let state = refused(r#"{"app": {"shell": "/a.html", "state": {"persist": "opfs"}}}"#);
    assert!(state.contains("must list \"opfs\""), "{state}");
    declared(r#"{"requires": ["opfs"], "app": {"shell": "/a.html", "state": {"persist": "opfs"}}}"#);
}

#[test]
fn the_members_are_checked_against_the_files() {
    let rows = vec![row("/app.html", "text/html; charset=utf-8", 10), row("/runtime/php.wasm", "application/wasm", 31_457_280), row("/runtime/readme.txt", "text/plain; charset=utf-8", 3)];
    let mut full = declared(FULL);
    full.runtimes[0].size = 31_457_280;
    check(&full, &rows).unwrap();
    check(&Declared::default(), &[]).unwrap();

    let mut no_shell = full.clone();
    no_shell.app.as_mut().unwrap().shell = "/missing.html".to_string();
    let problem = check(&no_shell, &rows).unwrap_err();
    assert_eq!((problem.rule, problem.code), (17, "sdt-reject-closure"));
    assert!(problem.detail.contains("/missing.html"), "{}", problem.detail);

    let mut no_runtime = full.clone();
    no_runtime.runtimes[0].src = "/runtime/other.wasm".to_string();
    assert_eq!(check(&no_runtime, &rows).unwrap_err().code, "sdt-reject-closure");

    let mut wrong_size = full.clone();
    wrong_size.runtimes[0].size = 1;
    let problem = check(&wrong_size, &rows).unwrap_err();
    assert_eq!(problem.code, "sdt-reject-runtime");
    assert!(problem.detail.contains("31457280"), "{}", problem.detail);

    let mut wrong_type = rows.clone();
    wrong_type[1].content_type = "application/octet-stream".to_string();
    let problem = check(&full, &wrong_type).unwrap_err();
    assert_eq!(problem.code, "sdt-reject-runtime");
    assert!(problem.detail.contains("application/wasm"), "{}", problem.detail);

    let mut not_wasm = full.clone();
    not_wasm.runtimes[0].src = "/runtime/readme.txt".to_string();
    not_wasm.runtimes[0].size = 3;
    check(&not_wasm, &rows).unwrap();

    let mut words = full;
    words.requires.clear();
    assert_eq!(check(&words, &rows).unwrap_err().code, "sdt-reject-requires");
}

#[test]
fn the_words_of_every_choice_read_back() {
    for load in [Load::Eager, Load::Idle, Load::Visible, Load::Interaction] {
        assert_eq!(Load::of_word(load.word()), Some(load));
    }
    for persist in [Persist::Opfs, Persist::Idb, Persist::None] {
        assert_eq!(Persist::of_word(persist.word()), Some(persist));
    }
    assert_eq!((Load::of_word("later"), Persist::of_word("cloud")), (None, None));
}

use super::*;
use crate::testkit::{author_toml, Scratch};

fn announce(dir: &Path, secrets: &[(&str, &str)]) -> Announce {
    Announce { site: "blog.test".to_string(), version: 3, dir: dir.to_path_buf(), mode: Mode::Live, secrets: secrets.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect(), relay: None, outside: None, apart: false }
}

fn meta(extra: &str) -> SiteMeta {
    let text = author_toml("blog.test", "memory_mb = 64", extra);
    sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &SdtLimits::default()).unwrap()
}

#[test]
fn the_call_is_read_and_written_back_the_same() {
    let call = announce(Path::new("/var/lib/azproxy/versions/3-abc"), &[("WP_SECRET", "s3cr3t-s3cr3t")]);
    let again = Announce::from_json(&call.to_json()).unwrap();
    assert_eq!(again, call);
}

#[test]
fn the_way_to_the_database_is_read_back_and_shows_no_password() {
    let link = RelayLink { socket: PathBuf::from("/run/a.sock"), user: "azl".to_string(), password: "geheim-geheim".to_string(), database: "wp".to_string(), port: None, client: None };
    let mut call = announce(Path::new("/v"), &[]);
    call.relay = Some(link.clone());
    assert_eq!(Announce::from_json(&call.to_json()).unwrap(), call);
    assert!(!format!("{call:?}").contains("geheim"));
    let other = RelayLink { password: "another".to_string(), ..link.clone() };
    assert!(link.id().len() == 16 && link.id() != other.id() && link.id() == RelayLink { port: Some(7), ..link.clone() }.id());
    for (from, to) in [("/run/a.sock", "run/a.sock"), ("/run/a.sock", "/run/../a.sock"), ("\"azl\"", "\"\""), ("\"wp\"", "7"), ("geheim-geheim", "a\\nb")] {
        let text = call.to_json().replace(from, to);
        assert!(Announce::from_json(&text).unwrap_err().contains("relay"), "{text}");
    }
}

#[test]
fn a_call_with_a_wrong_name_is_refused_with_a_sentence() {
    for (text, why) in [
        ("[]", "object"),
        (r#"{"version":1,"dir":"/a"}"#, "site"),
        (r#"{"site":"Blog.Test","version":1,"dir":"/a"}"#, "lower-case"),
        (r#"{"site":"a.test","dir":"/a"}"#, "version"),
        (r#"{"site":"a.test","version":1}"#, "dir"),
        (r#"{"site":"a.test","version":1,"dir":"relative/path"}"#, "absolute"),
        (r#"{"site":"a.test","version":1,"dir":"/a/../etc"}"#, "absolute"),
        (r#"{"site":"a.test","version":1,"dir":"/a","mode":"now"}"#, "live, candidate or preview"),
        (r#"{"site":"a.test","version":1,"dir":"/a","secrets":{"lower":"x"}}"#, "A-Z"),
        (r#"{"site":"a.test","version":1,"dir":"/a","secrets":{"A":1}}"#, "text"),
        ("not json", "JSON"),
    ] {
        let error = Announce::from_json(text).unwrap_err();
        assert!(error.contains(why), "{text}: {error}");
    }
}

#[test]
fn a_host_name_is_checked_for_its_alphabet_and_its_dots() {
    for good in ["a.test", "blog.example.org", "x-1.y"] {
        assert!(host_ok(good), "{good}");
    }
    for bad in ["", "A.test", ".a", "a.", "a..b", "-a", "a b", "a/b", "ä.test"] {
        assert!(!host_ok(bad), "{bad}");
    }
}

#[test]
fn the_plan_takes_the_secrets_the_run_table_lists_and_names_one_that_is_missing() {
    let scratch = Scratch::new("plan");
    std::fs::create_dir_all(scratch.path().join("tree")).unwrap();
    let plan = Plan::from_meta(&announce(scratch.path(), &[("APP_SECRET", "abcdefgh"), ("OTHER", "ignored")]), &meta("")).unwrap();
    assert_eq!(plan.secrets, vec![("APP_SECRET".to_string(), "abcdefgh".to_string())]);
    assert_eq!((plan.host.as_str(), plan.version), ("blog.test", 3));
    assert_eq!(plan.health.path, "/health");
    let error = Plan::from_meta(&announce(scratch.path(), &[]), &meta("")).unwrap_err();
    assert!(error.contains("APP_SECRET") && error.contains("azproxy set --site blog.test --secret APP_SECRET --network NAME"), "{error}");
}

#[test]
fn a_version_without_its_tree_or_for_another_host_or_kind_is_refused() {
    let scratch = Scratch::new("plan2");
    let error = Plan::from_meta(&announce(scratch.path(), &[("APP_SECRET", "abcdefgh")]), &meta("")).unwrap_err();
    assert!(error.contains("tree/"), "{error}");
    std::fs::create_dir_all(scratch.path().join("tree")).unwrap();
    let mut other = announce(scratch.path(), &[("APP_SECRET", "abcdefgh")]);
    other.site = "other.test".to_string();
    assert!(Plan::from_meta(&other, &meta("")).unwrap_err().contains("not one of the hosts"));
}

#[test]
fn placeholders_are_filled_and_a_missing_value_is_named() {
    let secrets = vec![("APP_SECRET".to_string(), "xyz".to_string())];
    assert_eq!(expand("https://${HOST}:${PORT}/${secret:APP_SECRET}", "a.test", Some(20001), &secrets).unwrap(), "https://a.test:20001/xyz");
    assert_eq!(expand("plain", "a.test", None, &[]).unwrap(), "plain");
    assert!(expand("${PORT}", "a.test", None, &[]).unwrap_err().contains("PORT"));
    assert!(expand("${secret:NOPE}", "a.test", None, &secrets).unwrap_err().contains("NOPE"));
    assert!(expand("${unknown}", "a.test", None, &[]).is_err());
    assert!(expand("a ${ b", "a.test", None, &[]).is_err());
}

#[test]
fn the_static_routes_that_read_a_mount_are_in_the_plan_and_those_that_read_the_tree_are_not() {
    let scratch = Scratch::new("plan");
    std::fs::create_dir_all(scratch.path().join("tree")).unwrap();
    let routes = "[[routes.static]]\nprefix = \"/assets/\"\nfrom = \"tree\"\n[[routes.static]]\nprefix = \"/files/\"\nfrom = \"mount:db\"\n";
    let plan = Plan::from_meta(&announce(scratch.path(), &[("APP_SECRET", "abcdefgh")]), &meta(routes)).unwrap();
    assert_eq!(plan.statics, vec![MountRoute { prefix: "/files/".to_string(), mount: "db".to_string() }]);
    let none = Plan::from_meta(&announce(scratch.path(), &[("APP_SECRET", "abcdefgh")]), &meta("")).unwrap();
    assert!(none.statics.is_empty());
}

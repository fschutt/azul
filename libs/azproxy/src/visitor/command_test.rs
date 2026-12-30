use azul_storage::testing::TempDir;

use crate::{
    cli::{self, Env},
    commands,
    control::trust,
    records::public_text,
    store::Store,
};

const SITE: &str = "site.example.org";

/// Runs `azproxy access` with `words`; the status, the output and the errors.
fn run(env: &Env, words: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = std::iter::once("access").chain(words.iter().copied()).map(str::to_string).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = cli::run(&args, env, &mut out, &mut err);
    (status, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn the_settings_of_a_proxy_on_this_computer_are_set_shown_and_changed() {
    let dir = TempDir::new("azproxy-access-command");
    let env = Env { home: Some(dir.path().join("home")), now: 1_800_000_000, ..Env::default() };
    let store = Store::new(dir.path().join("proxy"));
    commands::keygen(store.root(), commands::Keys::Missing, &mut Vec::new()).unwrap();
    store.ensure_site(SITE).unwrap();
    let keys = cli::home_of(&env).unwrap().control_keys(true).unwrap();
    trust(&store, &public_text(&keys.keys.verify_keys()), false).unwrap();
    let root = store.root().display().to_string();
    let here = |words: &[&str]| run(&env, &[words, &["--site", SITE, "--root", &root]].concat());
    let (status, shown, err) = here(&["show"]);
    assert!(status == 0 && shown.contains("\"mode\": \"anonymous\"") && shown.contains("\"serial\": 0"), "{shown}{err}");
    assert_eq!(here(&["rotate"]).0, 2, "nothing to rotate");
    let file = dir.path().join("access.json");
    std::fs::write(&file, r#"{"mode":"team","team":[{"id":"anna","email":"anna@example.org"}],"mail":{"host":"smtp.example.org","user":"u","password":"mail-pw","from":"a@example.org"}}"#).unwrap();
    let path = file.display().to_string();
    let (status, out, err) = here(&["set", "--file", &path]);
    assert_eq!((status, out.as_str()), (0, "access of site.example.org: taken, serial 1800000000\n"), "{err}");
    assert_eq!(here(&["rotate"]).1, "access of site.example.org: taken, serial 1800000001\n");
    let (_, shown, _) = here(&["show"]);
    assert!(shown.contains("\"mode\": \"team\"") && shown.contains("\"keys\": 2") && !shown.contains("mail-pw"), "{shown}");
    let (status, address, err) = here(&["invite", "--member", "anna"]);
    assert!(status == 0 && address.starts_with("https://site.example.org/_azl/auth/sign-in?invite="), "{address}{err}");
    assert_eq!(here(&["invite", "--member", "zoe"]).0, 2);
    assert_eq!(here(&["sign-out"]).1, "access of site.example.org: taken, serial 1800000002\n");
    assert!(here(&["raw"]).1.starts_with("azproxy-access-raw 1 held\nazproxy-access 1\n"));
    assert_eq!(run(&env, &["raw", "--site", "other.example.org", "--root", &root]).1, "azproxy-access-raw 1 no-site\n");
    std::fs::write(&file, "{\"mode\":\"users\"}").unwrap();
    let (status, _, err) = here(&["set", "--file", &path]);
    assert!(status == 2 && err.contains("user table"), "{err}");
}

#[test]
fn a_call_that_names_no_site_or_no_server_or_two_is_refused() {
    let dir = TempDir::new("azproxy-access-usage");
    let env = Env { home: Some(dir.path().join("home")), ..Env::default() };
    for words in [&["show"][..], &["show", "--site", "no host"], &["show", "--site", SITE], &["what", "--site", SITE, "--root", "/x"], &["show", "--site", SITE, "--root", "/x", "--proxy", "a"], &["raw", "--site", SITE], &["check", "--site", SITE], &["show", "--adopt", "--replace", "--site", SITE, "--root", "/x"], &["rotate", "--replace", "--site", SITE, "--root", "/x"], &["set", "--site", SITE, "--root", "/x"]] {
        assert_eq!(run(&env, words).0, 64, "{words:?}");
    }
}

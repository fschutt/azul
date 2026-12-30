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
    commands::make_keys(&store, commands::Keys::Missing, &mut Vec::new()).unwrap();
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

#[test]
fn the_owner_lists_the_passkeys_and_removes_the_ones_of_a_person() {
    use crate::visitor::journal::{self, Passkey};
    let dir = TempDir::new("azproxy-access-passkeys");
    let env = Env { home: Some(dir.path().join("home")), now: 1_800_000_000, ..Env::default() };
    let store = Store::new(dir.path().join("proxy"));
    commands::make_keys(&store, commands::Keys::Missing, &mut Vec::new()).unwrap();
    let site = store.ensure_site(SITE).unwrap();
    let keys = cli::home_of(&env).unwrap().control_keys(true).unwrap();
    trust(&store, &public_text(&keys.keys.verify_keys()), false).unwrap();
    let root = store.root().display().to_string();
    let here = |words: &[&str]| run(&env, &[words, &["--site", SITE, "--root", &root]].concat());
    assert_eq!(here(&["passkeys"]), (0, "nobody has a passkey\n".to_string(), String::new()));
    let file = dir.path().join("access.json");
    std::fs::write(&file, r#"{"mode":"team","team":[{"id":"anna","email":"anna@example.org"}]}"#).unwrap();
    let (status, _, err) = here(&["set", "--file", &file.display().to_string()]);
    assert_eq!(status, 0, "{err}");
    for (id, subject, name) in [(&b"1"[..], "anna", "Phone"), (&b"2"[..], "anna", "Laptop"), (&b"3"[..], "bob", "")] {
        let key = Passkey { subject: subject.to_string(), public: vec![1; 91], made: env.now, invite: "-".to_string(), name: name.to_string() };
        journal::update(&site, |journal| journal.add_passkey(id, key, env.now)).unwrap().0.unwrap();
    }
    let (_, listed, _) = here(&["passkeys"]);
    assert!(listed.starts_with("passkeys: 3\nanna (anna@example.org): ") && listed.contains("Phone, since ") && listed.contains("bob: no name, since "), "{listed}");
    assert_eq!(here(&["remove"]).0, 64, "nobody was named");
    assert_eq!(here(&["remove", "--member", "Anna@example.org"]).1, "2 passkeys of anna are removed, and every session of theirs has ended\n");
    assert!(here(&["remove", "--member", "anna", "--json"]).1.contains("anna has no passkey here"));
    assert!(here(&["passkeys"]).1.starts_with("passkeys: 1\nbob: "));
    assert!(journal::load(&site).unwrap().is_out("x", "anna", env.now));
}

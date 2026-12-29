use azul_storage::testing::TempDir;

use super::*;
use crate::{
    cli::{Input, Vars},
    keychain::Keychain,
    outside::smtp::tests::{Mood, Server},
};

const HOST: &str = "blog.example.org";

struct Rig {
    _dir: TempDir,
    store: Store,
}

fn rig() -> Rig {
    let dir = TempDir::new("mail-command");
    let store = Store::new(&dir.path().join("proxy"));
    store.ensure_site(HOST).unwrap();
    Rig { _dir: dir, store }
}

impl Rig {
    fn go(&self, line: &str, stdin: Option<&'static str>) -> (Result<i32, i32>, String) {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).chain(["--root".to_string(), self.store.root().display().to_string()]).collect();
        let env = Env { home: None, keychain: Keychain::files(), exe_dir: None, ssh_dir: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: stdin.map(|text| Input::new(move |most| Ok(text.as_bytes().iter().copied().take(most).collect()))), allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, #[cfg(feature = "install")] ssh: None, colour: false };
        let mut out = Vec::new();
        let done = crate::args::parse(crate::help::find("mail").unwrap(), &words).and_then(|parsed| run(&parsed, &env, &mut out));
        (done.map_err(|failure| failure.exit), String::from_utf8(out).unwrap())
    }

    fn json(&self, line: &str) -> Value {
        let (code, value) = self.tried(line);
        assert_eq!(code, 0, "{line}: {value}");
        value
    }

    /// The exit status and the JSON.
    fn tried(&self, line: &str) -> (i32, Value) {
        let (code, text) = self.go(&format!("{line} --json"), None);
        (code.unwrap(), serde_json::from_str(&text).unwrap())
    }
}

#[test]
fn the_owner_sets_changes_shows_and_takes_away_the_mail_server() {
    let rig = rig();
    assert_eq!(rig.json("status --site blog.example.org")["is"], "not-set-up");
    let (code, text) = rig.go("set --site blog.example.org --host mail.example.org --user blog --from blog@example.org", Some("the-password\n"));
    assert_eq!((code, text.as_str()), (Ok(0), "blog.example.org sends its mails through mail.example.org as blog@example.org; the mails of a version that only a preview shows go to nobody\n"));
    let status = rig.json("status --site blog.example.org");
    assert_eq!((status["is"].as_str(), status["settings"]["server"]["port"].as_u64(), status["settings"]["per_hour"].as_u64()), (Some("set"), Some(587), Some(200)));
    assert!(!status.to_string().contains("the-password"));
    assert_eq!((&status["settings"]["previews"], &status["held"]), (&json!("hold"), &json!([])));
    // One thing changed, the rest stays, the password too.
    assert_eq!(rig.go("set --site blog.example.org --per-hour 30", None).0, Ok(0));
    let Stand::Set(settings) = settings::stand(rig.store.proxy_root(), HOST) else { panic!("not set") };
    assert_eq!((settings.per_hour, settings.server.password.as_ref().map(|text| text.as_str()), settings.server.user.as_deref()), (30, Some("the-password"), Some("blog")));
    let (code, text) = rig.go("set --site blog.example.org --previews send", None);
    assert!(code == Ok(0) && text.contains("the mails of its previews go out, too"), "{text}");
    assert_eq!(rig.go("set --site blog.example.org --user blog --keep-password --port 465", None).0, Ok(0));
    assert_eq!(rig.json("status --site blog.example.org")["settings"]["previews"], "send", "what is not said stays");
    // Another server never gets the password of this one.
    assert!(rig.go("set --site blog.example.org --host mail.example.com", None).0.is_err());
    assert_eq!(rig.go("set --site blog.example.org --host mail.example.com --no-login", None).0, Ok(0));
    let Stand::Set(settings) = settings::stand(rig.store.proxy_root(), HOST) else { panic!("not set") };
    assert_eq!((settings.server.password.as_ref(), settings.server.implicit_tls), (None, true));
    assert_eq!(rig.go("off --site blog.example.org", None).0, Ok(0));
    assert_eq!(rig.json("status --site blog.example.org")["is"], "not-set-up");
}

/// Two people change the mail settings at the same moment, each another part. The later one must not bring the old value of the other part back.
#[test]
fn two_changes_at_once_both_hold() {
    let rig = rig();
    assert_eq!(rig.go("set --site blog.example.org --host mail.example.org --no-login --from blog@example.org", None).0, Ok(0));
    let (site, root) = (rig.store.site(HOST).unwrap(), rig.store.proxy_root());
    // The first one has read the settings and has not written yet.
    let turn = lock::turn(site.root(), Thing::MailServer, "another program", lock::WAIT).unwrap();
    let Stand::Set(first) = settings::stand(root, HOST) else { panic!("not set") };
    std::thread::scope(|scope| {
        let second = scope.spawn(|| rig.go("set --site blog.example.org --previews send", None));
        std::thread::sleep(std::time::Duration::from_millis(300));
        settings::keep(root, HOST, &MailSettings { per_hour: 30, ..*first }).unwrap();
        drop(turn);
        assert_eq!(second.join().unwrap().0, Ok(0));
    });
    let Stand::Set(now) = settings::stand(root, HOST) else { panic!("not set") };
    assert_eq!((now.per_hour, now.previews), (30, Previews::Send));
}

#[test]
fn a_call_that_is_none_changes_nothing() {
    let rig = rig();
    for line in [
        "--site blog.example.org",
        "send --site blog.example.org",
        "set --host mail.example.org --from a@b.example",
        "set --site blog.example.org",
        "set --site blog.example.org --host mail.example.org",
        "set --site blog.example.org --host mail.example.org --from a@b.example --port many",
        "set --site blog.example.org --host mail.example.org --from a@b.example --user x --no-login",
        "set --site blog.example.org --host mail.example.org --from a@b.example --previews live",
        "status --site blog.example.org --previews send",
        "status --site blog.example.org --host mail.example.org",
        "test --site blog.example.org --user x",
        "test --site blog.example.org",
        "test --site blog.example.org --to nobody",
        "status --site blog.example.org --limit 0",
    ] {
        assert_eq!(rig.go(line, None).0, Err(64), "{line}");
    }
    assert!(rig.go("set --site blog.example.org --host mail.example.org --user x --from a@b.example", None).0.is_err(), "a user needs a password");
    assert!(rig.go("status --site other.example.org", None).0.is_err(), "a site that is not there");
    assert_eq!(settings::stand(rig.store.proxy_root(), HOST), Stand::NotSetUp);
}

#[test]
fn the_owner_sees_how_many_mails_of_a_preview_went_to_nobody() {
    let rig = rig();
    let site = rig.store.site(HOST).unwrap();
    for (version, to) in [(7, "anna@example.net"), (8, "bob@example.net"), (8, "carla@example.net")] {
        held::add(&site, version, to, 1_800_000_000 - 100 + version).unwrap();
    }
    let status = rig.json("status --site blog.example.org");
    assert_eq!(status["held"], json!([{ "version": 8, "mails": 2, "at": 1_799_999_908, "to": "carla@example.net" }, { "version": 7, "mails": 1, "at": 1_799_999_907, "to": "anna@example.net" }]));
    let (code, text) = rig.go("status --site blog.example.org", None);
    assert!(code == Ok(0) && text.contains("held 2 mails of the preview of version 8, the last one on ") && text.contains(" to carla@example.net\nheld 1 mail of the preview of version 7,"), "{text}");
    // A damaged list takes nothing else away, and it is no empty one.
    std::fs::write(site.mail_held_file(), "{").unwrap();
    let status = rig.json("status --site blog.example.org");
    assert_eq!((status["is"].as_str(), &status["held"]), (Some("not-set-up"), &Value::Null));
    let (code, text) = rig.go("status --site blog.example.org", None);
    assert!(code == Ok(0) && text.contains("how many mails of its previews were held is not known"), "{text}");
}

#[test]
fn a_test_mail_says_what_the_mail_server_answered() {
    let rig = rig();
    let (code, answer) = rig.tried("test --site blog.example.org --to me@example.net");
    assert_eq!((code, &answer["outcome"]["is"]), (1, &json!("not-set-up")));
    for (mood, is, words, status) in [(Mood::Good, "sent", "queued as 4XYZ", 0), (Mood::Spam, "refused-by-server", "looks like spam", 1), (Mood::GoneAfterText, "unknown", "", 75), (Mood::WrongLogin, "refused-by-server", "535 5.7.8", 1)] {
        let server = Server::new(mood);
        settings::keep(rig.store.proxy_root(), HOST, &server.settings()).unwrap();
        let (code, answer) = rig.tried("test --site blog.example.org --to me@example.net");
        assert_eq!((code, answer["outcome"]["is"].as_str()), (status, Some(is)));
        // The owner's computer reads the row from it: a mail that was not sent is not done, and one that nobody knows of is open.
        assert_eq!(rows::of_value(answer.clone()).end().code(), status);
        assert!(answer["outcome"]["words"].as_str().unwrap().contains(words), "{answer}");
        assert!(!answer.to_string().contains("owner-password"));
        let (code, text) = rig.go("test --site blog.example.org --to me@example.net", None);
        assert_eq!((code, text.contains(is)), (Ok(status), true), "{text}");
        if mood == Mood::Good {
            let heard = server.heard(2).remove(0);
            assert!(heard.contains("\r\nFrom: <blog@example.org>\r\nTo: <me@example.net>\r\n"), "{heard}");
        }
    }
}

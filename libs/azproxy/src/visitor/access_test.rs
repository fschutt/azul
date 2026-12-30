use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands,
    control::trust,
    records::{generate_control_key, public_text},
    visitor::testbed::{provider, users, NOW},
};

const SITE: &str = "site.example.org";

/// A server that no test has.
const ID: &str = "00112233445566778899aabbccddeeff";

fn first(settings: &Value) -> Access {
    Access::first(SITE, vec![ForServer::alone(ID)], Settings::from_json(settings, None).unwrap(), NOW, &mut OsRng).unwrap()
}

fn proxy(dir: &TempDir, name: &str, public: &VerifyKeys) -> Store {
    let store = Store::new(dir.path().join(name));
    commands::make_keys(&store, commands::Keys::Missing, &mut Vec::new()).unwrap();
    trust(&store, &public_text(public), false).unwrap();
    store.ensure_site(SITE).unwrap();
    store
}

#[test]
fn the_file_is_read_back_as_it_was_written_and_a_screen_sees_no_secret() {
    let mut value = provider("team");
    value["team"] = json!([{"id": "anna", "email": "anna@example.org", "groups": ["admin"]}]);
    value["mail"] = json!({"host": "smtp.example.org", "port": 465, "user": "u", "password": "mail-pw", "from": "a@example.org"});
    value["accent"] = json!("#aabbcc");
    let access = first(&value).rotated(NOW, &mut OsRng).unwrap();
    assert_eq!(Access::parse_body(&access.body()).unwrap(), access);
    assert!(access.settings.mail.as_ref().unwrap().implicit_tls);
    let shown = access.settings.to_json(false).to_string();
    assert!(!shown.contains("s/cret") && !shown.contains("mail-pw"), "{shown}");
    let debug = format!("{:?}", access.keys);
    assert_eq!(debug, format!("[SiteKey(from 0), SiteKey(from {})]", NOW + KEY_LEAD_SECONDS));
    // What the screen has is saved again: the secrets stay.
    let again = Settings::from_json(&access.settings.to_json(false), Some(&access.settings)).unwrap();
    assert_eq!(again, access.settings);
    // They stay with the place they were for: for another one the owner types them again, and is told so.
    for (path, value, name) in [("/idp/issuer", "https://evil.example", "client_secret"), ("/mail/host", "smtp.evil.example", "password")] {
        let mut moved = access.settings.to_json(false);
        *moved.pointer_mut(path).unwrap() = json!(value);
        let refusal = Settings::from_json(&moved, Some(&access.settings)).unwrap_err();
        assert!(refusal.text.contains(name) && refusal.text.contains("typed again"), "{}", refusal.text);
        // Left out altogether it is not kept either.
        moved.pointer_mut(path.rsplit_once('/').unwrap().0).unwrap().as_object_mut().unwrap().remove(name);
        let moved = Settings::from_json(&moved, Some(&access.settings)).unwrap();
        assert!(if name == "password" { moved.mail.unwrap().password.is_none() } else { moved.idp.unwrap().client_secret.is_none() });
    }
}

#[test]
fn settings_that_are_not_right_are_refused_with_a_sentence() {
    let with = |mut value: Value, path: &str, new: Value| {
        *value.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = new;
        value
    };
    let cases = [
        (json!([]), "object"),
        (json!({"mode": "everybody"}), "none of"),
        (json!({"mode": "users"}), "user table"),
        (json!({"mode": "idp"}), "identity provider"),
        (json!({"mode": "team"}), "at least one person"),
        (json!({"mode": "passkeys", "signup": "maybe"}), "open or invite"),
        (json!({"mode": "passkeys", "colour": "red"}), "colour"),
        (json!({"accent": "red"}), "colour of the form"),
        (json!({"session_hours": 0}), "from 1 to"),
        (json!({"session_hours": MAX_SESSION_HOURS + 1}), "from 1 to"),
        (json!({"require": ["members"]}), "members"),
        (json!({"mode": "passkeys", "require": "/members/*"}), "list of paths"),
        (json!({"title": "a\nb"}), "one line"),
        (with(users(), "/users/table", json!("users; DROP TABLE users")), "no name of a table"),
        (with(users(), "/users/login", json!("a`b")), "no name of a table"),
        (with(users(), "/users/kinds", json!(["md5"])), "bcrypt, argon2id, phpass"),
        (with(users(), "/users/kinds", json!([])), "bcrypt, argon2id, phpass"),
        (with(users(), "/users/claims", json!({"user.secret": "HASH"})), "never a claim"),
        (with(users(), "/users/claims", json!({"user.id": "email"})), "no name for a claim"),
        (with(users(), "/users/claims", json!({"user.x": "a b"})), "names no source"),
        (with(provider("idp"), "/idp/issuer", json!("http://id.example.org")), "no address"),
        (with(provider("idp"), "/idp/issuer", json!("https://id.example.org/?a=b")), "no address"),
        (with(provider("idp"), "/idp/issuer", json!("https://user@id.example.org")), "no address"),
    ];
    for (value, words) in cases {
        let refusal = Settings::from_json(&value, None).unwrap_err();
        assert!(refusal.code == "access-malformed" && refusal.text.contains(words), "{value}: {}", refusal.text);
    }
    let twice = json!({"mode": "team", "team": [{"email": "a@b.de"}, {"email": "A@b.de"}]});
    assert!(Settings::from_json(&twice, None).unwrap_err().text.contains("twice"));
    let mut mail = users();
    mail["users"]["email_link"] = json!("email");
    assert!(Settings::from_json(&mail, None).unwrap_err().text.contains("mail server"));
    for bad in ["a@b", "@b.de", "a@.de", "a b@c.de", "a@b.de\r\nBcc: x", "<a@b.de>", "a@b@c.de"] {
        assert!(!mail_address(bad), "{bad:?}");
    }
    assert!(mail_address("anna.b+c@mail.example.org"));
}

fn id_of(proxy: &Store) -> ForServer {
    crate::serverlist::here(proxy).unwrap()
}

#[test]
fn a_server_takes_what_the_owner_signed_for_it_when_it_is_newer() {
    let dir = TempDir::new("azproxy-access");
    let (public, keys) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = proxy(&dir, "a", &public);
    let site = store.site(SITE).unwrap();
    let one = first(&users()).for_servers(vec![id_of(&store)], NOW);
    let two = one.with_settings(Settings::default(), NOW);
    let text = |access: &Access, keys: &SigningKeys| sign(access, keys, NOW, &mut OsRng).unwrap();
    let take = |text: &str| accept(&store, text, From::Peer, NOW);
    let code = |text: &str| take(text).unwrap_err().code;
    assert!(!is_marked(&site));
    assert_eq!(code(&text(&one, &stranger)), "access-signature");
    let good = text(&one, &keys);
    assert_eq!(code(&good.replace("\"serial\":", "\"serial\":9")), "access-signature");
    assert_eq!(code(good.split_once("\nsig ").unwrap().0), "access-malformed");
    assert_eq!(code(&text(&first(&users()), &keys)), "access-not-here", "a file for other servers");
    assert!(take(&good).unwrap().new && is_marked(&site));
    assert!(!take(&good).unwrap().new);
    take(&text(&two, &keys)).unwrap();
    assert_eq!(code(&good), "access-older");
    assert_eq!(held(&site, NOW).unwrap(), Some(two.clone()));
    let mut other = two.with_settings(Settings::default(), NOW);
    other.site = "other.example.org".to_string();
    assert_eq!(code(&text(&other, &keys)), "access-no-site", "a peer makes no site here");
    assert!(accept(&store, &text(&other, &keys), From::Owner(&Limits::default()), NOW).unwrap().new, "the owner does, before the first version");
    assert_eq!(accept(&store, &text(&Access { site: "third.example.org".to_string(), ..other }, &keys), From::Owner(&Limits { sites: 2, ..Limits::default() }), NOW).unwrap_err().code, "sites-full");
    let mut future = two.with_settings(Settings::default(), NOW + MAX_SKEW_SECONDS + 1);
    assert_eq!(code(&text(&future, &keys)), "access-future");
    future.issued = NOW;
    let path = file(&site);
    // A file that others may read, or that somebody changed, is an error and never "no settings".
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    assert!(held(&site, NOW).is_err());
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    std::fs::write(&path, "").unwrap();
    assert!(held(&site, NOW).is_err());
    take(&text(&future, &keys)).unwrap();
}

#[test]
fn two_changes_of_the_same_moment_end_as_the_same_one_on_every_server() {
    let dir = TempDir::new("azproxy-access-twins");
    let (public, keys) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (proxy(&dir, "a", &public), proxy(&dir, "b", &public));
    let base = first(&users()).for_servers(vec![id_of(&a), id_of(&b)], NOW);
    for later in [0, 5] {
        let titled = |title: &str, now: u64| sign(&base.with_settings(Settings { title: title.to_string(), ..Settings::default() }, now), &keys, NOW, &mut OsRng).unwrap();
        let (one, other) = (titled(&format!("one {later}"), NOW), titled(&format!("other {later}"), NOW + later));
        for store in [&a, &b] {
            let _ = std::fs::remove_file(file(&store.site(SITE).unwrap()));
        }
        accept(&a, &one, From::Peer, NOW).unwrap();
        accept(&b, &other, From::Peer, NOW).unwrap();
        // Each hears of the change of the other one.
        let answers = [accept(&a, &other, From::Peer, NOW), accept(&b, &one, From::Peer, NOW)];
        assert_eq!(answers.iter().filter(|answer| answer.is_ok()).count(), 1, "one of them gives way");
        let titles = [&a, &b].map(|store| held(&store.site(SITE).unwrap(), NOW).unwrap().unwrap().settings.title);
        assert_eq!(titles[0], titles[1]);
        if later > 0 {
            assert_eq!(titles[0], "other 5", "the later one");
        }
    }
}

#[test]
fn a_save_that_does_not_know_of_the_sign_out_for_everybody_does_not_undo_it() {
    let dir = TempDir::new("azproxy-access-moment");
    let (public, keys) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (proxy(&dir, "a", &public), proxy(&dir, "b", &public));
    let base = first(&users()).for_servers(vec![id_of(&a), id_of(&b)], NOW);
    let out = base.signed_out(NOW, &mut OsRng).unwrap();
    let save = base.with_settings(Settings { title: "later".to_string(), ..Settings::default() }, NOW + 5);
    assert!(save.replaces(&out), "the later one");
    let signed = |access: &Access| sign(access, &keys, NOW, &mut OsRng).unwrap();
    let limits = Limits::default();
    // Whichever comes first, and whoever brings it.
    accept(&a, &signed(&out), From::Owner(&limits), NOW + 5).unwrap();
    accept(&a, &signed(&save), From::Owner(&limits), NOW + 5).unwrap();
    accept(&b, &signed(&save), From::Peer, NOW + 5).unwrap();
    assert_eq!(accept(&b, &signed(&out), From::Peer, NOW + 5).unwrap_err().code, "access-older");
    for store in [&a, &b] {
        let site = store.site(SITE).unwrap();
        assert_eq!(held(&site, NOW).unwrap().unwrap().settings.title, "later");
        let visitors = crate::visitor::journal::load(&site).unwrap();
        assert!(visitors.is_out("s", "anna", NOW) && !visitors.is_out("s", "anna", NOW + 1), "who was signed in is out, who signs in now is not");
    }
}

#[test]
fn a_server_that_was_off_through_many_changes_does_not_undo_the_newest_one() {
    let dir = TempDir::new("azproxy-access-behind");
    let (public, keys) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (proxy(&dir, "a", &public), proxy(&dir, "b", &public));
    let signed = |access: &Access| sign(access, &keys, NOW, &mut OsRng).unwrap();
    let base = first(&users()).for_servers(vec![id_of(&a), id_of(&b)], NOW);
    accept(&a, &signed(&base), From::Peer, NOW).unwrap();
    // Many changes reach b while a is off. Then b is off, and the one change that a gets is the last one.
    let on_b = (0..5).fold(base.clone(), |held, _| held.with_settings(held.settings.clone(), NOW + 10));
    accept(&b, &signed(&on_b), From::Peer, NOW + 10).unwrap();
    let on_a = base.with_settings(Settings { title: "newest".to_string(), ..Settings::default() }, NOW + 100);
    accept(&a, &signed(&on_a), From::Peer, NOW + 100).unwrap();
    assert_eq!(accept(&a, &signed(&on_b), From::Peer, NOW + 100).unwrap_err().code, "access-older");
    accept(&b, &signed(&on_a), From::Peer, NOW + 100).unwrap();
    assert_eq!(held(&b.site(SITE).unwrap(), NOW).unwrap(), Some(on_a));
}

/// Somebody was taken out while a was off, and then b, which knows it, is off: a sign-out, a new key or a new server is made from the old
/// settings of a. None of them puts the old settings over the ones of b, and the sign-out counts on both.
#[test]
fn a_change_that_is_not_about_the_settings_never_brings_old_ones_back() {
    let dir = TempDir::new("azproxy-access-old");
    let (public, keys) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (proxy(&dir, "a", &public), proxy(&dir, "b", &public));
    let signed = |access: &Access| sign(access, &keys, NOW, &mut OsRng).unwrap();
    let base = first(&users()).for_servers(vec![id_of(&a), id_of(&b)], NOW);
    let on_b = base.with_settings(Settings { title: "without Bob".to_string(), ..Settings::default() }, NOW + 60);
    accept(&b, &signed(&on_b), From::Peer, NOW + 60).unwrap();
    let from_old = [base.rotated(NOW + 120, &mut OsRng).unwrap(), base.for_servers(vec![id_of(&a), id_of(&b), ForServer::alone(ID)], NOW + 120), base.signed_out(NOW + 120, &mut OsRng).unwrap()];
    for next in &from_old {
        assert!(next.replaces(&base) && !next.replaces(&on_b));
        assert_eq!(accept(&b, &signed(next), From::Peer, NOW + 120).unwrap_err().code, "access-older");
        assert_eq!(held(&b.site(SITE).unwrap(), NOW + 120).unwrap().as_ref(), Some(&on_b));
    }
    accept(&a, &signed(&from_old[2]), From::Peer, NOW + 120).unwrap();
    accept(&a, &signed(&on_b), From::Peer, NOW + 120).unwrap();
    for store in [&a, &b] {
        let site = store.site(SITE).unwrap();
        assert_eq!(held(&site, NOW + 120).unwrap().unwrap().settings.title, "without Bob");
        assert!(crate::visitor::journal::load(&site).unwrap().is_out("s", "anna", NOW + 119), "who was signed in is out");
    }
    // Long after it the file is read again: the time is not written down anew, or the servers would tell each other of it for ever.
    let (site, late) = (b.site(SITE).unwrap(), NOW + 200 + MAX_SESSION_HOURS * 3_600);
    std::fs::remove_file(crate::visitor::journal::file(&site)).unwrap();
    accept(&b, &signed(&from_old[2]), From::Peer, late).unwrap_err();
    assert_eq!(crate::visitor::journal::load(&site).unwrap(), Default::default());
}

#[test]
fn a_new_owner_key_does_not_lose_the_settings_and_an_old_one_signs_nothing_new() {
    let dir = TempDir::new("azproxy-access-owner");
    let (public, keys) = generate_control_key(&mut OsRng).unwrap();
    let (public_now, keys_now) = generate_control_key(&mut OsRng).unwrap();
    let store = proxy(&dir, "a", &public);
    let site = store.site(SITE).unwrap();
    let one = first(&users()).for_servers(vec![id_of(&store)], NOW);
    accept(&store, &sign(&one, &keys, NOW, &mut OsRng).unwrap(), From::Peer, NOW).unwrap();
    trust(&store, &public_text(&public_now), true).unwrap();
    assert_eq!(held(&site, NOW).unwrap(), Some(one.clone()), "what the server holds counts still");
    let next = one.with_settings(Settings::default(), NOW);
    assert_eq!(accept(&store, &sign(&next, &keys, NOW, &mut OsRng).unwrap(), From::Peer, NOW).unwrap_err().code, "access-signature");
    accept(&store, &sign(&next, &keys_now, NOW, &mut OsRng).unwrap(), From::Peer, NOW).unwrap();
    assert_eq!(held(&site, NOW).unwrap(), Some(next));
}

#[test]
fn a_server_that_trusts_nobody_takes_nothing() {
    let dir = TempDir::new("azproxy-access-none");
    let (_, keys) = generate_control_key(&mut OsRng).unwrap();
    let store = Store::new(dir.path().join("a"));
    commands::make_keys(&store, commands::Keys::Missing, &mut Vec::new()).unwrap();
    store.ensure_site(SITE).unwrap();
    let text = sign(&first(&users()), &keys, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &text, From::Peer, NOW).unwrap_err().code, "no-owner-control-key");
}

#[test]
fn keys_come_into_use_an_hour_later_and_go_when_their_last_session_has_ended() {
    let life = MAX_SESSION_HOURS * 3_600;
    let one = first(&users());
    assert_eq!(one.current(NOW), 0);
    let two = one.rotated(NOW, &mut OsRng).unwrap();
    assert_eq!((two.current(NOW + KEY_LEAD_SECONDS - 1), two.current(NOW + KEY_LEAD_SECONDS)), (0, 1));
    assert_eq!(two.rotated(NOW + 10, &mut OsRng).unwrap_err().code, "access-rotation");
    let used = NOW + KEY_LEAD_SECONDS;
    assert!(two.alive(0, used + life));
    let late = used + life + KEY_LEAD_SECONDS;
    assert!(!two.alive(0, late) && two.alive(1, late));
    let three = two.rotated(late, &mut OsRng).unwrap();
    assert_eq!((three.keys.len(), three.serial, &three.keys[0]), (2, NOW + 2, &two.keys[1]));
    assert_eq!(three.subject_key, one.subject_key);
    let mut full = one;
    for turn in 1..MAX_KEYS as u64 {
        full = full.rotated(NOW + turn * 2 * KEY_LEAD_SECONDS, &mut OsRng).unwrap();
    }
    let refusal = full.rotated(NOW + 100 * KEY_LEAD_SECONDS, &mut OsRng).unwrap_err();
    assert!(refusal.text.contains("still have sessions"), "{}", refusal.text);
    let out = full.signed_out(NOW + 5, &mut OsRng).unwrap();
    assert_eq!((out.keys.len(), out.signed_out), (1, NOW + 5));
    assert!(!full.keys.contains(&out.keys[0]));
}

#[test]
fn a_mode_without_a_path_closes_the_whole_site() {
    let read = |value: Value| Settings::from_json(&value, None).unwrap();
    for (mode, _) in MODES {
        let mut value = match mode {
            Mode::Users => users(),
            Mode::Idp => provider("idp"),
            Mode::Team => json!({"mode": "team", "team": [{"email": "a@b.de"}]}),
            Mode::Anonymous | Mode::Passkeys | Mode::Keys => json!({"mode": mode.word()}),
        };
        for require in [None, Some(json!([])), Some(json!(null)), Some(json!(["/*"]))] {
            value.as_object_mut().unwrap().remove("require");
            if let Some(require) = require {
                value["require"] = require;
            }
            let settings = read(value.clone());
            assert_eq!((settings.mode, &settings.require), (mode, &Require::Site), "{value}");
            assert_eq!(Settings::from_json(&settings.to_json(true), None).unwrap(), settings, "as it is signed");
        }
        value["require"] = json!("nothing");
        let settings = read(value);
        assert_eq!((&settings.require, settings.require.patterns().len()), (&Require::Nothing, 0));
        assert_eq!(Settings::from_json(&settings.to_json(true), None).unwrap(), settings);
    }
    assert_eq!(read(json!({"mode": "passkeys"})).to_json(false)["require"], json!(["/*"]), "access show says it");
    assert_eq!(Settings::default().to_json(false)["require"], json!([]));
}

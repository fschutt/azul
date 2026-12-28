//! The account index (limits, merges, pins, probes, the file as the only writer) and the grants
//! (refresh under the entry's lock, secrets that never show).

use std::sync::atomic::{AtomicUsize, Ordering};

use azul_storage::keyring::MemoryKeyring;

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn mia() -> Account {
    Account::new(ForgeKind::Github, "github.com", "Mia-K", SignIn::Pasted, NOW)
}

fn id(host: &str, login: &str) -> AccountId {
    AccountId::of(host, login)
}

#[test]
fn the_id_is_made_from_host_and_login_in_lower_case() {
    assert_eq!(id("GitHub.com", "Mia-K").as_str(), "github.com:mia-k");
    assert_eq!(id("github.com", "mia-k"), mia().id);
    assert_eq!(mia().id.grant_key(), "forge/github.com:mia-k/grant");
}

#[test]
fn a_second_sign_in_of_the_same_login_is_one_account_with_two_doors() {
    let mut index = Index::default();
    index.upsert(mia()).expect("added");
    let mut cli = Account::new(ForgeKind::Github, "github.com", "mia-k", SignIn::GhCli, NOW + 1);
    cli.display_name = Some(String::from("Mia K."));
    cli.orgs = vec![String::from("acme")];
    index.set_state(&mia().id, AccountState::NeedsAttention);
    index.upsert(cli).expect("merged");
    assert_eq!(index.accounts.len(), 1);
    let account = &index.accounts[0];
    assert_eq!(account.methods, vec![SignIn::Pasted, SignIn::GhCli]);
    assert!(account.has_grant());
    assert!(account.has_cli());
    assert_eq!(account.display_name.as_deref(), Some("Mia K."));
    assert!(account.in_org("ACME"));
    assert_eq!(account.state, AccountState::Ok, "a new sign-in clears the attention mark");
    // The original added time stays.
    assert_eq!(account.added_at, NOW);
}

#[test]
fn a_profile_the_new_sign_in_does_not_know_is_kept() {
    let mut index = Index::default();
    let mut first = mia();
    first.display_name = Some(String::from("Mia K."));
    first.orgs = vec![String::from("acme")];
    first.scopes = vec![String::from("repo")];
    index.upsert(first).expect("added");
    index.upsert(mia()).expect("merged");
    let account = &index.accounts[0];
    assert_eq!(account.display_name.as_deref(), Some("Mia K."));
    assert_eq!(account.orgs, vec![String::from("acme")]);
    assert_eq!(account.scopes, vec![String::from("repo")]);
}

#[test]
fn bad_input_and_too_many_accounts_are_refused_with_a_sentence() {
    let mut index = Index::default();
    let mut bad_host = mia();
    bad_host.host = String::from("not a host");
    assert!(matches!(index.upsert(bad_host), Err(ForgeError::Limit(_))));
    let mut no_login = mia();
    no_login.login = String::new();
    assert!(matches!(index.upsert(no_login), Err(ForgeError::Limit(_))));
    let mut long = mia();
    long.login = "x".repeat(MAX_LOGIN_LEN + 1);
    assert!(matches!(index.upsert(long), Err(ForgeError::Limit(_))));
    assert!(index.accounts.is_empty());
    for n in 0..MAX_ACCOUNTS {
        let a = Account::new(ForgeKind::Gitlab, "gitlab.com", &format!("user{n}"), SignIn::Pasted, NOW);
        index.upsert(a).expect("room");
    }
    let one_more = Account::new(ForgeKind::Gitlab, "gitlab.com", "one-more", SignIn::Pasted, NOW);
    match index.upsert(one_more) {
        Err(ForgeError::Limit(text)) => assert!(text.contains("64"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(index.accounts.len(), MAX_ACCOUNTS);
    // An existing account can still be merged at the cap.
    let again = Account::new(ForgeKind::Gitlab, "gitlab.com", "user3", SignIn::GlabCli, NOW);
    assert!(index.upsert(again).is_ok());
}

#[test]
fn removing_an_account_removes_what_names_it() {
    let mut index = Index::default();
    index.upsert(mia()).expect("added");
    let other = Account::new(ForgeKind::Github, "github.com", "work-bot", SignIn::Pasted, NOW);
    index.upsert(other.clone()).expect("added");
    index.add_pin("github.com/acme/*", &other.id).expect("pin");
    index.add_pin("github.com/mia-k/*", &mia().id).expect("pin");
    index.record_probe("github.com", "acme/api", &other.id, NOW);
    index.set_host_default("github.com", &other.id).expect("default");
    assert!(index.remove(&other.id));
    assert!(!index.remove(&other.id));
    assert_eq!(index.accounts.len(), 1);
    assert_eq!(index.pins.len(), 1);
    assert!(index.probes.is_empty());
    assert!(index.host_defaults.is_empty());
}

#[test]
fn pins_replace_by_pattern_and_are_bounded() {
    let mut index = Index::default();
    index.upsert(mia()).expect("added");
    let bot = Account::new(ForgeKind::Github, "github.com", "bot", SignIn::Pasted, NOW);
    index.upsert(bot.clone()).expect("added");
    index.add_pin("github.com/acme/*", &mia().id).expect("pin");
    index.add_pin("github.com/acme/*", &bot.id).expect("replaced");
    assert_eq!(index.pins.len(), 1);
    assert_eq!(index.pins[0].account, bot.id);
    assert!(index.add_pin("", &bot.id).is_err());
    assert!(index.add_pin(&"a".repeat(MAX_PATTERN_LEN + 1), &bot.id).is_err());
    assert!(index.add_pin("github.com/x/*", &id("github.com", "nobody")).is_err());
    for n in 1..MAX_PINS {
        index.add_pin(&format!("github.com/o{n}/*"), &bot.id).expect("room");
    }
    assert_eq!(index.pins.len(), MAX_PINS);
    assert!(matches!(index.add_pin("github.com/last/*", &bot.id), Err(ForgeError::Limit(_))));
    assert!(index.remove_pin("github.com/acme/*"));
    assert!(!index.remove_pin("github.com/acme/*"));
}

#[test]
fn probes_are_one_per_repository_and_the_oldest_goes_first() {
    let mut index = Index::default();
    index.upsert(mia()).expect("added");
    let a = mia().id;
    assert!(!index.record_probe("GitHub.com", "Acme/API", &a, 10));
    assert!(!index.record_probe("github.com", "acme/api", &a, 20));
    assert_eq!(index.probes.len(), 1);
    assert_eq!(index.probes[0].at, 20);
    assert_eq!(index.probe_of("github.com", "ACME/api").map(|x| x.id.clone()), Some(a.clone()));
    assert!(index.forget_probe("github.com", "acme/api"));
    assert!(index.probe_of("github.com", "acme/api").is_none());
    // The cap drops the oldest, as cache, and says so.
    for n in 0..MAX_PROBES {
        index.record_probe("github.com", &format!("o/r{n}"), &a, 1000 + i64::try_from(n).unwrap_or(0));
    }
    assert_eq!(index.probes.len(), MAX_PROBES);
    assert!(index.record_probe("github.com", "o/new", &a, 5000));
    assert_eq!(index.probes.len(), MAX_PROBES);
    assert!(index.probe_of("github.com", "o/r0").is_none(), "the oldest went");
    assert!(index.probe_of("github.com", "o/r1").is_some());
    assert!(index.probe_of("github.com", "o/new").is_some());
}

#[test]
fn the_default_of_a_host_is_the_explicit_one_or_the_only_one() {
    let mut index = Index::default();
    assert!(index.default_for("github.com").is_none());
    index.upsert(mia()).expect("added");
    assert_eq!(index.default_for("github.com").map(|a| a.login.as_str()), Some("Mia-K"));
    let bot = Account::new(ForgeKind::Github, "github.com", "bot", SignIn::Pasted, NOW);
    index.upsert(bot.clone()).expect("added");
    assert!(index.default_for("github.com").is_none(), "two accounts: no guess");
    index.set_host_default("github.com", &bot.id).expect("explicit");
    assert_eq!(index.default_for("github.com").map(|a| a.login.as_str()), Some("bot"));
    // A default must be on its own host.
    let lab = Account::new(ForgeKind::Gitlab, "gitlab.com", "mia", SignIn::Pasted, NOW);
    index.upsert(lab.clone()).expect("added");
    assert!(index.set_host_default("github.com", &lab.id).is_err());
    assert!(index.set_host_default("github.com", &id("github.com", "ghost")).is_err());
}

#[test]
fn unknown_fields_survive_a_round_trip() {
    let json = r#"{"version":1,"accounts":[{"id":"github.com:mia-k","forge":"github","host":"github.com","login":"mia-k","future":{"x":1}}],"later":[1,2]}"#;
    let index: Index = serde_json::from_str(json).expect("parses");
    assert_eq!(index.rest.get("later"), Some(&serde_json::json!([1, 2])));
    assert_eq!(index.accounts[0].rest.get("future"), Some(&serde_json::json!({"x": 1})));
    let back = serde_json::to_string(&index).expect("writes");
    assert!(back.contains("\"later\":[1,2]"), "{back}");
    assert!(back.contains("\"future\":{\"x\":1}"), "{back}");
}

#[test]
fn the_file_is_made_on_the_first_edit_and_edits_see_each_other() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("forge").join("accounts.json");
    let first = IndexFile::at(&path);
    assert_eq!(first.read().expect("absent is empty"), Index::default());
    first.edit(|i| i.upsert(mia())).expect("written");
    assert!(path.is_file());
    // Another window's handle reads what the first wrote and adds to it.
    let second = IndexFile::at(&path);
    let bot = Account::new(ForgeKind::Gitlab, "gitlab.com", "mia", SignIn::Pasted, NOW);
    let index = second.edit(|i| i.upsert(bot)).expect("written");
    assert_eq!(index.accounts.len(), 2);
    assert_eq!(first.read().expect("read").accounts.len(), 2);
}

#[cfg(unix)]
#[test]
fn the_file_is_readable_by_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("forge").join("accounts.json");
    IndexFile::at(&path).edit(|i| i.upsert(mia())).expect("written");
    let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn a_change_that_fails_or_changes_nothing_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("accounts.json");
    let file = IndexFile::at(&path);
    file.edit(|i| i.upsert(mia())).expect("written");
    let before = std::fs::read(&path).expect("read");
    let failed = file.edit(|i| {
        i.upsert(Account::new(ForgeKind::Github, "bad host", "x", SignIn::Pasted, NOW))
    });
    assert!(failed.is_err());
    file.edit(|_| Ok(())).expect("no change");
    assert_eq!(std::fs::read(&path).expect("read"), before);
}

#[test]
fn a_file_that_is_not_ours_or_is_newer_is_left_as_it_is() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("accounts.json");
    for text in ["not json at all", r#"{"version":99,"accounts":[]}"#] {
        std::fs::write(&path, text).expect("write");
        let file = IndexFile::at(&path);
        assert!(matches!(file.read(), Err(ForgeError::Store(_))), "{text}");
        assert!(matches!(file.edit(|i| i.upsert(mia())), Err(ForgeError::Store(_))), "{text}");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), text, "left as it is");
    }
}

fn store() -> (GrantStore, Arc<MemoryKeyring>) {
    let keyring = Arc::new(MemoryKeyring::new());
    (GrantStore::new(keyring.clone()), keyring)
}

/// A refresher that counts its calls and hands out a fixed new grant (or refuses).
struct Counting {
    calls: AtomicUsize,
    fail: bool,
}

impl Refresher for Counting {
    fn refresh(&self, _old: &Grant) -> Result<Grant, ForgeError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(ForgeError::Unauthorized);
        }
        Ok(Grant {
            kind: GrantKind::Oauth,
            access: Secret::new("new-access"),
            refresh: Some(Secret::new("new-refresh")),
            expires_at: Some(NOW + 8 * 3_600_000),
        })
    }
}

fn oauth(expires_at: Option<i64>, refresh: bool) -> Grant {
    Grant {
        kind: GrantKind::Oauth,
        access: Secret::new("old-access"),
        refresh: refresh.then(|| Secret::new("old-refresh")),
        expires_at,
    }
}

#[test]
fn a_grant_round_trips_through_the_keyring_and_never_prints() {
    let (grants, keyring) = store();
    let who = mia().id;
    assert_eq!(grants.load(&who).expect("empty"), None);
    assert!(!grants.exists(&who).expect("exists"));
    let grant = oauth(Some(NOW), true);
    grants.save(&who, &grant).expect("saved");
    assert_eq!(grants.load(&who).expect("loaded"), Some(grant.clone()));
    assert!(grants.exists(&who).expect("exists"));
    assert_eq!(keyring.names(), vec![who.grant_key()]);
    let shown = format!("{grant:?} {grants:?}");
    assert!(!shown.contains("old-access") && !shown.contains("old-refresh"), "{shown}");
    grants.delete(&who).expect("deleted");
    grants.delete(&who).expect("deleting again is no error");
    assert!(!grants.exists(&who).expect("exists"));
}

#[test]
fn a_stored_text_that_is_not_a_grant_is_refused_without_repeating_it() {
    let (grants, keyring) = store();
    let who = mia().id;
    keyring.set(&who.grant_key(), "ghp_SECRETSECRETSECRET").expect("stored");
    let error = grants.load(&who).expect_err("not a grant");
    assert_eq!(error.code(), "keyring");
    assert!(!error.to_string().contains("SECRET"), "{error}");
    let error = grants.access_token(&who, NOW, None).expect_err("not a grant");
    assert!(!error.to_string().contains("SECRET"), "{error}");
}

#[test]
fn a_token_far_from_its_end_is_returned_without_a_refresh() {
    let (grants, _) = store();
    let who = mia().id;
    grants.save(&who, &oauth(Some(NOW + 3_600_000), true)).expect("saved");
    let refresher = Counting { calls: AtomicUsize::new(0), fail: false };
    let token = grants.access_token(&who, NOW, Some(&refresher)).expect("token");
    assert_eq!(token, Secret::new("old-access"));
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 0);
    // A pasted token has no expiry and is returned as it is.
    grants.save(&who, &Grant::pasted(Secret::new("pasted"))).expect("saved");
    assert_eq!(grants.access_token(&who, NOW, None).expect("token"), Secret::new("pasted"));
}

#[test]
fn a_token_near_its_end_is_renewed_once_and_written_back() {
    let (grants, _) = store();
    let who = mia().id;
    // 60 s left: inside the 120 s margin.
    grants.save(&who, &oauth(Some(NOW + 60_000), true)).expect("saved");
    let refresher = Counting { calls: AtomicUsize::new(0), fail: false };
    let first = grants.access_token(&who, NOW, Some(&refresher)).expect("token");
    let second = grants.access_token(&who, NOW, Some(&refresher)).expect("token");
    assert_eq!(first, Secret::new("new-access"));
    assert_eq!(second, Secret::new("new-access"));
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 1, "the second caller saw the new token");
    let stored = grants.load(&who).expect("loaded").expect("there");
    assert_eq!(stored.refresh, Some(Secret::new("new-refresh")));
}

#[test]
fn a_token_that_cannot_be_renewed_is_used_until_it_runs_out() {
    let (grants, _) = store();
    let who = mia().id;
    // Near its end, no refresh token: still good for 60 s.
    grants.save(&who, &oauth(Some(NOW + 60_000), false)).expect("saved");
    let refresher = Counting { calls: AtomicUsize::new(0), fail: false };
    assert_eq!(grants.access_token(&who, NOW, Some(&refresher)).expect("token"), Secret::new("old-access"));
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 0);
    // Past its end: the user must sign in again.
    assert_eq!(grants.access_token(&who, NOW + 120_000, Some(&refresher)), Err(ForgeError::Unauthorized));
    grants.save(&who, &oauth(Some(NOW - 1), true)).expect("saved");
    // No refresher at all behaves the same.
    assert_eq!(grants.access_token(&who, NOW, None), Err(ForgeError::Unauthorized));
}

#[test]
fn a_rejected_refresh_token_is_unauthorized_and_leaves_the_grant_alone() {
    let (grants, _) = store();
    let who = mia().id;
    grants.save(&who, &oauth(Some(NOW + 60_000), true)).expect("saved");
    let refresher = Counting { calls: AtomicUsize::new(0), fail: true };
    assert_eq!(grants.access_token(&who, NOW, Some(&refresher)), Err(ForgeError::Unauthorized));
    let stored = grants.load(&who).expect("loaded").expect("there");
    assert_eq!(stored.access, Secret::new("old-access"));
}

#[test]
fn no_stored_token_says_so_and_lets_the_next_door_try() {
    let (grants, _) = store();
    let error = grants.access_token(&mia().id, NOW, None).expect_err("nothing stored");
    assert_eq!(error.code(), "keyring");
    assert!(error.next_door_may_help());
}

#[test]
fn the_refresh_margin_is_two_minutes() {
    let grant = oauth(Some(NOW + 120_000), true);
    assert!(grant.needs_refresh(NOW));
    assert!(!grant.needs_refresh(NOW - 1));
    assert!(!grant.is_expired(NOW));
    assert!(!oauth(None, false).needs_refresh(i64::MAX));
}

#[test]
fn the_index_lives_beside_the_shared_config() {
    use std::path::Path;
    assert_eq!(
        index_path(None, Some(Path::new("/home/ann"))),
        Some(PathBuf::from("/home/ann/.azlin/forge/accounts.json"))
    );
    assert_eq!(
        index_path(Some("/tmp/test/config.json"), Some(Path::new("/home/ann"))),
        Some(PathBuf::from("/tmp/test/forge/accounts.json"))
    );
    assert_eq!(index_path(Some("off"), Some(Path::new("/home/ann"))), None);
    assert_eq!(index_path(Some(""), Some(Path::new("/home/ann"))), None);
    assert_eq!(index_path(None, None), None);
}

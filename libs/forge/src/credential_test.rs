//! git's credential protocol: reading requests, answering `get`, ignoring `store`, marking on
//! `erase`, and every reason to stay silent.

use std::sync::Arc;

use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::accounts::{Grant, GrantKind};
use crate::error::ForgeError;

const NOW: i64 = 1_800_000_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    index: IndexFile,
    grants: GrantStore,
}

fn fixture(accounts: Vec<(Account, Option<Grant>)>) -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let index = IndexFile::at(dir.path().join("forge").join("accounts.json"));
    let grants = GrantStore::new(Arc::new(MemoryKeyring::new()));
    for (account, grant) in accounts {
        let id = account.id.clone();
        index.edit(|i| i.upsert(account)).expect("added");
        if let Some(grant) = grant {
            grants.save(&id, &grant).expect("saved");
        }
    }
    Fixture {
        _dir: dir,
        index,
        grants,
    }
}

fn account(forge: ForgeKind, host: &str, login: &str, method: SignIn) -> Account {
    Account::new(forge, host, login, method, NOW)
}

fn https(host: &str, path: Option<&str>, username: Option<&str>) -> Request {
    Request {
        protocol: Some(String::from("https")),
        host: Some(host.to_string()),
        path: path.map(str::to_string),
        username: username.map(str::to_string),
    }
}

impl Fixture {
    fn helper(&self) -> Helper<'_> {
        Helper {
            index: &self.index,
            grants: &self.grants,
            refresher: None,
        }
    }
}

#[test]
fn a_request_is_read_up_to_the_blank_line_and_drops_the_password() {
    let input = "protocol=https\nhost=github.com\npath=acme/api.git\nusername=mia\npassword=ghp_SECRET\nwwwauth[]=Basic\n\nignored=1\n";
    let request = parse_request(input).expect("parses");
    assert_eq!(request, https("github.com", Some("acme/api.git"), Some("mia")));
    assert!(!format!("{request:?}").contains("SECRET"));
    // CRLF, and no trailing blank line.
    let crlf = parse_request("protocol=https\r\nhost=github.com\r\n").expect("parses");
    assert_eq!(crlf.host.as_deref(), Some("github.com"));
    assert_eq!(parse_request("").expect("empty"), Request::default());
}

#[test]
fn a_request_past_the_caps_or_malformed_is_refused() {
    assert_eq!(parse_request("protocol"), Err(RequestError::Malformed));
    assert_eq!(parse_request("host=a\0b\n"), Err(RequestError::Malformed));
    let many = "k=v\n".repeat(MAX_LINES + 1);
    assert_eq!(parse_request(&many), Err(RequestError::TooLarge));
    let big = format!("path={}\n", "a".repeat(MAX_BYTES));
    assert_eq!(parse_request(&big), Err(RequestError::TooLarge));
    assert!(parse_request(&"k=v\n".repeat(MAX_LINES)).is_ok());
}

#[test]
fn the_action_is_read_from_the_first_argument() {
    assert_eq!(Action::from_arg("get"), Some(Action::Get));
    assert_eq!(Action::from_arg("store"), Some(Action::Store));
    assert_eq!(Action::from_arg("erase"), Some(Action::Erase));
    assert_eq!(Action::from_arg("capability"), None);
    assert_eq!(Action::from_arg(""), None);
}

#[test]
fn get_answers_with_the_token_of_the_only_account() {
    let f = fixture(vec![(
        account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted),
        Some(Grant::pasted(Secret::new("tok-1"))),
    )]);
    let reply = f.helper().get(&https("github.com", Some("acme/api.git"), None), NOW);
    assert_eq!(reply.render(), "username=mia-k\npassword=tok-1\n\n");
}

#[test]
fn get_adds_the_expiry_in_seconds_and_names_the_gitlab_oauth_user() {
    let grant = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new("oauth-tok"),
        refresh: None,
        expires_at: Some(NOW + 3_600_000),
    };
    let f = fixture(vec![(
        account(ForgeKind::Gitlab, "gitlab.com", "mia", SignIn::Pkce),
        Some(grant),
    )]);
    let reply = f.helper().get(&https("gitlab.com", Some("g/p"), None), NOW);
    assert_eq!(
        reply.render(),
        format!("username=oauth2\npassword=oauth-tok\npassword_expiry_utc={}\n\n", (NOW + 3_600_000) / 1000)
    );
}

#[test]
fn a_username_in_the_request_picks_the_account() {
    let f = fixture(vec![
        (account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted), Some(Grant::pasted(Secret::new("tok-k")))),
        (account(ForgeKind::Github, "github.com", "mia-work", SignIn::Pasted), Some(Grant::pasted(Secret::new("tok-w")))),
    ]);
    let reply = f.helper().get(&https("github.com", Some("x/y"), Some("Mia-Work")), NOW);
    assert_eq!(reply.render(), "username=mia-work\npassword=tok-w\n\n");
    // A name that is no account falls back to the mapping, which is ambiguous here.
    let reply = f.helper().get(&https("github.com", Some("x/y"), Some("stranger")), NOW);
    assert!(matches!(reply, Reply::Silent(Silence::Ambiguous(_))));
}

#[test]
fn two_accounts_and_nothing_to_decide_is_silence_that_names_them() {
    let f = fixture(vec![
        (account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted), Some(Grant::pasted(Secret::new("tok-k")))),
        (account(ForgeKind::Github, "github.com", "mia-work", SignIn::Pasted), Some(Grant::pasted(Secret::new("tok-w")))),
    ]);
    let reply = f.helper().get(&https("github.com", None, None), NOW);
    assert_eq!(reply.render(), "", "nothing on stdout");
    match reply {
        Reply::Silent(silence) => {
            let sentence = silence.sentence();
            assert!(sentence.contains("mia-k") && sentence.contains("mia-work"), "{sentence}");
            assert!(sentence.contains("useHttpPath"), "{sentence}");
            assert!(!sentence.contains("tok-"), "{sentence}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_reasons_to_stay_silent() {
    let f = fixture(vec![(
        account(ForgeKind::Github, "github.com", "mia-k", SignIn::GhCli),
        None,
    )]);
    // Another host.
    assert_eq!(f.helper().get(&https("gitlab.com", None, None), NOW), Reply::Silent(Silence::NoAccount));
    // Not https.
    let mut ssh = https("github.com", None, None);
    ssh.protocol = Some(String::from("http"));
    assert_eq!(f.helper().get(&ssh, NOW), Reply::Silent(Silence::NotHttps));
    let mut none = https("github.com", None, None);
    none.host = None;
    assert_eq!(f.helper().get(&none, NOW), Reply::Silent(Silence::NotHttps));
    // An account that signs in through gh has no token here.
    assert_eq!(
        f.helper().get(&https("github.com", None, None), NOW),
        Reply::Silent(Silence::CliOnly(String::from("mia-k")))
    );
}

#[test]
fn an_unreadable_index_is_silence_not_a_crash() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("accounts.json");
    std::fs::write(&path, "not json").expect("write");
    let index = IndexFile::at(&path);
    let grants = GrantStore::new(Arc::new(MemoryKeyring::new()));
    let helper = Helper { index: &index, grants: &grants, refresher: None };
    assert_eq!(
        helper.get(&https("github.com", None, None), NOW),
        Reply::Silent(Silence::IndexUnreadable)
    );
    helper.erase(&https("github.com", None, None));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "not json");
}

#[test]
fn a_token_that_ran_out_marks_the_account_and_stays_silent() {
    let expired = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new("old"),
        refresh: None,
        expires_at: Some(NOW - 1),
    };
    let f = fixture(vec![(
        account(ForgeKind::Github, "github.com", "mia-k", SignIn::DeviceFlow),
        Some(expired),
    )]);
    let reply = f.helper().get(&https("github.com", None, None), NOW);
    assert_eq!(reply, Reply::Silent(Silence::NeedsAttention(String::from("mia-k"))));
    let state = f.index.read().expect("read").accounts[0].state;
    assert_eq!(state, AccountState::NeedsAttention);
}

#[test]
fn a_missing_grant_in_the_keyring_is_silence() {
    // The index says the account has a token; the keyring has none.
    let f = fixture(vec![(
        account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted),
        None,
    )]);
    assert_eq!(
        f.helper().get(&https("github.com", None, None), NOW),
        Reply::Silent(Silence::KeyringClosed)
    );
}

#[test]
fn erase_marks_the_account_and_keeps_the_token() {
    let f = fixture(vec![(
        account(ForgeKind::Github, "github.com", "mia-k", SignIn::Pasted),
        Some(Grant::pasted(Secret::new("tok-1"))),
    )]);
    f.helper().erase(&https("github.com", Some("acme/api"), None));
    let index = f.index.read().expect("read");
    assert_eq!(index.accounts[0].state, AccountState::NeedsAttention);
    let id = index.accounts[0].id.clone();
    assert!(f.grants.exists(&id).expect("exists"), "the token is not deleted");
    // An erase for a host with no account changes nothing.
    f.helper().erase(&https("gitlab.com", None, None));
}

#[test]
fn a_rejected_refresh_marks_the_account() {
    struct Refuses;
    impl Refresher for Refuses {
        fn refresh(&self, _old: &Grant) -> Result<Grant, ForgeError> {
            Err(ForgeError::Unauthorized)
        }
    }
    let near_end = Grant {
        kind: GrantKind::Oauth,
        access: Secret::new("old"),
        refresh: Some(Secret::new("r")),
        expires_at: Some(NOW + 30_000),
    };
    let f = fixture(vec![(
        account(ForgeKind::Github, "github.com", "mia-k", SignIn::DeviceFlow),
        Some(near_end),
    )]);
    let helper = Helper { index: &f.index, grants: &f.grants, refresher: Some(&Refuses) };
    assert_eq!(
        helper.get(&https("github.com", None, None), NOW),
        Reply::Silent(Silence::NeedsAttention(String::from("mia-k")))
    );
}

#[test]
fn the_sentences_hold_no_secret_and_silence_prints_nothing() {
    for silence in [
        Silence::NotAsked,
        Silence::NotHttps,
        Silence::NoAccount,
        Silence::Ambiguous(vec![String::from("a"), String::from("b")]),
        Silence::CliOnly(String::from("a")),
        Silence::NeedsAttention(String::from("a")),
        Silence::KeyringClosed,
        Silence::IndexUnreadable,
        Silence::BadRequest,
    ] {
        let sentence = silence.sentence();
        assert!(sentence.starts_with("azlin: "), "{sentence}");
        assert!(!sentence.contains('\n'), "{sentence}");
        assert_eq!(Reply::Silent(silence).render(), "");
    }
}

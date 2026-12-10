use azul_forge::{
    accounts::{Account, SignIn},
    model::ForgeKind,
};

use super::*;
use crate::l10n::in_english;

const NOW: i64 = 1_800_000_000_000;

fn id(host: &str, login: &str) -> AccountId {
    AccountId::of(host, login)
}

fn index() -> Index {
    let mut work = Account::new(
        ForgeKind::Github,
        "github.com",
        "acme-dev",
        SignIn::GhCli,
        NOW,
    );
    work.orgs = vec![
        String::from("acme"),
        String::from("platform-team"),
        String::from("acme-labs"),
    ];
    let mut mine = Account::new(
        ForgeKind::Github,
        "github.com",
        "fschutt",
        SignIn::Pasted,
        NOW,
    );
    mine.orgs = vec![String::from("acme-labs")];
    let mut gl = Account::new(ForgeKind::Gitlab, "gitlab.com", "felix", SignIn::Pkce, NOW);
    gl.orgs = vec![String::from("payments")];
    let corp = Account::new(
        ForgeKind::Gitlab,
        "git.corp.example",
        "felix.s",
        SignIn::Pasted,
        NOW,
    );
    let mut index = Index::default();
    for account in [work, mine, gl, corp] {
        index.upsert(account).expect("room");
    }
    index
}

fn repo(host: &str, path: &str) -> RepoRow {
    RepoRow {
        host: host.to_string(),
        path: path.to_string(),
    }
}

fn view(extra: usize) -> MappingView {
    let mut repos = vec![
        repo("github.com", "acme/payments-api"),
        repo("github.com", "fschutt/dotfiles"),
        repo("github.com", "acme-labs/experiments"),
        repo("git.corp.example", "sre/runbooks"),
        repo("gitlab.com", "payments/gateway"),
        repo("bitbucket.org", "team/app"),
    ];
    repos.extend((0..extra).map(|n| repo("github.com", &format!("acme/service-{n}"))));
    MappingView {
        index: index(),
        repos,
        show_all: false,
    }
}

fn line<'a>(rows: &'a [Line], path: &str) -> &'a Line {
    rows.iter()
        .find(|l| l.repo.path == path)
        .expect("a row for the repository")
}

#[test]
fn a_repository_names_its_namespace_and_the_rule_that_covers_the_owner() {
    let r = repo("github.com", "acme-labs/experiments");
    assert_eq!(r.namespace(), "acme-labs");
    assert_eq!(r.owner_rule(), "github.com/acme-labs/*");
    let nested = repo("gitlab.com", "group/sub/deeper/app");
    assert_eq!(nested.namespace(), "group/sub/deeper");
    assert_eq!(nested.owner_rule(), "gitlab.com/group/sub/deeper/*");
    assert_eq!(repo("h", "alone").namespace(), "");
}

#[test]
fn every_row_gets_the_account_and_the_reason_the_helper_would_give() {
    let rows = lines(&view(0));
    assert_eq!(rows.len(), 6);
    let api = line(&rows, "acme/payments-api");
    assert_eq!(
        (api.account.clone(), api.decided.clone()),
        (Some(id("github.com", "acme-dev")), Decided::Organisation)
    );
    let dots = line(&rows, "fschutt/dotfiles");
    assert_eq!(
        (dots.account.clone(), dots.decided.clone()),
        (Some(id("github.com", "fschutt")), Decided::Personal)
    );
    let corp = line(&rows, "sre/runbooks");
    assert_eq!(
        (corp.account.clone(), corp.decided.clone()),
        (
            Some(id("git.corp.example", "felix.s")),
            Decided::OnlyAccount
        )
    );
    let gl = line(&rows, "payments/gateway");
    assert_eq!(gl.decided, Decided::Organisation);
    let exp = line(&rows, "acme-labs/experiments");
    assert_eq!(exp.account, None);
    match &exp.decided {
        Decided::Choose(ids) => assert_eq!(ids.len(), 2, "both accounts of acme-labs can see it"),
        other => panic!("{other:?}"),
    }
    let none = line(&rows, "team/app");
    assert_eq!(
        (none.account.clone(), none.decided.clone()),
        (None, Decided::NoAccount)
    );
}

#[test]
fn the_rows_that_need_the_person_come_first_and_the_others_keep_their_order() {
    let rows = lines(&view(3));
    let first_two: Vec<&str> = rows.iter().take(2).map(|l| l.repo.path.as_str()).collect();
    assert_eq!(first_two, vec!["acme-labs/experiments", "team/app"]);
    assert!(rows.iter().take(2).all(Line::needs_action));
    assert!(rows.iter().skip(2).all(|l| !l.needs_action()));
    let rest: Vec<&str> = rows.iter().skip(2).map(|l| l.repo.path.as_str()).collect();
    assert_eq!(rest[0], "acme/payments-api", "the given order");
    assert_eq!(rest.last().copied(), Some("acme/service-2"));
}

#[test]
fn the_summary_counts_each_way_a_row_was_decided() {
    let mut v = view(30);
    v.index
        .add_pin("github.com/acme/service-*", &id("github.com", "fschutt"))
        .expect("pin");
    let sum = summary(&lines(&v));
    assert_eq!(sum.total, 36);
    assert_eq!(sum.need_choice, 1);
    assert_eq!(sum.no_account, 1);
    assert_eq!(sum.pinned, 30, "the rule covers the thirty services");
    assert_eq!(sum.matched, 4);
    assert_eq!(
        sum.matched + sum.pinned + sum.need_choice + sum.no_account,
        sum.total
    );
}

#[test]
fn only_the_first_rows_show_until_the_person_asks_for_all() {
    let mut v = view(34);
    let (rows, hidden) = v.shown();
    assert_eq!((rows.len(), hidden), (SHOWN_AT_FIRST, 40 - SHOWN_AT_FIRST));
    assert!(
        rows.iter().take(2).all(Line::needs_action),
        "a row that needs a choice is never hidden"
    );
    v.show_all = true;
    let (rows, hidden) = v.shown();
    assert_eq!((rows.len(), hidden), (40, 0));
    let small = view(0);
    assert_eq!(small.shown().1, 0, "a short list has nothing to expand");
}

#[test]
fn a_choice_becomes_a_rule_for_the_owner_and_settles_every_repository_of_it() {
    let mut v = view(0);
    v.repos.push(repo("github.com", "acme-labs/other"));
    assert_eq!(summary(&lines(&v)).need_choice, 2);
    let exp = repo("github.com", "acme-labs/experiments");
    v.pin(&exp.owner_rule(), &id("github.com", "fschutt"))
        .expect("rule");
    let rows = lines(&v);
    assert_eq!(summary(&rows).need_choice, 0, "one choice settled both");
    for path in ["acme-labs/experiments", "acme-labs/other"] {
        let l = line(&rows, path);
        assert_eq!(l.account, Some(id("github.com", "fschutt")));
        assert_eq!(
            l.decided,
            Decided::Pin(String::from("github.com/acme-labs/*"))
        );
    }
    assert_eq!(v.index.pins.len(), 1, "a rule, not a row per repository");
}

#[test]
fn taking_a_rule_back_returns_the_row_to_its_choice() {
    let mut v = view(0);
    v.pin("github.com/acme-labs/*", &id("github.com", "fschutt"))
        .expect("rule");
    assert!(v.unpin("github.com/acme-labs/*"));
    assert!(!v.unpin("github.com/acme-labs/*"), "already gone");
    assert_eq!(summary(&lines(&v)).need_choice, 1);
}

#[test]
fn a_rule_for_an_account_that_does_not_exist_is_refused() {
    let mut v = view(0);
    assert!(v
        .pin("github.com/x/*", &id("github.com", "nobody"))
        .is_err());
    assert!(v.index.pins.is_empty());
}

#[test]
fn the_login_of_an_account_is_shown_and_an_unknown_id_shows_itself() {
    let v = view(0);
    assert_eq!(v.login(&id("github.com", "acme-dev")), "acme-dev");
    assert_eq!(v.login(&id("github.com", "gone")), "github.com:gone");
}

#[test]
fn each_way_of_deciding_has_its_own_words() {
    let _words = in_english();
    let all = [
        Decided::Pin(String::from("p")),
        Decided::Probe,
        Decided::Organisation,
        Decided::Personal,
        Decided::HostDefault,
        Decided::OnlyAccount,
        Decided::Choose(vec![id("h", "a"), id("h", "b")]),
        Decided::NoAccount,
    ];
    let mut texts: Vec<String> = all.iter().map(decided_text).collect();
    assert_eq!(texts[2], "organisation");
    assert_eq!(texts[3], "own repository");
    assert_eq!(texts[6], "2 accounts can see it");
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), all.len());
}

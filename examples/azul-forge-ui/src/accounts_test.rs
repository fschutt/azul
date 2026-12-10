use azul_forge::accounts::{AccountId, Index};

use super::*;
use crate::l10n::in_english;

const NOW: i64 = 1_800_000_000_000;

fn account(forge: ForgeKind, host: &str, login: &str, methods: &[SignIn]) -> Account {
    let mut a = Account::new(forge, host, login, methods[0], NOW);
    a.methods = methods.to_vec();
    a
}

#[test]
fn the_strongest_sign_in_names_the_account() {
    let a = |m: &[SignIn]| how_of(&account(ForgeKind::Github, "github.com", "x", m));
    assert_eq!(a(&[SignIn::GhCli]), How::GhCli);
    assert_eq!(a(&[SignIn::GlabCli]), How::GlabCli);
    assert_eq!(a(&[SignIn::GhCli, SignIn::Pasted]), How::Token);
    assert_eq!(a(&[SignIn::Pasted, SignIn::DeviceFlow]), How::DeviceCode);
    assert_eq!(a(&[SignIn::Pasted, SignIn::Pkce, SignIn::DeviceFlow]), How::Browser);
}

#[test]
fn a_working_account_says_works() {
    let a = account(ForgeKind::Github, "github.com", "acme-dev", &[SignIn::GhCli]);
    assert_eq!(health_of(&a, NOW, true), Health::Works);
    let token = account(ForgeKind::Github, "github.com", "fschutt", &[SignIn::Pasted]);
    assert_eq!(health_of(&token, NOW, true), Health::Works, "a token with no end date");
}

#[test]
fn a_token_that_runs_out_soon_says_when_and_one_that_ran_out_says_so() {
    let mut a = account(ForgeKind::Github, "github.com", "fschutt", &[SignIn::Pasted]);
    a.expires_at = Some(NOW + 23 * DAY_MS);
    assert_eq!(health_of(&a, NOW, true), Health::ExpiresIn(23));
    a.expires_at = Some(NOW + 20 * 3_600_000);
    assert_eq!(health_of(&a, NOW, true), Health::ExpiresIn(1), "20 hours left is 1 day, not 0");
    a.expires_at = Some(NOW + EXPIRY_WARNING_DAYS * DAY_MS);
    assert_eq!(health_of(&a, NOW, true), Health::ExpiresIn(EXPIRY_WARNING_DAYS));
    a.expires_at = Some(NOW + (EXPIRY_WARNING_DAYS + 1) * DAY_MS);
    assert_eq!(health_of(&a, NOW, true), Health::Works, "far enough away to say nothing");
    a.expires_at = Some(NOW);
    assert_eq!(health_of(&a, NOW, true), Health::Expired);
    a.expires_at = Some(NOW - 1);
    assert_eq!(health_of(&a, NOW, true), Health::Expired);
}

#[test]
fn a_browser_sign_in_renews_itself_so_its_short_token_is_no_warning() {
    let mut a = account(ForgeKind::Gitlab, "gitlab.com", "felix", &[SignIn::Pkce]);
    a.expires_at = Some(NOW + 3_600_000);
    assert_eq!(health_of(&a, NOW, true), Health::WorksRenews);
    a.expires_at = Some(NOW - 5);
    assert_eq!(health_of(&a, NOW, true), Health::WorksRenews, "the refresh runs before the next call");
}

#[test]
fn a_rejected_or_signed_out_account_says_so_before_anything_else() {
    let mut a = account(ForgeKind::Gitlab, "git.corp.example", "felix.s", &[SignIn::Pasted]);
    a.state = AccountState::NeedsAttention;
    a.expires_at = Some(NOW + DAY_MS);
    assert_eq!(health_of(&a, NOW, true), Health::Rejected);
    a.state = AccountState::SignedOut;
    assert_eq!(health_of(&a, NOW, true), Health::SignedOut);
    let row = row_of(&a, NOW, true);
    assert!(row.needs_sign_in());
}

#[test]
fn an_account_of_the_cli_is_desktop_only_on_a_phone() {
    let cli = account(ForgeKind::Github, "github.com", "acme-dev", &[SignIn::GhCli]);
    assert_eq!(health_of(&cli, NOW, false), Health::DesktopOnly);
    assert_eq!(reach_of(&cli, false), vec![Door::ReadOnly]);
    let both = account(ForgeKind::Github, "github.com", "acme-dev", &[SignIn::GhCli, SignIn::Pasted]);
    assert_eq!(health_of(&both, NOW, false), Health::Works, "the token still works on a phone");
    assert_eq!(reach_of(&both, false), vec![Door::Token, Door::ReadOnly]);
}

#[test]
fn the_doors_are_in_the_order_they_are_tried() {
    let a = account(ForgeKind::Github, "github.com", "x", &[SignIn::GhCli, SignIn::Pasted]);
    assert_eq!(reach_of(&a, true), vec![Door::Token, Door::Gh, Door::ReadOnly]);
    let g = account(ForgeKind::Gitlab, "gitlab.com", "x", &[SignIn::GlabCli]);
    assert_eq!(reach_of(&g, true), vec![Door::Glab, Door::ReadOnly]);
    let t = account(ForgeKind::Gitlab, "gitlab.com", "x", &[SignIn::Pkce]);
    assert_eq!(reach_of(&t, true), vec![Door::Token, Door::ReadOnly]);
}

#[test]
fn organisations_are_groups_on_gitlab_and_empty_means_personal() {
    let mut gh = account(ForgeKind::Github, "github.com", "fschutt", &[SignIn::Pasted]);
    assert_eq!(row_of(&gh, NOW, true).groups, Groups::Personal);
    gh.orgs = vec![String::from("acme")];
    assert_eq!(row_of(&gh, NOW, true).groups, Groups::Orgs(vec![String::from("acme")]));
    let mut gl = account(ForgeKind::Gitlab, "gitlab.com", "felix", &[SignIn::Pkce]);
    gl.orgs = vec![String::from("payments"), String::from("sre")];
    assert!(matches!(row_of(&gl, NOW, true).groups, Groups::Groups(_)));
}

#[test]
fn the_view_has_one_card_per_account_in_the_order_added_and_no_token() {
    let mut index = Index::default();
    index.upsert(account(ForgeKind::Github, "github.com", "acme-dev", &[SignIn::GhCli])).expect("first");
    index.upsert(account(ForgeKind::Github, "github.com", "fschutt", &[SignIn::Pasted])).expect("second");
    let view = view_of(&index, HelperCard::NoGit, NOW, true);
    let ids: Vec<&str> = view.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["github.com:acme-dev", "github.com:fschutt"]);
    assert_eq!(view.rows[0].id, AccountId::of("github.com", "acme-dev").as_str());
    let shown = format!("{view:?}");
    assert!(!shown.to_ascii_lowercase().contains("token="), "{shown}");
}

#[test]
fn the_helper_card_counts_each_host_once() {
    let hosts: Vec<String> = ["github.com", "gitlab.com", "GitHub.com", "git.corp.example"].iter().map(|h| (*h).to_string()).collect();
    let card = helper_for(&hosts, &|h| h == "github.com" || h == "gitlab.com");
    assert_eq!(
        card,
        HelperCard::Hosts {
            set: vec![String::from("github.com"), String::from("gitlab.com")],
            missing: vec![String::from("git.corp.example")],
        }
    );
    assert_eq!(helper_for(&[], &|_| true), HelperCard::Hosts { set: Vec::new(), missing: Vec::new() });
}

fn row(login: &str, how: How, health: Health, groups: Groups, scopes: &[&str], reach: &[Door]) -> AccountRow {
    AccountRow {
        id: format!("github.com:{login}"),
        login: login.to_string(),
        host: String::from("github.com"),
        how,
        health,
        groups,
        scopes: scopes.iter().map(|s| (*s).to_string()).collect(),
        reach: reach.to_vec(),
    }
}

#[test]
fn the_words_of_the_cards_in_the_picture() {
    let _words = in_english();
    let cli = row("acme-dev", How::GhCli, Health::Works, Groups::Orgs(vec![String::from("acme"), String::from("platform-team")]), &[], &[Door::Gh, Door::ReadOnly]);
    assert_eq!(how_text(cli.how), "Signed in with the gh CLI. No token is kept here.");
    assert_eq!(health_text(cli.health), "Works");
    assert_eq!(groups_text(&cli), "Orgs: acme, platform-team");
    assert_eq!(scopes_text(&cli), "Scopes: as gh holds them");
    assert_eq!(reach_text(&cli), "Reaches the forge: gh CLI, then read-only");
    let token = row("fschutt", How::Token, Health::ExpiresIn(23), Groups::Personal, &[], &[Door::Token, Door::ReadOnly]);
    assert_eq!(health_text(token.health), "Expires in 23 days");
    assert_eq!(groups_text(&token), "Owner: fschutt (personal)");
    assert_eq!(scopes_text(&token), "Scopes: set by the token itself");
    assert_eq!(reach_text(&token), "Reaches the forge: Token, then read-only");
    let gitlab = row("felix", How::Browser, Health::WorksRenews, Groups::Groups(vec![String::from("payments")]), &["read_api", "read_repository"], &[Door::Token, Door::Glab, Door::ReadOnly]);
    assert_eq!(health_text(gitlab.health), "Works, renews itself");
    assert_eq!(groups_text(&gitlab), "Groups: payments");
    assert_eq!(scopes_text(&gitlab), "Scopes: read_api, read_repository");
    assert_eq!(reach_text(&gitlab), "Reaches the forge: Token, then glab CLI, then read-only");
}

#[test]
fn the_words_for_one_day_a_rejection_and_the_phone() {
    let _words = in_english();
    assert_eq!(health_text(Health::ExpiresIn(1)), "Expires in 1 day");
    assert_eq!(health_text(Health::Rejected), "Rejected: sign in again");
    let phone = row("acme-dev", How::GhCli, Health::DesktopOnly, Groups::Personal, &[], &[Door::ReadOnly]);
    assert_eq!(health_text(phone.health), "Desktop sign-in only");
    assert_eq!(reach_text(&phone), "Reaches the forge: sign in here to use it");
}

#[test]
fn a_long_list_of_organisations_is_cut_with_a_count() {
    let _words = in_english();
    let names: Vec<String> = (1..=9).map(|i| format!("org{i}")).collect();
    let r = row("x", How::Token, Health::Works, Groups::Orgs(names), &[], &[Door::Token, Door::ReadOnly]);
    assert_eq!(groups_text(&r), "Orgs: org1, org2, org3, org4, org5, org6, and 3 more");
    let seven: Vec<String> = (1..=7).map(|i| format!("g{i}")).collect();
    let r = row("x", How::Token, Health::Works, Groups::Orgs(seven), &[], &[Door::Token]);
    assert_eq!(groups_text(&r), "Orgs: g1, g2, g3, g4, g5, g6, and 1 more");
}

#[test]
fn the_german_words() {
    let _words = in_english();
    let _language = azul_appkit::l10n::set_locale("de-DE");
    let r = row("acme-dev", How::GhCli, Health::ExpiresIn(2), Groups::Personal, &[], &[Door::Gh, Door::ReadOnly]);
    assert_eq!(health_text(r.health), "Läuft in 2 Tagen ab");
    assert_eq!(reach_text(&r), "Erreicht den Server über: gh-CLI, dann nur lesen");
    assert_eq!(health_text(Health::ExpiresIn(1)), "Läuft in 1 Tag ab");
}

#[test]
fn every_state_has_a_chip_colour_and_a_word() {
    let _words = in_english();
    let all = [
        Health::Works, Health::WorksRenews, Health::ExpiresIn(3), Health::Expired,
        Health::Rejected, Health::SignedOut, Health::DesktopOnly,
    ];
    for health in all {
        assert!(!health_text(health).is_empty());
        let (background, edge, ink) = health_colors(health);
        assert!(background.starts_with('#') && edge.starts_with('#') && ink.starts_with('#'));
    }
    assert_ne!(health_colors(Health::Works), health_colors(Health::Rejected));
    assert_eq!(health_colors(Health::Works), health_colors(Health::WorksRenews));
}

#[test]
fn the_helper_card_with_no_account_asks_for_one_and_names_no_host() {
    let _words = in_english();
    let (line, tone) = helper_line(&[], &[]);
    assert_eq!(line, "No account yet. Add one, then set git up for its host.");
    assert_eq!(tone, HelperTone::Plain);
    let host = vec![String::from("github.com")];
    let (line, tone) = helper_line(&[], &host);
    assert_eq!(line, "Not set up yet for github.com.");
    assert_eq!(tone, HelperTone::Warn);
    assert_eq!(helper_line(&host, &[]).1, HelperTone::Done);
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(
        helper_line(&[], &[]).0,
        "Noch kein Konto. Fügen Sie eines hinzu, dann können Sie git für seinen Server einrichten."
    );
}

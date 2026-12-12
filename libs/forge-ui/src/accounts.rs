//! The Accounts section of the options (picture 02): one card per sign-in, many at once
//! (github.com, GitHub Enterprise, gitlab.com, a self-hosted GitLab). Each card says how the
//! account signed in, whether it works, the organisations or groups it sees, its scopes and the
//! doors through which it reaches the forge, in the order they are tried. A last card is the
//! credential helper for `git` in the terminal.
//!
//! The rows are made from the account index by plain functions, so what a card says is tested
//! without a window. A token is never part of a row: the index holds none.

use azul::{
    prelude::*,
    str::String as AzString,
    vec::DomVec,
    widgets::{Avatar, AvatarSize, Button, ButtonType},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    accounts::{Account, AccountState, Index, SignIn},
    model::ForgeKind,
};

use crate::{
    action::{Action, Bound},
    code::{card_css, initials, muted},
};

/// A token that runs out within this many days is called out.
pub const EXPIRY_WARNING_DAYS: i64 = 30;
/// How many organisations or groups a card names before it says "and N more".
pub const MAX_GROUPS_SHOWN: usize = 6;

const DAY_MS: i64 = 86_400_000;

/// How the account signed in: the strongest of its methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The browser sign-in with PKCE.
    Browser,
    /// GitHub's device code.
    DeviceCode,
    /// A token the person pasted.
    Token,
    /// The person's own `gh`.
    GhCli,
    /// The person's own `glab`.
    GlabCli,
}

/// A way to reach the forge. The doors are tried in the order a row lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// The token in the keyring.
    Token,
    Gh,
    Glab,
    /// No sign-in: public data only.
    ReadOnly,
}

/// Whether the account works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Works,
    /// A browser or device sign-in: the token is renewed without the person.
    WorksRenews,
    /// A token that runs out in this many days.
    ExpiresIn(i64),
    /// The token has run out.
    Expired,
    /// A call was rejected: sign in again, or authorise the organisation.
    Rejected,
    SignedOut,
    /// The account is the person's CLI login and this device cannot start a program.
    DesktopOnly,
}

/// The organisations or groups line of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Groups {
    Orgs(Vec<String>),
    Groups(Vec<String>),
    /// No organisation: the account's own namespace.
    Personal,
}

/// One card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    /// The id the card's buttons send.
    pub id: String,
    pub login: String,
    pub host: String,
    pub how: How,
    pub health: Health,
    pub groups: Groups,
    pub scopes: Vec<String>,
    /// The doors in the order they are tried.
    pub reach: Vec<Door>,
}

impl AccountRow {
    /// The card offers "Sign in again" instead of "Sign out".
    #[must_use]
    pub fn needs_sign_in(&self) -> bool {
        matches!(self.health, Health::Rejected | Health::Expired | Health::SignedOut)
    }
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountsView {
    pub rows: Vec<AccountRow>,
    pub helper: HelperCard,
}

/// The "Git in the terminal" card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperCard {
    /// This device has no `git` program to help.
    NoGit,
    /// The hosts that have the credential helper and the hosts that lack it.
    Hosts { set: Vec<String>, missing: Vec<String> },
}

/// The strongest way the account signed in. A browser or device sign-in renews itself, a token
/// does not, the person's own CLI keeps its own credential.
#[must_use]
pub fn how_of(account: &Account) -> How {
    let has = |m: SignIn| account.methods.contains(&m);
    if has(SignIn::Pkce) {
        How::Browser
    } else if has(SignIn::DeviceFlow) {
        How::DeviceCode
    } else if has(SignIn::Pasted) {
        How::Token
    } else if has(SignIn::GlabCli) {
        How::GlabCli
    } else {
        How::GhCli
    }
}

/// Whether the account works, as far as the index knows. `can_run_cli` is false on a phone.
#[must_use]
pub fn health_of(account: &Account, now_ms: i64, can_run_cli: bool) -> Health {
    match account.state {
        AccountState::NeedsAttention => return Health::Rejected,
        AccountState::SignedOut => return Health::SignedOut,
        AccountState::Ok => {}
    }
    if account.has_cli() && !account.has_grant() && !can_run_cli {
        return Health::DesktopOnly;
    }
    if let (true, Some(at)) = (account.has_grant(), account.expires_at) {
        let renews = account
            .methods
            .iter()
            .any(|m| matches!(m, SignIn::Pkce | SignIn::DeviceFlow));
        if !renews {
            if at <= now_ms {
                return Health::Expired;
            }
            // Round up: a token with 20 hours left runs out "in 1 day".
            let days = (at - now_ms + DAY_MS - 1) / DAY_MS;
            if days <= EXPIRY_WARNING_DAYS {
                return Health::ExpiresIn(days);
            }
        }
    }
    if account
        .methods
        .iter()
        .any(|m| matches!(m, SignIn::Pkce | SignIn::DeviceFlow))
    {
        return Health::WorksRenews;
    }
    Health::Works
}

/// The doors of an account, in the order they are tried: the stored token, then the person's own
/// CLI (desktop only), then read-only.
#[must_use]
pub fn reach_of(account: &Account, can_run_cli: bool) -> Vec<Door> {
    let mut doors = Vec::new();
    if account.has_grant() {
        doors.push(Door::Token);
    }
    if can_run_cli {
        if account.methods.contains(&SignIn::GhCli) {
            doors.push(Door::Gh);
        }
        if account.methods.contains(&SignIn::GlabCli) {
            doors.push(Door::Glab);
        }
    }
    doors.push(Door::ReadOnly);
    doors
}

/// The card of `account`.
#[must_use]
pub fn row_of(account: &Account, now_ms: i64, can_run_cli: bool) -> AccountRow {
    let groups = if account.orgs.is_empty() {
        Groups::Personal
    } else if account.forge == ForgeKind::Gitlab {
        Groups::Groups(account.orgs.clone())
    } else {
        Groups::Orgs(account.orgs.clone())
    };
    AccountRow {
        id: account.id.as_str().to_string(),
        login: account.login.clone(),
        host: account.host.clone(),
        how: how_of(account),
        health: health_of(account, now_ms, can_run_cli),
        groups,
        scopes: account.scopes.clone(),
        reach: reach_of(account, can_run_cli),
    }
}

/// The cards of every account of the index, in the order they were added.
#[must_use]
pub fn view_of(index: &Index, helper: HelperCard, now_ms: i64, can_run_cli: bool) -> AccountsView {
    AccountsView {
        rows: index.accounts.iter().map(|a| row_of(a, now_ms, can_run_cli)).collect(),
        helper,
    }
}

/// How the credential helper stands for `hosts`: the ones the git configuration already names
/// are `set`, the others `missing`.
#[must_use]
pub fn helper_for(hosts: &[String], configured: &dyn Fn(&str) -> bool) -> HelperCard {
    let mut set = Vec::new();
    let mut missing = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for host in hosts {
        let lower = host.to_ascii_lowercase();
        if seen.contains(&lower) {
            continue;
        }
        seen.push(lower.clone());
        if configured(&lower) {
            set.push(lower);
        } else {
            missing.push(lower);
        }
    }
    HelperCard::Hosts { set, missing }
}

// ---- words

fn how_key(how: How) -> &'static str {
    match how {
        How::Browser => "azforge-acct-how-browser",
        How::DeviceCode => "azforge-acct-how-device",
        How::Token => "azforge-acct-how-token",
        How::GhCli => "azforge-acct-how-gh",
        How::GlabCli => "azforge-acct-how-glab",
    }
}

/// "Signed in with the gh CLI. No token is kept here."
#[must_use]
pub fn how_text(how: How) -> String {
    t(how_key(how))
}

/// The state chip's words.
#[must_use]
pub fn health_text(health: Health) -> String {
    match health {
        Health::Works => t("azforge-acct-works"),
        Health::WorksRenews => t("azforge-acct-works-renews"),
        Health::ExpiresIn(days) => t_args("azforge-acct-expires", &[("count", Arg::from(days))]),
        Health::Expired => t("azforge-acct-expired"),
        Health::Rejected => t("azforge-acct-rejected"),
        Health::SignedOut => t("azforge-acct-signed-out"),
        Health::DesktopOnly => t("azforge-acct-desktop-only"),
    }
}

/// The colours of the state chip: background, border, ink.
#[must_use]
pub fn health_colors(health: Health) -> (&'static str, &'static str, &'static str) {
    match health {
        Health::Works | Health::WorksRenews => ("#e3f1e5", "#b9d6bd", "#2f4a33"),
        Health::ExpiresIn(_) | Health::DesktopOnly => ("#fbf1dc", "#e3c98b", "#5c4a14"),
        Health::Expired | Health::Rejected | Health::SignedOut => ("#f9e0dc", "#e3aaa2", "#6b2018"),
    }
}

fn names_line(key: &str, names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(MAX_GROUPS_SHOWN).map(String::as_str).collect();
    let mut list = shown.join(", ");
    if names.len() > MAX_GROUPS_SHOWN {
        list.push_str(&t_args("azforge-acct-more", &[("count", Arg::from(names.len() - MAX_GROUPS_SHOWN))]));
    }
    t_args(key, &[("names", Arg::from(list))])
}

/// "Orgs: acme, platform-team".
#[must_use]
pub fn groups_text(row: &AccountRow) -> String {
    match &row.groups {
        Groups::Orgs(names) => names_line("azforge-acct-orgs", names),
        Groups::Groups(names) => names_line("azforge-acct-groups", names),
        Groups::Personal => t_args("azforge-acct-personal", &[("login", Arg::from(row.login.as_str()))]),
    }
}

/// "Scopes: read_api, read_repository", or what is true when the host reports none.
#[must_use]
pub fn scopes_text(row: &AccountRow) -> String {
    let cli_only = row.reach.iter().any(|d| matches!(d, Door::Gh | Door::Glab)) && !row.reach.contains(&Door::Token);
    if cli_only {
        let tool = if row.reach.contains(&Door::Glab) { "glab" } else { "gh" };
        return t_args("azforge-acct-scopes-cli", &[("tool", Arg::from(tool))]);
    }
    if row.scopes.is_empty() {
        return t("azforge-acct-scopes-token");
    }
    names_line("azforge-acct-scopes", &row.scopes)
}

fn door_text(door: Door) -> String {
    match door {
        Door::Token => t("azforge-acct-door-token"),
        Door::Gh => t("azforge-acct-door-gh"),
        Door::Glab => t("azforge-acct-door-glab"),
        Door::ReadOnly => t("azforge-acct-door-read-only"),
    }
}

/// "Reaches the forge: gh CLI, then read-only". An account with no door but read-only says to
/// sign in.
#[must_use]
pub fn reach_text(row: &AccountRow) -> String {
    if row.reach == [Door::ReadOnly] && row.needs_sign_in_here() {
        return t("azforge-acct-reach-sign-in");
    }
    let doors: Vec<String> = row.reach.iter().map(|d| door_text(*d)).collect();
    t_args("azforge-acct-reach", &[("doors", Arg::from(doors.join(&t("azforge-acct-then"))))])
}

impl AccountRow {
    /// The account has no way to reach the forge on this device but the public one.
    fn needs_sign_in_here(&self) -> bool {
        self.health == Health::DesktopOnly
    }
}

// ---- the Dom

fn chip(health: Health) -> Dom {
    let (background, edge, ink) = health_colors(health);
    pieces::text(health_text(health)).with_css(format!(
        "background: {background}; border: 1px solid {edge}; color: {ink}; font-size: 11px; \
         padding: 1px 10px; border-radius: 10px; margin-top: 6px;"
    ))
}

fn card(row: &AccountRow, wide: bool, bound: &Bound) -> Dom {
    let mut avatar = Avatar::create(AzString::from(initials(&row.login)));
    avatar.size = AvatarSize::Medium;
    let identity = pieces::column(
        "flex-grow: 1; min-width: 0px; margin-left: 12px;",
        vec![
            pieces::flex_row(
                "",
                vec![
                    pieces::text(row.login.clone()).with_css("font-weight: bold; font-size: 15px;"),
                    muted(row.host.clone()).with_css("margin-left: 8px; font-size: 12px;"),
                ],
            ),
            muted(how_text(row.how)).with_css("font-size: 12px; margin-top: 2px;"),
            Dom::create_div().with_css("display: flex; flex-direction: row;").with_child(chip(row.health)),
        ],
    );
    let facts = pieces::column(
        if wide { "flex-grow: 1; min-width: 0px; margin: 0px 12px;" } else { "margin: 8px 0px 0px 52px;" },
        vec![
            pieces::text(groups_text(row)).with_css("font-size: 12px;"),
            muted(scopes_text(row)).with_css("font-size: 12px; margin-top: 2px;"),
            pieces::text(reach_text(row)).with_css("font-size: 12px; margin-top: 2px; font-weight: bold; color: system:accent;"),
        ],
    );
    let button = card_button(row, bound);
    let parts = if wide {
        vec![pieces::flex_row("align-items: flex-start;", vec![avatar.dom(), identity, facts, button])]
    } else {
        vec![
            pieces::flex_row("align-items: flex-start;", vec![avatar.dom(), identity]),
            facts,
            Dom::create_div().with_css("margin: 8px 0px 0px 52px;").with_child(button),
        ]
    };
    Dom::create_div()
        .with_css(format!("{} padding: 12px 14px; margin-bottom: 10px;", card_css()))
        .with_children(DomVec::from_vec(parts))
}

/// "Sign out", or "Sign in again" for an account whose sign-in does not work.
fn card_button(row: &AccountRow, bound: &Bound) -> Dom {
    let (key, action, kind) = if row.needs_sign_in() {
        ("azforge-acct-sign-in-again", Action::SignInAgain(row.id.clone()), ButtonType::Primary)
    } else {
        ("azforge-acct-sign-out", Action::SignOut(row.id.clone()), ButtonType::Default)
    };
    Button::create(AzString::from(t(key)))
        .with_button_type(kind)
        .with_on_click(bound.data_for(action), crate::action::on_click)
        .dom()
}

/// How the line under the helper card's text looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HelperTone {
    /// Every host is set up.
    Done,
    /// A host lacks the helper.
    Warn,
    /// There is no host yet: nothing is wrong.
    Plain,
}

/// What the card says about the hosts of the accounts. With no account there is no host, so it says
/// to add one first and does not list an empty set.
fn helper_line(set: &[String], missing: &[String]) -> (String, HelperTone) {
    match (set.is_empty(), missing.is_empty()) {
        (true, true) => (t("azforge-acct-helper-no-accounts"), HelperTone::Plain),
        (_, true) => (
            t_args("azforge-acct-helper-all", &[("hosts", Arg::from(set.join(", ")))]),
            HelperTone::Done,
        ),
        (true, false) => (
            t_args("azforge-acct-helper-none", &[("hosts", Arg::from(missing.join(", ")))]),
            HelperTone::Warn,
        ),
        (false, false) => (
            t_args(
                "azforge-acct-helper-some",
                &[("set", Arg::from(set.join(", "))), ("missing", Arg::from(missing.join(", ")))],
            ),
            HelperTone::Warn,
        ),
    }
}

fn helper_card(helper: &HelperCard, bound: &Bound) -> Dom {
    let (body, state, button) = match helper {
        HelperCard::NoGit => (t("azforge-acct-helper-phone"), None, false),
        HelperCard::Hosts { set, missing } => (
            t("azforge-acct-helper-what"),
            Some(helper_line(set, missing)),
            !missing.is_empty(),
        ),
    };
    let mut column = vec![
        pieces::text(t("azforge-acct-helper-title")).with_css("font-weight: bold; font-size: 15px;"),
        pieces::text(body).with_css("font-size: 12px; margin-top: 4px; display: block;"),
    ];
    if let Some((state, tone)) = state {
        let (background, ink) = match tone {
            HelperTone::Warn => ("#fbf1dc", "#5c4a14"),
            HelperTone::Done => ("#e3f1e5", "#2f4a33"),
            HelperTone::Plain => ("#eceff1", "#455a64"),
        };
        column.push(pieces::text(state).with_css(format!(
            "background: {background}; color: {ink}; font-size: 11px; padding: 2px 10px; border-radius: 10px; margin-top: 8px;"
        )));
    }
    let mut row = vec![pieces::column("flex-grow: 1;", column)];
    if button {
        row.push(
            Button::create(AzString::from(t("azforge-acct-helper-set-up")))
                .with_on_click(bound.data_for(Action::SetUpHelper), crate::action::on_click)
                .dom(),
        );
    }
    Dom::create_div()
        .with_css(format!("{} padding: 12px 14px; margin-bottom: 10px;", card_css()))
        .with_child(pieces::flex_row("align-items: flex-start;", row))
}

/// The Accounts section: the title with its Add account button, the intro, the cards and the
/// credential helper card. `wide` is a desktop window.
#[must_use]
pub fn accounts_dom(view: &AccountsView, wide: bool, bound: &Bound) -> Dom {
    let add = Button::create(AzString::from(t("azforge-acct-add")))
        .with_button_type(ButtonType::Primary)
        .with_on_click(bound.data_for(Action::AddAccount), crate::action::on_click)
        .dom();
    let mut page = vec![
        pieces::flex_row(
            "margin-bottom: 4px;",
            vec![
                pieces::text(t("azforge-acct-title")).with_css("font-size: 22px; font-weight: bold; flex-grow: 1;"),
                add,
            ],
        ),
        muted(t("azforge-acct-intro")).with_css("font-size: 12px; margin-bottom: 12px; display: block;"),
    ];
    if view.rows.is_empty() {
        page.push(muted(t("azforge-acct-none")).with_css("display: block; margin: 12px 0px;"));
    }
    page.extend(view.rows.iter().map(|r| card(r, wide, bound)));
    page.push(helper_card(&view.helper, bound));
    pieces::column(if wide { "padding: 12px 18px;" } else { "padding: 8px 12px;" }, page)
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;

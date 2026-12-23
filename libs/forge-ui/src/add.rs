//! The Add account dialog (picture 03): the four doors (GitHub, GitHub Enterprise, GitLab, a
//! self-hosted GitLab), the login the person's own `gh` or `glab` already has, a field for a
//! token, and the result: the organisations found and how many local clones matched.
//!
//! The browser sign-in (the OAuth device code and the PKCE flow) waits for the client ids the
//! owner registers. Until then the dialog says in plain words that it is not set up yet and
//! offers the token. That is no error and it blocks nothing.
//!
//! The dialog keeps what the person typed in the app's state. The token is a
//! `azul_forge::secret::Secret` there, and never part of a [`AddView`].

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::DomVec,
    widgets::{Avatar, AvatarSize, Button, ButtonType},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{error::ForgeError, model::ForgeKind};

use crate::{
    action::{Action, Bound, Field},
    code::{card_css, initials, muted},
    errors::error_text,
};

/// How many organisations or groups the result names.
pub const MAX_ORGS_SHOWN: usize = 12;

/// The doors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Github,
    GithubEnterprise,
    Gitlab,
    GitlabSelfHosted,
    Codeberg,
    /// Forgejo or Gitea on a server of somebody's own.
    Forgejo,
}

impl Choice {
    #[must_use]
    pub const fn forge(self) -> ForgeKind {
        match self {
            Choice::Github | Choice::GithubEnterprise => ForgeKind::Github,
            Choice::Gitlab | Choice::GitlabSelfHosted => ForgeKind::Gitlab,
            Choice::Codeberg | Choice::Forgejo => ForgeKind::Forgejo,
        }
    }

    /// The host of a door that has one fixed; `None` where the person names it.
    #[must_use]
    pub const fn fixed_host(self) -> Option<&'static str> {
        match self {
            Choice::Github => Some("github.com"),
            Choice::Gitlab => Some("gitlab.com"),
            Choice::Codeberg => Some("codeberg.org"),
            Choice::GithubEnterprise | Choice::GitlabSelfHosted | Choice::Forgejo => None,
        }
    }

    /// The host this door means: the fixed one, or what the person typed (trimmed, lower case).
    #[must_use]
    pub fn host_for(self, typed: &str) -> String {
        self.fixed_host().map_or_else(|| typed.trim().to_ascii_lowercase(), str::to_string)
    }

    fn title_key(self) -> &'static str {
        match self {
            Choice::Github => "azforge-add-github",
            Choice::GithubEnterprise => "azforge-add-ghe",
            Choice::Gitlab => "azforge-add-gitlab",
            Choice::GitlabSelfHosted => "azforge-add-gitlab-self",
            Choice::Codeberg => "azforge-add-codeberg",
            Choice::Forgejo => "azforge-add-forgejo",
        }
    }

    fn sub_key(self) -> &'static str {
        match self {
            Choice::Github => "azforge-add-github-sub",
            Choice::GithubEnterprise => "azforge-add-ghe-sub",
            Choice::Gitlab => "azforge-add-gitlab-sub",
            Choice::GitlabSelfHosted => "azforge-add-gitlab-self-sub",
            Choice::Codeberg => "azforge-add-codeberg-sub",
            Choice::Forgejo => "azforge-add-forgejo-sub",
        }
    }

    fn what_key(self) -> &'static str {
        match self.forge() {
            ForgeKind::Gitlab => "azforge-add-what-gitlab",
            ForgeKind::Forgejo => "azforge-add-what-forgejo",
            _ => "azforge-add-what-github",
        }
    }

    /// The letters in the door's badge.
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Choice::Github | Choice::Gitlab => "G",
            Choice::GithubEnterprise => "GE",
            Choice::GitlabSelfHosted => "GS",
            Choice::Codeberg => "C",
            Choice::Forgejo => "F",
        }
    }
}

/// Every door, in the order the dialog lists them.
pub static DOORS: [Choice; 6] = [
    Choice::Github,
    Choice::GithubEnterprise,
    Choice::Gitlab,
    Choice::GitlabSelfHosted,
    Choice::Codeberg,
    Choice::Forgejo,
];

/// A login the person's own CLI already has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub forge: ForgeKind,
    pub host: String,
    pub login: String,
}

impl Found {
    /// The CLI's name: `gh` for GitHub, `glab` for GitLab.
    #[must_use]
    pub const fn tool(&self) -> &'static str {
        match self.forge {
            ForgeKind::Gitlab => "glab",
            _ => "gh",
        }
    }
}

/// Where the dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Pick a door.
    Choose,
    /// The field for a token. `error` is what the last try said.
    Paste { choice: Choice, error: Option<ForgeError> },
    /// The host is being asked.
    Checking { host: String },
    /// The account is in. `clones` is how many local clones matched it, of how many there are.
    Done {
        login: String,
        host: String,
        forge: ForgeKind,
        orgs: Vec<String>,
        clones: Option<(u32, u32)>,
    },
}

/// What the dialog shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddView {
    pub step: Step,
    /// The logins the person's own CLIs have.
    pub found: Vec<Found>,
}

impl AddView {
    #[must_use]
    pub fn new(found: Vec<Found>) -> Self {
        AddView { step: Step::Choose, found }
    }
}

/// The sentence for the group list of a result: "Organisations found" (GitHub) or "Groups found"
/// (GitLab).
#[must_use]
pub fn found_title(forge: ForgeKind) -> String {
    match forge {
        ForgeKind::Gitlab => t("azforge-add-groups-found"),
        _ => t("azforge-add-orgs-found"),
    }
}

fn label(key: &str) -> Dom {
    pieces::text(t(key)).with_css("font-weight: bold; font-size: 12px; display: block; margin: 10px 0px 4px 0px;")
}

fn door_row(choice: Choice, bound: &Bound) -> Dom {
    let body = pieces::flex_row(
        "padding: 8px 12px; border-bottom: 1px solid system:separator; cursor: pointer;",
        vec![
            pieces::text(choice.badge().to_string()).with_css(
                "background: #444; color: #ffffff; font-size: 11px; font-weight: bold; width: 28px; height: 28px; \
                 border-radius: 14px; text-align: center; margin-right: 12px; flex-shrink: 0;",
            ),
            pieces::column(
                "flex-grow: 1;",
                vec![
                    pieces::text(t(choice.title_key())).with_css("font-weight: bold; display: block;"),
                    muted(t(choice.sub_key())).with_css("font-size: 12px; display: block;"),
                ],
            ),
        ],
    );
    bound.clickable(body, &t(choice.title_key()), AccessibilityRole::PushButton, Action::PickDoor(choice))
}

fn found_card(found: &Found, index: usize, bound: &Bound) -> Dom {
    let args = [
        ("tool", Arg::from(found.tool())),
        ("login", Arg::from(found.login.as_str())),
        ("host", Arg::from(found.host.as_str())),
    ];
    Dom::create_div()
        .with_css("background: #e3f1e5; border: 1px solid #b9d6bd; border-radius: 6px; padding: 8px 12px; margin: 10px 0px;")
        .with_child(pieces::flex_row(
            "",
            vec![
                pieces::column(
                    "flex-grow: 1;",
                    vec![
                        pieces::text(t_args("azforge-add-found", &args)).with_css("font-weight: bold; display: block; color: #2f4a33;"),
                        muted(t_args("azforge-add-found-sub", &args)).with_css("font-size: 12px; display: block;"),
                    ],
                ),
                Button::create(AzString::from(t("azforge-add-use")))
                    .with_on_click(bound.data_for(Action::UseCli(index)), crate::action::on_click)
                    .dom(),
            ],
        ))
}

fn buttons(left: &str, left_action: Action, right: Option<(&str, Action)>, bound: &Bound) -> Dom {
    let mut row = vec![
        Button::create(AzString::from(t(left)))
            .with_on_click(bound.data_for(left_action), crate::action::on_click)
            .dom(),
    ];
    if let Some((key, action)) = right {
        row.push(
            Button::create(AzString::from(t(key)))
                .with_button_type(ButtonType::Primary)
                .with_on_click(bound.data_for(action), crate::action::on_click)
                .dom()
                .with_css("margin-left: 8px;"),
        );
    }
    pieces::flex_row("justify-content: flex-end; margin-top: 14px;", row)
}

fn choose_dom(view: &AddView, bound: &Bound) -> Vec<Dom> {
    let mut out: Vec<Dom> = vec![Dom::create_div()
        .with_css(format!("{} overflow: hidden;", card_css()))
        .with_children(DomVec::from_vec(DOORS.iter().map(|c| door_row(*c, bound)).collect()))];
    for (i, found) in view.found.iter().enumerate() {
        out.push(found_card(found, i, bound));
    }
    out.push(muted(t("azforge-add-browser-later")).with_css("font-size: 12px; margin-top: 10px; display: block;"));
    out.push(buttons("azforge-add-cancel", Action::CancelAdd, None, bound));
    out
}

fn paste_dom(choice: Choice, error: Option<&ForgeError>, bound: &Bound) -> Vec<Dom> {
    let mut out: Vec<Dom> = vec![pieces::text(t(choice.title_key())).with_css("font-weight: bold; font-size: 16px; display: block;")];
    match choice.fixed_host() {
        Some(host) => out.push(muted(host.to_string()).with_css("font-size: 12px; display: block;")),
        None => {
            out.push(label("azforge-add-host"));
            out.push(bound.text_input(Field::Host, false, &t("azforge-add-host-hint")));
        }
    }
    out.push(label("azforge-add-token"));
    out.push(bound.text_input(Field::Token, true, &t("azforge-add-token-hint")));
    out.push(muted(t("azforge-add-keyring")).with_css("font-size: 12px; margin-top: 6px; display: block;"));
    out.push(muted(t(choice.what_key())).with_css("font-size: 12px; margin-top: 6px; display: block;"));
    out.push(muted(t("azforge-add-browser-later")).with_css("font-size: 12px; margin-top: 6px; display: block;"));
    if let Some(error) = error {
        out.push(pieces::text(error_text(error)).with_css("color: system:danger; margin-top: 8px; display: block;"));
    }
    out.push(buttons("azforge-add-cancel", Action::CancelAdd, Some(("azforge-add-submit", Action::SubmitAdd)), bound));
    out
}

fn done_dom(login: &str, host: &str, forge: ForgeKind, orgs: &[String], clones: Option<(u32, u32)>, bound: &Bound) -> Vec<Dom> {
    let mut avatar = Avatar::create(AzString::from(initials(login)));
    avatar.size = AvatarSize::Large;
    let mut out = vec![pieces::flex_row(
        "margin-bottom: 8px;",
        vec![
            avatar.dom(),
            pieces::column(
                "margin-left: 12px;",
                vec![
                    pieces::text(login.to_string()).with_css("font-weight: bold; font-size: 16px; display: block;"),
                    muted(t_args("azforge-add-done-sub", &[("host", Arg::from(host))])).with_css("font-size: 12px; display: block;"),
                ],
            ),
        ],
    )];
    if !orgs.is_empty() {
        out.push(pieces::text(found_title(forge)).with_css("font-weight: bold; display: block; margin-top: 8px;"));
        let mut chips: Vec<Dom> = orgs
            .iter()
            .take(MAX_ORGS_SHOWN)
            .map(|o| {
                pieces::text(o.clone()).with_css(
                    "font-size: 12px; padding: 1px 10px; margin: 4px 6px 0px 0px; border-radius: 10px; border: 1px solid system:separator;",
                )
            })
            .collect();
        if orgs.len() > MAX_ORGS_SHOWN {
            chips.push(muted(t_args("azforge-acct-more", &[("count", Arg::from(orgs.len() - MAX_ORGS_SHOWN))])));
        }
        out.push(pieces::flex_row("flex-wrap: wrap;", chips));
    }
    if let Some((matched, total)) = clones {
        out.push(pieces::text(t("azforge-add-clones-title")).with_css("font-weight: bold; display: block; margin-top: 12px;"));
        out.push(
            muted(t_args(
                "azforge-add-clones",
                &[("matched", Arg::from(matched)), ("total", Arg::from(total))],
            ))
            .with_css("font-size: 12px; display: block;"),
        );
    }
    out.push(buttons("azforge-add-close", Action::DoneAdd, None, bound));
    out
}

/// The dialog's body for the step it is in.
#[must_use]
pub fn add_dom(view: &AddView, bound: &Bound) -> Dom {
    let (title_key, body) = match &view.step {
        Step::Choose => ("azforge-add-title", choose_dom(view, bound)),
        Step::Paste { choice, error } => ("azforge-add-title", paste_dom(*choice, error.as_ref(), bound)),
        Step::Checking { host } => (
            "azforge-add-title",
            vec![muted(t_args("azforge-add-checking", &[("host", Arg::from(host.as_str()))]))],
        ),
        Step::Done { login, host, forge, orgs, clones } => {
            ("azforge-add-done", done_dom(login, host, *forge, orgs, *clones, bound))
        }
    };
    pieces::column(
        "padding: 14px 18px; min-width: 320px;",
        vec![
            pieces::text(t(title_key)).with_css("font-size: 18px; font-weight: bold; margin-bottom: 10px; display: block;"),
            pieces::column("", body),
        ],
    )
}

#[cfg(test)]
#[path = "add_test.rs"]
mod add_test;

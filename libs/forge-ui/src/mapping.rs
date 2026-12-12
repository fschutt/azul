//! Which account serves which repository (picture 04): the Git page of the options. The repositories
//! come from the workspace folders (the app finds them); each row says which account the
//! repository uses and why, by the one function the credential helper uses too
//! ([`azul_forge::mapping::choose`]), so the terminal and the window agree.
//!
//! A team with 40 repositories sets up nothing per repository: the organisations of each account
//! decide. A repository that two accounts can see needs one choice, and the choice is saved as a
//! rule for the whole owner (`github.com/acme-labs/*`), never as a row per repository.

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{Avatar, AvatarSize, DropDown},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    accounts::{AccountId, Index},
    mapping::{choose, Choice, Why},
};

use crate::{
    action::{Action, Bound},
    code::{card_css, initials, muted},
};

/// How many repositories show before "Show the other N repositories".
pub const SHOWN_AT_FIRST: usize = 7;

/// A repository in a workspace folder: the host of its remote and the path on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRow {
    pub host: String,
    /// `owner/name`, or `group/sub/name` on GitLab.
    pub path: String,
}

impl RepoRow {
    /// The namespace: every segment but the last.
    #[must_use]
    pub fn namespace(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(ns, _)| ns)
    }

    /// The rule that covers every repository of the namespace: `github.com/acme-labs/*`.
    #[must_use]
    pub fn owner_rule(&self) -> String {
        format!("{}/{}/*", self.host, self.namespace())
    }
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MappingView {
    /// The accounts, the rules and the hosts' defaults.
    pub index: Index,
    pub repos: Vec<RepoRow>,
    /// Every repository, not only the first ones.
    pub show_all: bool,
}

/// How a repository got its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    /// By a rule of the person (its pattern).
    Pin(String),
    /// It worked before.
    Probe,
    /// By the organisation or group that holds the owner.
    Organisation,
    /// The repository is under the account's own name.
    Personal,
    /// The host's default.
    HostDefault,
    /// The only account on the host.
    OnlyAccount,
    /// Several accounts can see it: the person chooses.
    Choose(Vec<AccountId>),
    /// No account on the host.
    NoAccount,
}

/// One row: a repository and its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub repo: RepoRow,
    pub account: Option<AccountId>,
    pub decided: Decided,
}

impl Line {
    /// Whether the person has to act (a choice, or an account to add).
    #[must_use]
    pub fn needs_action(&self) -> bool {
        matches!(self.decided, Decided::Choose(_) | Decided::NoAccount)
    }
}

/// The counts of the summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    pub total: usize,
    /// Settled by the organisation, the owner's name, the host or its only account, or a probe.
    pub matched: usize,
    pub pinned: usize,
    pub need_choice: usize,
    pub no_account: usize,
}

/// The rows of the page, in order: what needs the person first, then the rest as given.
#[must_use]
pub fn lines(view: &MappingView) -> Vec<Line> {
    let mut all: Vec<Line> = view
        .repos
        .iter()
        .map(|repo| {
            let (account, decided) = match choose(&view.index, &repo.host, Some(&repo.path)) {
                Choice::Account { id, why } => {
                    let decided = match why {
                        Why::Pin(pattern) => Decided::Pin(pattern),
                        Why::Probe => Decided::Probe,
                        Why::Organisation => Decided::Organisation,
                        Why::Personal => Decided::Personal,
                        Why::HostDefault => Decided::HostDefault,
                        Why::OnlyAccount => Decided::OnlyAccount,
                    };
                    (Some(id), decided)
                }
                Choice::Ambiguous(ids) => (None, Decided::Choose(ids)),
                Choice::NoAccount => (None, Decided::NoAccount),
            };
            Line {
                repo: repo.clone(),
                account,
                decided,
            }
        })
        .collect();
    // A stable sort: the rows that need the person come first, the others keep their order.
    all.sort_by_key(|l| !l.needs_action());
    all
}

/// The counts over the rows.
#[must_use]
pub fn summary(rows: &[Line]) -> Summary {
    let mut out = Summary {
        total: rows.len(),
        ..Summary::default()
    };
    for line in rows {
        match line.decided {
            Decided::Pin(_) => out.pinned += 1,
            Decided::Choose(_) => out.need_choice += 1,
            Decided::NoAccount => out.no_account += 1,
            _ => out.matched += 1,
        }
    }
    out
}

impl MappingView {
    /// The rows that show now: the first ones, or all.
    #[must_use]
    pub fn shown(&self) -> (Vec<Line>, usize) {
        let all = lines(self);
        if self.show_all || all.len() <= SHOWN_AT_FIRST {
            return (all, 0);
        }
        let hidden = all.len() - SHOWN_AT_FIRST;
        (all.into_iter().take(SHOWN_AT_FIRST).collect(), hidden)
    }

    /// The login of an account, for the page.
    #[must_use]
    pub fn login(&self, id: &AccountId) -> String {
        self.index
            .get(id)
            .map_or_else(|| id.0.clone(), |a| a.login.clone())
    }

    /// The person chose `account` for every repository the rule `pattern` covers.
    ///
    /// # Errors
    ///
    /// What [`Index::add_pin`] says.
    pub fn pin(
        &mut self,
        pattern: &str,
        account: &AccountId,
    ) -> Result<(), azul_forge::error::ForgeError> {
        self.index.add_pin(pattern, account)
    }

    /// Takes a rule back. Returns whether it was there.
    pub fn unpin(&mut self, pattern: &str) -> bool {
        self.index.remove_pin(pattern)
    }
}

/// The sentence for how a row was decided.
#[must_use]
pub fn decided_text(decided: &Decided) -> String {
    match decided {
        Decided::Pin(_) => t("azforge-map-why-pin"),
        Decided::Probe => t("azforge-map-why-probe"),
        Decided::Organisation => t("azforge-map-why-organisation"),
        Decided::Personal => t("azforge-map-why-personal"),
        Decided::HostDefault => t("azforge-map-why-host-default"),
        Decided::OnlyAccount => t("azforge-map-why-only-account"),
        Decided::Choose(ids) => {
            t_args("azforge-map-why-choose", &[("count", Arg::from(ids.len()))])
        }
        Decided::NoAccount => t("azforge-map-why-none"),
    }
}

/// What the account drop-down of a row keeps.
struct AccountPick {
    bound: Bound,
    repo: RepoRow,
    /// `None` for the first entry, "Choose...".
    ids: Vec<Option<AccountId>>,
}

extern "C" fn on_account(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some(pick) = data.downcast_ref::<AccountPick>() else {
        return Update::DoNothing;
    };
    let Some(Some(id)) = pick.ids.get(index).cloned() else {
        return Update::DoNothing;
    };
    let mut target = pick
        .bound
        .data_for(Action::PinRule(pick.repo.owner_rule(), id));
    drop(pick);
    Bound::send(&mut target, &mut info)
}

fn account_cell(view: &MappingView, line: &Line, bound: &Bound) -> Dom {
    match (&line.account, &line.decided) {
        (Some(id), _) => {
            let login = view.login(id);
            let mut avatar = Avatar::create(AzString::from(initials(&login)));
            avatar.size = AvatarSize::Small;
            pieces::flex_row(
                "align-items: center;",
                vec![
                    avatar.dom(),
                    pieces::text(login).with_css("font-weight: bold; margin-left: 6px;"),
                ],
            )
        }
        (None, Decided::Choose(ids)) => {
            let mut labels = vec![AzString::from(t("azforge-map-choose"))];
            labels.extend(ids.iter().map(|id| AzString::from(view.login(id))));
            let mut choices: Vec<Option<AccountId>> = vec![None];
            choices.extend(ids.iter().cloned().map(Some));
            DropDown::create(StringVec::from_vec(labels))
                .with_selected(0)
                .with_on_choice_change(
                    RefAny::new(AccountPick {
                        bound: bound.clone(),
                        repo: line.repo.clone(),
                        ids: choices,
                    }),
                    on_account,
                )
                .dom()
        }
        _ => muted(t("azforge-map-no-account")),
    }
}

fn row_dom(view: &MappingView, line: &Line, wide: bool, bound: &Bound) -> Dom {
    let hot = line.needs_action();
    let decided_css = if hot {
        "color: #8a6d00;"
    } else {
        "color: system:secondary-text;"
    };
    let path = pieces::text(line.repo.path.clone()).with_css("font-family: monospace;");
    let host = muted(line.repo.host.clone());
    let who = account_cell(view, line, bound);
    let why = pieces::text(decided_text(&line.decided)).with_css(decided_css);
    if wide {
        pieces::flex_row(
            "padding: 8px 12px; border-bottom: 1px solid system:separator; align-items: center;",
            vec![
                Dom::create_div()
                    .with_css("width: 34%; min-width: 0px;")
                    .with_child(path),
                Dom::create_div().with_css("width: 18%;").with_child(host),
                Dom::create_div().with_css("width: 24%;").with_child(who),
                Dom::create_div().with_css("width: 24%;").with_child(why),
            ],
        )
    } else {
        pieces::column(
            "padding: 8px 12px; border-bottom: 1px solid system:separator;",
            vec![
                path,
                pieces::flex_row(
                    "align-items: center; margin-top: 4px; flex-wrap: wrap;",
                    vec![who, muted(format!("  {} - ", line.repo.host)), why],
                ),
            ],
        )
    }
}

fn header_row() -> Dom {
    let head = |key: &str, width: &str| {
        Dom::create_div()
            .with_css(format!("width: {width};"))
            .with_child(muted(t(key)).with_css("font-weight: bold; font-size: 12px;"))
    };
    pieces::flex_row(
        "padding: 6px 12px; border-bottom: 1px solid system:separator;",
        vec![
            head("azforge-map-col-repo", "34%"),
            head("azforge-map-col-host", "18%"),
            head("azforge-map-col-account", "24%"),
            head("azforge-map-col-decided", "24%"),
        ],
    )
}

fn summary_card(sum: Summary) -> Dom {
    let mut lines = vec![pieces::text(t_args(
        "azforge-map-summary",
        &[
            ("total", Arg::from(sum.total)),
            ("matched", Arg::from(sum.matched)),
            ("pinned", Arg::from(sum.pinned)),
        ],
    ))
    .with_css("display: block;")];
    lines.push(
        pieces::text(t_args(
            "azforge-map-needs",
            &[("count", Arg::from(sum.need_choice + sum.no_account))],
        ))
        .with_css("display: block; font-weight: bold;"),
    );
    pieces::column(
        "background: #e9f3ea; border: 1px solid #b9d6bd; border-radius: 8px; padding: 10px 14px; color: #2f4a33; margin-bottom: 14px;",
        lines,
    )
}

fn rules_dom(view: &MappingView, bound: &Bound) -> Dom {
    let mut parts = vec![pieces::text(t("azforge-map-rules"))
        .with_css("font-weight: bold; font-size: 16px; display: block; margin: 16px 0px 6px 0px;")];
    if view.index.pins.is_empty() {
        parts.push(muted(t("azforge-map-rules-none")).with_css("display: block;"));
    }
    for pin in &view.index.pins {
        parts.push(pieces::flex_row(
            &format!(
                "{} padding: 8px 12px; margin-bottom: 6px; align-items: center;",
                card_css()
            ),
            vec![
                pieces::text(pin.pattern.clone()).with_css("font-family: monospace; flex-grow: 1;"),
                muted(t("azforge-map-uses")).with_css("margin-right: 8px;"),
                pieces::text(view.login(&pin.account))
                    .with_css("font-weight: bold; margin-right: 16px;"),
                bound.clickable(
                    pieces::text(t("azforge-map-remove"))
                        .with_css("color: system:accent; font-weight: bold; cursor: pointer;"),
                    &t("azforge-map-remove"),
                    AccessibilityRole::PushButton,
                    Action::RemovePin(pin.pattern.clone()),
                ),
            ],
        ));
    }
    pieces::column("", parts)
}

fn how_card() -> Dom {
    static STEPS: [(&str, &str); 4] = [
        ("azforge-map-step-pin", "azforge-map-step-pin-body"),
        ("azforge-map-step-probe", "azforge-map-step-probe-body"),
        ("azforge-map-step-org", "azforge-map-step-org-body"),
        ("azforge-map-step-default", "azforge-map-step-default-body"),
    ];
    let mut parts = vec![pieces::text(t("azforge-map-how"))
        .with_css("font-weight: bold; font-size: 16px; display: block; margin-bottom: 8px;")];
    for (n, (title, body)) in STEPS.iter().enumerate() {
        parts.push(pieces::flex_row(
            "margin-bottom: 10px; align-items: flex-start;",
            vec![
                pieces::text((n + 1).to_string()).with_css(
                    "width: 20px; height: 20px; border-radius: 10px; background: #c8102e; color: white; \
                     font-size: 12px; font-weight: bold; text-align: center; margin-right: 10px; flex-shrink: 0;",
                ),
                pieces::column(
                    "min-width: 0px;",
                    vec![
                        pieces::text(t(title)).with_css("font-weight: bold; display: block;"),
                        muted(t(body)).with_css("display: block; font-size: 12px;"),
                    ],
                ),
            ],
        ));
    }
    parts.push(
        muted(t("azforge-map-terminal"))
            .with_css("display: block; font-size: 12px; margin-top: 4px;"),
    );
    pieces::column(&format!("{} padding: 14px 16px;", card_css()), parts)
}

/// The page.
#[must_use]
pub fn mapping_dom(view: &MappingView, wide: bool, bound: &Bound) -> Dom {
    let (rows, hidden) = view.shown();
    let sum = summary(&lines(view));
    let mut table: Vec<Dom> = Vec::new();
    if wide {
        table.push(header_row());
    }
    table.extend(rows.iter().map(|line| row_dom(view, line, wide, bound)));
    let mut list = vec![pieces::column(
        &format!("{} overflow: hidden;", card_css()),
        table,
    )];
    if hidden > 0 {
        list.push(bound.clickable(
            pieces::text(t_args("azforge-map-show-others", &[("count", Arg::from(hidden))]))
                .with_css("color: system:accent; font-weight: bold; display: block; margin: 10px 0px; cursor: pointer;"),
            &t("azforge-map-show-others"),
            AccessibilityRole::Link,
            Action::ToggleAllRepos,
        ));
    } else if view.show_all && lines(view).len() > SHOWN_AT_FIRST {
        list.push(bound.clickable(
            pieces::text(t("azforge-map-show-fewer"))
                .with_css("color: system:accent; font-weight: bold; display: block; margin: 10px 0px; cursor: pointer;"),
            &t("azforge-map-show-fewer"),
            AccessibilityRole::Link,
            Action::ToggleAllRepos,
        ));
    }
    list.push(rules_dom(view, bound));
    let main = pieces::column("flex-grow: 3; flex-basis: 0px; min-width: 0px;", {
        let mut v = vec![summary_card(sum)];
        v.extend(list);
        v
    });
    let side = Dom::create_div()
        .with_css("flex-grow: 1; flex-basis: 0px; min-width: 220px; margin-left: 16px;")
        .with_child(how_card());
    let title = pieces::text(t("azforge-map-title"))
        .with_css("font-size: 22px; font-weight: bold; display: block; margin-bottom: 12px;");
    let body = if wide {
        pieces::flex_row("align-items: flex-start;", vec![main, side])
    } else {
        pieces::column(
            "",
            vec![
                main,
                Dom::create_div()
                    .with_css("margin-top: 14px;")
                    .with_child(how_card()),
            ],
        )
    };
    pieces::column(
        if wide {
            "padding: 12px 16px;"
        } else {
            "padding: 8px 12px;"
        },
        vec![title, body],
    )
}

#[cfg(test)]
#[path = "mapping_test.rs"]
mod mapping_test;

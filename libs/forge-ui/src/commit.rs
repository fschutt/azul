//! One commit (picture 06): the message, who and when, the result of its checks, the parent and
//! the commit id, then every file it changed with its diff. A line number in a diff is the anchor
//! a review comment uses ([`azul_forge::diff`]).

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
use azul_forge::{
    error::ForgeError,
    model::{Check, CheckState},
    provider::{ChangedFile, CommitDetail, FileStatus, Provider, RepoPath},
};

use crate::{
    action::{Action, Bound},
    actions::state_icon,
    ago::ago_text,
    change::{counts_text, diff_dom},
    code::{card_css, initials, muted, notice, subject},
    commits::{author_of, check_summary},
    errors::error_text,
    loader::{part, source_after},
    strip::{strip_dom, Source},
};

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitView {
    pub source: Source,
    /// The commit asked for (as typed: a short id is fine).
    pub sha: String,
    pub detail: Option<CommitDetail>,
    pub checks: Vec<Check>,
    pub loading: bool,
    pub error: Option<ForgeError>,
}

/// What to ask for.
#[derive(Debug, Clone)]
pub struct CommitRequest {
    pub repo: RepoPath,
    pub sha: String,
    pub source: Source,
    pub now_ms: i64,
}

/// The commit with its files and the checks of its id. Blocking: a worker thread calls it. A commit
/// the host does not have is the page's error; a failed read of the checks is kept beside the commit.
#[must_use]
pub fn load_commit(provider: &mut dyn Provider, request: &CommitRequest) -> CommitView {
    let mut error: Option<ForgeError> = None;
    let detail = match provider.commit(&request.repo, &request.sha) {
        Ok(detail) => Some(detail),
        Err(e) => {
            error = Some(e);
            None
        }
    };
    let checks = match &detail {
        Some(d) => {
            part(provider.checks(&request.repo, &d.commit.sha), &mut error).unwrap_or_default()
        }
        None => Vec::new(),
    };
    CommitView {
        source: source_after(&request.source, request.now_ms, provider),
        sha: request.sha.clone(),
        detail,
        checks,
        loading: false,
        error,
    }
}

/// The lines of a message after the subject, without the blank line between: the body.
#[must_use]
pub fn body_of(message: &str) -> &str {
    message.split_once('\n').map_or("", |(_, rest)| rest.trim())
}

/// The additions and deletions over all files.
#[must_use]
pub fn totals(files: &[ChangedFile]) -> (u64, u64) {
    files.iter().fold((0, 0), |(a, d), f| {
        (a + u64::from(f.additions), d + u64::from(f.deletions))
    })
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// "6 checks passed", "2 checks failed", "3 checks running"; nothing when none ran.
#[must_use]
pub fn checks_line(checks: &[Check]) -> Option<(String, CheckState)> {
    let state = check_summary(checks)?;
    let count = |wanted: fn(CheckState) -> bool| checks.iter().filter(|c| wanted(c.state)).count();
    let (key, n) = match state {
        CheckState::Failure => (
            "azforge-commit-checks-failed",
            count(|s| {
                matches!(
                    s,
                    CheckState::Failure | CheckState::TimedOut | CheckState::ActionRequired
                )
            }),
        ),
        CheckState::InProgress => ("azforge-commit-checks-running", count(|s| !s.is_done())),
        _ => ("azforge-commit-checks-passed", checks.len()),
    };
    Some((t_args(key, &[("count", Arg::from(n))]), state))
}

fn file_card(file: &ChangedFile, now_ms: i64) -> Dom {
    let name = match &file.old_path {
        Some(old) if file.status == FileStatus::Renamed => t_args(
            "azforge-files-renamed",
            &[
                ("from", Arg::from(old.as_str())),
                ("to", Arg::from(file.path.as_str())),
            ],
        ),
        _ => file.path.clone(),
    };
    let header = pieces::flex_row(
        "padding: 8px 12px; background: #f1eee4; border-bottom: 1px solid system:separator;",
        vec![
            pieces::text(name).with_css("font-family: monospace; font-weight: bold; flex-grow: 1;"),
            muted(counts_text(file)).with_css("font-size: 12px;"),
        ],
    );
    Dom::create_div()
        .with_css(format!(
            "{} overflow: hidden; margin-bottom: 14px;",
            card_css()
        ))
        .with_child(header)
        .with_child(diff_dom(file, &[], now_ms))
}

/// The page.
#[must_use]
pub fn commit_dom(view: &CommitView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let mut page = vec![strip_dom(&view.source, now_ms)];
    if let Some(error) = &view.error {
        page.push(notice(&error_text(error), bound));
    }
    let back = Button::create(AzString::from(t("azforge-commit-back")))
        .with_on_click(bound.data_for(Action::OpenCommits), crate::action::on_click)
        .dom()
        .with_css("align-self: flex-start; margin: 10px 0px 4px 0px;");
    page.push(back);
    let Some(detail) = &view.detail else {
        let key = if view.loading {
            "azforge-loading"
        } else {
            "azforge-commit-missing"
        };
        page.push(muted(t(key)).with_css("display: block; padding: 16px;"));
        return pieces::column(
            if wide {
                "padding: 10px 16px;"
            } else {
                "padding: 8px 12px;"
            },
            page,
        );
    };
    let commit = &detail.commit;
    page.push(
        pieces::text(format!(
            "{} {}",
            t("azforge-commit-title"),
            short(&commit.sha)
        ))
        .with_css("font-size: 22px; font-weight: bold; display: block; margin: 6px 0px;"),
    );
    page.push(
        pieces::text(subject(&commit.message).to_string())
            .with_css("font-size: 17px; font-weight: bold; display: block;"),
    );
    let body = body_of(&commit.message);
    if !body.is_empty() {
        page.push(
            pieces::text(body.to_string())
                .with_css("display: block; white-space: pre-wrap; margin-top: 6px;"),
        );
    }

    let who = author_of(commit);
    let mut avatar = Avatar::create(AzString::from(initials(&who)));
    avatar.size = AvatarSize::Small;
    let mut meta: Vec<Dom> = vec![
        avatar.dom(),
        muted(t_args(
            "azforge-commit-authored",
            &[
                ("author", Arg::from(who.as_str())),
                ("when", Arg::from(ago_text(now_ms, commit.committed_at))),
            ],
        ))
        .with_css("margin: 0px 18px 0px 6px;"),
    ];
    if let Some((text, state)) = checks_line(&view.checks) {
        let (icon, color) = state_icon(state);
        meta.push(Dom::create_icon(AzString::from(icon)).with_css(format!(
            "font-size: 20px; color: {color}; margin-right: 6px;"
        )));
        meta.push(pieces::text(text).with_css("font-weight: bold;"));
    }
    meta.push(Dom::create_div().with_css("flex-grow: 1;"));
    for parent in &commit.parents {
        meta.push(bound.clickable(
            pieces::text(format!("{} {}", t("azforge-commit-parent"), short(parent))).with_css(
                "font-family: monospace; font-size: 12px; margin-left: 12px; cursor: pointer;",
            ),
            &t("azforge-commit-parent"),
            AccessibilityRole::Link,
            Action::OpenCommit(parent.clone()),
        ));
    }
    meta.push(
        pieces::text(format!("{} {}", t("azforge-commit-id"), short(&commit.sha)))
            .with_css("font-family: monospace; font-size: 12px; margin-left: 12px;"),
    );
    page.push(pieces::flex_row(
        "margin: 10px 0px; align-items: center; flex-wrap: wrap;",
        meta,
    ));
    page.push(
        Button::create(AzString::from(t("azforge-commits-browse")))
            .with_button_type(ButtonType::Primary)
            .with_on_click(
                bound.data_for(Action::BrowseAt(commit.sha.clone())),
                crate::action::on_click,
            )
            .dom()
            .with_css("align-self: flex-start; margin-bottom: 10px;"),
    );

    let (additions, deletions) = totals(&detail.files);
    page.push(
        pieces::text(t_args(
            "azforge-commit-summary",
            &[
                ("files", Arg::from(detail.files.len())),
                ("add", Arg::from(additions)),
                ("del", Arg::from(deletions)),
            ],
        ))
        .with_css("font-weight: bold; display: block; margin: 6px 0px 8px 0px;"),
    );
    let cards: Vec<Dom> = detail.files.iter().map(|f| file_card(f, now_ms)).collect();
    page.push(Dom::create_div().with_children(DomVec::from_vec(cards)));
    if detail.files_cut {
        page.push(
            muted(t_args(
                "azforge-files-cut",
                &[("count", Arg::from(detail.files.len()))],
            ))
            .with_css("display: block; padding: 8px 0px;"),
        );
    }
    pieces::column(
        if wide {
            "padding: 10px 16px;"
        } else {
            "padding: 8px 12px;"
        },
        page,
    )
}

#[cfg(test)]
#[path = "commit_test.rs"]
mod commit_test;

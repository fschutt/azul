//! Moving a repository's issues and pull requests into its own refs (picture 14): four steps,
//! Source, Check, Copy and Cut over. The Check step is the dry run: it names every kind of record,
//! counts them and prices the copy in requests, time and bytes, and nothing is written. The Copy
//! step runs the copy and reports it. The copy can run again until the cut-over day.
//!
//! The views own no state and start no thread. The app calls [`MigrateView::check`] and
//! [`MigrateView::run_copy`] on a worker and keeps the view; the hash function and the repository
//! the packs go to are the app's ([`azul_forge::migrate::copy`]).

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    drain::{DrainContext, DrainOptions},
    error::ForgeError,
    migrate::{copy, dry_run, CopyOutcome, DryRun},
    model::ForgeKind,
    ops::PackHasher,
    provider::{Provider, RepoPath},
    store::{ShardRepo, ShardStore},
};

use crate::{
    action::{Action, Bound},
    ago::ago_text,
    code::{card_css, muted, notice},
    errors::{error_text, SENTENCES},
    strip::{strip_dom, Source},
};

/// The most failed items the Copy step lists; the rest is a count.
pub const MAX_FAILED_SHOWN: usize = 20;
/// The most list pages the dry run reads.
pub const DRY_RUN_PAGES: usize = azul_forge::limits::MAX_PAGES;

/// The four steps of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MigrateStep {
    #[default]
    Source,
    Check,
    Copy,
    CutOver,
}

impl MigrateStep {
    /// Every step in the order of the row.
    pub const ALL: [MigrateStep; 4] = [
        MigrateStep::Source,
        MigrateStep::Check,
        MigrateStep::Copy,
        MigrateStep::CutOver,
    ];

    /// The key of the step's name.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            MigrateStep::Source => "azforge-migrate-step-source",
            MigrateStep::Check => "azforge-migrate-step-check",
            MigrateStep::Copy => "azforge-migrate-step-copy",
            MigrateStep::CutOver => "azforge-migrate-step-cutover",
        }
    }
}

/// What a copy did, as the Copy step shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopySummary {
    /// Items read and checked.
    pub items: usize,
    /// Records that were not in the repository before.
    pub created: usize,
    /// Items that could not be copied: the forge's name for the item and the code of the reason.
    pub failed: Vec<(String, &'static str)>,
    pub failed_total: usize,
    /// What stopped the run (the hourly quota, a lost connection); the next run goes on from there.
    pub stopped: Option<ForgeError>,
    /// Files written to the repository, and the people saved.
    pub written: usize,
    pub people: usize,
    /// The time the state was saved, UTC milliseconds.
    pub at_ms: i64,
}

impl CopySummary {
    /// The summary of a finished copy.
    #[must_use]
    pub fn of(outcome: &CopyOutcome, at_ms: i64) -> CopySummary {
        let failed: Vec<(String, &'static str)> = outcome
            .run
            .issues
            .failed
            .iter()
            .chain(outcome.run.changes.failed.iter())
            .map(|f| (f.key.clone(), f.code))
            .collect();
        CopySummary {
            items: outcome.items(),
            created: outcome.created(),
            failed_total: failed.len(),
            failed: failed.into_iter().take(MAX_FAILED_SHOWN).collect(),
            stopped: outcome.stopped().cloned(),
            written: outcome.written.written,
            people: outcome.people_written,
            at_ms,
        }
    }
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MigrateView {
    /// The line at the top: where the data comes from.
    pub source: Source,
    pub forge: ForgeKind,
    pub host: String,
    /// The account that reads.
    pub login: String,
    pub repo: RepoPath,
    pub step: MigrateStep,
    pub dry: Option<DryRun>,
    pub copied: Option<CopySummary>,
    /// Why the dry run or the copy could not go on.
    pub error: Option<ForgeError>,
    /// A copy that stopped because the repository would not take the packs: the store's code.
    pub store_failed: Option<&'static str>,
}

impl MigrateView {
    /// The page before anything was read.
    #[must_use]
    pub fn new(source: Source, forge: ForgeKind, host: &str, login: &str, repo: RepoPath) -> Self {
        MigrateView {
            source,
            forge,
            host: host.to_string(),
            login: login.to_string(),
            repo,
            step: MigrateStep::Source,
            dry: None,
            copied: None,
            error: None,
            store_failed: None,
        }
    }

    fn context(&self) -> DrainContext {
        DrainContext::new(self.forge, &self.host, self.repo.clone())
    }

    /// The dry run: reads the lists, writes nothing. Blocking: a worker thread calls it.
    pub fn check(&mut self, provider: &mut dyn Provider, now_ms: i64) {
        self.step = MigrateStep::Check;
        self.error = None;
        match dry_run(provider, &self.context(), DRY_RUN_PAGES, now_ms) {
            Ok(run) => self.dry = Some(run),
            Err(e) => {
                self.dry = None;
                self.error = Some(e);
            }
        }
    }

    /// The copy into `store`. Blocking: a worker thread calls it. The packs of a run that a limit
    /// stopped are kept; the next run goes on.
    pub fn run_copy<R: ShardRepo>(
        &mut self,
        provider: &mut dyn Provider,
        store: &mut ShardStore<R>,
        hasher: &dyn PackHasher,
        now_ms: i64,
    ) {
        self.step = MigrateStep::Copy;
        self.error = None;
        self.store_failed = None;
        let at = u64::try_from(now_ms).unwrap_or(0);
        match copy(
            provider,
            &self.context(),
            store,
            hasher,
            &DrainOptions::default(),
            at,
        ) {
            Ok(outcome) => {
                self.error = outcome.stopped().cloned();
                self.copied = Some(CopySummary::of(&outcome, now_ms));
            }
            Err(e) => self.store_failed = Some(e.code()),
        }
    }
}

/// Bytes as `8.4 MB`. The units are the same in every language.
#[must_use]
pub fn size_text(bytes: u64) -> String {
    static UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut whole = bytes;
    let mut rest = 0;
    let mut unit = 0;
    while whole >= 1024 && unit < UNITS.len() - 1 {
        rest = whole % 1024;
        whole /= 1024;
        unit += 1;
    }
    if unit == 0 {
        format!("{whole} {}", UNITS[0])
    } else {
        format!("{whole}.{} {}", rest * 10 / 1024, UNITS[unit])
    }
}

/// Seconds as `15 min` or `2 h`: the unit that reads best, rounded up.
#[must_use]
pub fn time_text(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60).max(1);
    if minutes <= 90 {
        t_args("azforge-migrate-minutes", &[("count", Arg::from(minutes))])
    } else {
        t_args(
            "azforge-migrate-hours",
            &[("count", Arg::from(minutes.div_ceil(60)))],
        )
    }
}

fn step_row(view: &MigrateView, bound: &Bound) -> Dom {
    let pills: Vec<Dom> = MigrateStep::ALL
        .iter()
        .enumerate()
        .map(|(i, step)| {
            let on = *step == view.step;
            let css = if on {
                "padding: 8px 16px; margin-right: 8px; margin-bottom: 6px; border-radius: 8px; font-weight: bold; background: system:accent; color: system:selection-text;"
            } else {
                "padding: 8px 16px; margin-right: 8px; margin-bottom: 6px; border-radius: 8px; border: 1px solid system:separator; cursor: pointer;"
            };
            let name = format!("{} {}", i + 1, t(step.key()));
            bound.clickable(
                pieces::text(name.clone()).with_css(css),
                &name,
                AccessibilityRole::PageTab,
                Action::SetMigrateStep(*step),
            )
        })
        .collect();
    pieces::flex_row("flex-wrap: wrap; margin: 12px 0px;", pills)
}

fn primary(key: &str, action: Action, bound: &Bound) -> Dom {
    Button::create(AzString::from(t(key)))
        .with_button_type(ButtonType::Primary)
        .with_on_click(bound.data_for(action), crate::action::on_click)
        .dom()
}

fn plain(key: &str, action: Action, bound: &Bound) -> Dom {
    Button::create(AzString::from(t(key)))
        .with_on_click(bound.data_for(action), crate::action::on_click)
        .dom()
}

fn card(title: &str, children: Vec<Dom>) -> Dom {
    let mut all = vec![pieces::text(title.to_string())
        .with_css("font-weight: bold; font-size: 16px; display: block; margin-bottom: 6px;")];
    all.extend(children);
    pieces::column(
        &format!("{} padding: 14px 16px; margin-bottom: 14px;", card_css()),
        all,
    )
}

/// One line of the dry-run table.
fn count_row(label: String, number: String, detail: String, cost: String, wide: bool) -> Dom {
    let line = |text: String, css: &str| pieces::text(text).with_css(css);
    if wide {
        pieces::flex_row(
            "padding: 7px 0px; border-bottom: 1px solid system:separator; align-items: center;",
            vec![
                line(label, "font-weight: bold; width: 170px; flex-shrink: 0;"),
                line(
                    number,
                    "font-family: monospace; width: 90px; text-align: right; flex-shrink: 0;",
                ),
                muted(detail).with_css("flex-grow: 1; margin-left: 16px;"),
                muted(cost).with_css("flex-shrink: 0; margin-left: 12px;"),
            ],
        )
    } else {
        pieces::column(
            "padding: 7px 0px; border-bottom: 1px solid system:separator;",
            vec![
                pieces::flex_row(
                    "",
                    vec![
                        line(label, "font-weight: bold; flex-grow: 1;"),
                        line(number, "font-family: monospace;"),
                    ],
                ),
                muted(format!("{detail} - {cost}")).with_css("font-size: 12px;"),
            ],
        )
    }
}

/// The sentence of a failure's code: the forge's own codes have one, any other shows its code.
fn why(code: &str) -> String {
    SENTENCES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or_else(|| code.to_string(), |(_, key)| t(key))
}

fn requests(n: u64) -> String {
    t_args("azforge-migrate-requests", &[("count", Arg::from(n))])
}

/// The rows of the dry run.
fn rows(run: &DryRun, host: &str, wide: bool) -> Vec<Dom> {
    let pages = |n: u64| n.div_ceil(100).max(1);
    let same = t("azforge-migrate-same-calls");
    let issue_pages = if run.issues.total == 0 {
        0
    } else {
        pages(run.issues.total)
    };
    let change_pages = if run.changes.total == 0 {
        0
    } else {
        pages(run.changes.total)
    };
    let comment_calls = run
        .survey
        .with_comments
        .max(run.survey.comments.div_ceil(100));
    let n = |v: u64| v.to_string();
    vec![
        count_row(
            t("azforge-migrate-issues"),
            n(run.issues.total),
            t_args(
                "azforge-migrate-state-issue",
                &[
                    ("open", Arg::from(run.issues.open)),
                    ("closed", Arg::from(run.issues.closed)),
                ],
            ),
            requests(issue_pages),
            wide,
        ),
        count_row(
            t("azforge-migrate-changes"),
            n(run.changes.total),
            t_args(
                "azforge-migrate-state-change",
                &[
                    ("open", Arg::from(run.changes.open)),
                    ("merged", Arg::from(run.changes.merged)),
                    ("closed", Arg::from(run.changes.closed)),
                ],
            ),
            requests(change_pages + 3 * run.changes.total),
            wide,
        ),
        count_row(
            t("azforge-migrate-comments"),
            n(run.survey.comments),
            t("azforge-migrate-on-both"),
            requests(comment_calls),
            wide,
        ),
        count_row(
            t("azforge-migrate-threads"),
            String::from("-"),
            t("azforge-migrate-threads-note"),
            t("azforge-migrate-in-change-calls"),
            wide,
        ),
        count_row(
            t("azforge-migrate-reactions"),
            n(run.reactions),
            t("azforge-migrate-reactions-note"),
            same.clone(),
            wide,
        ),
        count_row(
            t("azforge-migrate-labels"),
            format!("{} + {}", run.labels, run.milestones),
            t("azforge-migrate-labels-note"),
            same,
            wide,
        ),
        count_row(
            t("azforge-migrate-people"),
            n(run.people),
            t("azforge-migrate-people-note"),
            t("azforge-migrate-in-item-calls"),
            wide,
        ),
        count_row(
            t("azforge-migrate-releases"),
            n(run.releases),
            t_args(
                "azforge-migrate-releases-note",
                &[
                    ("files", Arg::from(run.release_files)),
                    ("size", Arg::from(size_text(run.release_bytes))),
                ],
            ),
            t_args("azforge-migrate-stay-on", &[("host", Arg::from(host))]),
            wide,
        ),
        count_row(
            t("azforge-migrate-uploads"),
            n(run.attachments),
            t("azforge-migrate-uploads-note"),
            t_args("azforge-migrate-stay-on", &[("host", Arg::from(host))]),
            wide,
        ),
    ]
}

fn total_line(run: &DryRun) -> Vec<Dom> {
    let cost = &run.estimate;
    let mut lines = vec![pieces::text(t_args(
        "azforge-migrate-total",
        &[
            ("requests", Arg::from(cost.requests)),
            ("time", Arg::from(time_text(cost.seconds))),
            ("size", Arg::from(size_text(cost.bytes))),
        ],
    ))
    .with_css("font-weight: bold; display: block; margin-top: 8px;")];
    if cost.over_quota {
        lines.push(
            muted(t_args(
                "azforge-migrate-over-quota",
                &[("left", Arg::from(run.rate.remaining.unwrap_or(0)))],
            ))
            .with_css("display: block; margin-top: 4px;"),
        );
    }
    lines
}

fn rules_card(host: &str) -> Dom {
    let items = [
        ("azforge-migrate-rule-repeat", None),
        ("azforge-migrate-rule-numbers", None),
        ("azforge-migrate-rule-people", None),
        ("azforge-migrate-rule-links", Some(host)),
        ("azforge-migrate-rule-reactions", None),
    ];
    let lines: Vec<Dom> = items
        .iter()
        .map(|(key, host)| {
            let text = match host {
                Some(host) => t_args(key, &[("host", Arg::from(*host))]),
                None => t(key),
            };
            pieces::text(text).with_css("display: block; margin: 4px 0px;")
        })
        .collect();
    card(&t("azforge-migrate-how"), lines)
}

fn source_step(view: &MigrateView, bound: &Bound) -> Dom {
    let from = t_args(
        "azforge-migrate-from",
        &[
            ("host", Arg::from(view.host.as_str())),
            ("repo", Arg::from(view.repo.full())),
            ("login", Arg::from(view.login.as_str())),
        ],
    );
    pieces::column(
        "",
        vec![
            card(
                &t("azforge-migrate-source-title"),
                vec![
                    pieces::text(from).with_css("display: block;"),
                    muted(t("azforge-migrate-source-note"))
                        .with_css("display: block; margin-top: 6px;"),
                ],
            ),
            primary(
                "azforge-migrate-check-go",
                Action::SetMigrateStep(MigrateStep::Check),
                bound,
            )
            .with_css("align-self: flex-start;"),
        ],
    )
}

fn check_step(view: &MigrateView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let Some(run) = &view.dry else {
        let mut parts = Vec::new();
        if let Some(error) = &view.error {
            parts.push(notice(&error_text(error), bound));
        } else {
            parts.push(muted(t("azforge-loading")).with_css("display: block; padding: 12px;"));
        }
        return pieces::column("", parts);
    };
    let mut head = vec![muted(t_args(
        "azforge-migrate-read",
        &[
            ("host", Arg::from(view.host.as_str())),
            ("repo", Arg::from(view.repo.full())),
            ("login", Arg::from(view.login.as_str())),
            ("when", Arg::from(ago_text(now_ms, run.read_at_ms))),
        ],
    ))
    .with_css("display: block; margin-bottom: 4px;")];
    if let (Some(left), Some(limit)) = (run.rate.remaining, run.rate.limit) {
        head.push(
            muted(t_args(
                "azforge-migrate-quota",
                &[("left", Arg::from(left)), ("limit", Arg::from(limit))],
            ))
            .with_css("display: block; margin-bottom: 6px;"),
        );
    }
    let mut table = head;
    table.extend(rows(run, &view.host, wide));
    table.extend(total_line(run));
    if !run.notes.is_empty() {
        table.push(
            muted(t("azforge-migrate-cut-pages")).with_css("display: block; margin-top: 6px;"),
        );
    }
    let left = card(&t("azforge-migrate-dry-title"), table);
    let right = pieces::column(
        "",
        vec![
            rules_card(&view.host),
            primary("azforge-migrate-start", Action::StartCopy, bound)
                .with_css("align-self: flex-start;"),
        ],
    );
    if wide {
        pieces::flex_row(
            "align-items: flex-start;",
            vec![
                Dom::create_div()
                    .with_css("flex-grow: 3; flex-basis: 0px; margin-right: 16px; min-width: 0px;")
                    .with_child(left),
                Dom::create_div()
                    .with_css("flex-grow: 2; flex-basis: 0px; min-width: 0px;")
                    .with_child(right),
            ],
        )
    } else {
        pieces::column("", vec![left, right])
    }
}

fn copy_step(view: &MigrateView, now_ms: i64, bound: &Bound) -> Dom {
    let mut parts: Vec<Dom> = Vec::new();
    if view.store_failed.is_some() {
        parts.push(notice(&t("azforge-migrate-store-failed"), bound));
    }
    let Some(done) = &view.copied else {
        parts.push(card(
            &t("azforge-migrate-copy-title"),
            vec![muted(t("azforge-migrate-copy-none")).with_css("display: block;")],
        ));
        parts.push(
            primary("azforge-migrate-start", Action::StartCopy, bound)
                .with_css("align-self: flex-start;"),
        );
        return pieces::column("", parts);
    };
    let headline = if done.stopped.is_some() {
        "azforge-migrate-copy-stopped"
    } else {
        "azforge-migrate-copy-done"
    };
    let mut lines = vec![
        pieces::text(t_args(
            "azforge-migrate-copy-counts",
            &[
                ("items", Arg::from(done.items)),
                ("created", Arg::from(done.created)),
            ],
        ))
        .with_css("display: block; margin: 3px 0px;"),
        pieces::text(t_args(
            "azforge-migrate-copy-written",
            &[
                ("files", Arg::from(done.written)),
                ("people", Arg::from(done.people)),
            ],
        ))
        .with_css("display: block; margin: 3px 0px;"),
        muted(t_args(
            "azforge-migrate-copy-saved",
            &[("when", Arg::from(ago_text(now_ms, done.at_ms)))],
        ))
        .with_css("display: block; margin: 3px 0px;"),
    ];
    if let Some(error) = &done.stopped {
        lines.push(notice(&error_text(error), bound).with_css("margin-bottom: 4px;"));
        lines.push(
            muted(t("azforge-migrate-copy-goes-on")).with_css("display: block; margin: 3px 0px;"),
        );
    }
    if done.failed_total > 0 {
        lines.push(
            pieces::text(t_args(
                "azforge-migrate-failed",
                &[("count", Arg::from(done.failed_total))],
            ))
            .with_css("display: block; margin-top: 8px; font-weight: bold;"),
        );
        for (key, code) in &done.failed {
            lines.push(
                muted(format!("{key}: {}", why(code)))
                    .with_css("display: block; font-family: monospace; font-size: 12px;"),
            );
        }
        if done.failed_total > done.failed.len() {
            lines.push(muted(t_args(
                "azforge-migrate-failed-more",
                &[("count", Arg::from(done.failed_total - done.failed.len()))],
            )));
        }
    }
    parts.push(card(&t(headline), lines));
    parts.push(pieces::flex_row(
        "",
        vec![
            plain("azforge-migrate-again", Action::StartCopy, bound).with_css("margin-right: 8px;"),
            primary(
                "azforge-migrate-cutover-go",
                Action::SetMigrateStep(MigrateStep::CutOver),
                bound,
            ),
        ],
    ));
    pieces::column("", parts)
}

fn cutover_step(view: &MigrateView, now_ms: i64) -> Dom {
    let drained = view.copied.as_ref().map(|c| c.at_ms);
    let offline = Source::Offline {
        host: view.host.clone(),
        drained_ms: drained,
    };
    let body = vec![
        pieces::text(t("azforge-migrate-cut-lists"))
            .with_css("display: block; margin-bottom: 8px;"),
        strip_dom(&offline, now_ms),
        pieces::text(t("azforge-migrate-cut-push"))
            .with_css("display: block; margin-top: 12px; font-family: monospace; font-size: 12px;"),
        muted(t("azforge-migrate-cut-keep")).with_css("display: block; margin-top: 8px;"),
    ];
    pieces::column(
        "background: #e9e3f4; border: 1px solid #c2b4de; border-radius: 8px; padding: 14px 16px; color: #4a3770;",
        std::iter::once(
            pieces::text(t("azforge-migrate-cut-title"))
                .with_css("font-weight: bold; font-size: 16px; display: block; margin-bottom: 6px;"),
        )
        .chain(body)
        .collect(),
    )
}

/// The page.
#[must_use]
pub fn migrate_dom(view: &MigrateView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let mut page = vec![strip_dom(&view.source, now_ms)];
    if let Some(error) = &view.error {
        if view.step != MigrateStep::Check {
            page.push(notice(&error_text(error), bound));
        }
    }
    page.push(
        pieces::text(t_args(
            "azforge-migrate-title",
            &[("repo", Arg::from(view.repo.full()))],
        ))
        .with_css("font-size: 22px; font-weight: bold; display: block; margin-top: 12px;"),
    );
    page.push(muted(t("azforge-migrate-intro")).with_css("display: block; margin-top: 4px;"));
    page.push(step_row(view, bound));
    page.push(match view.step {
        MigrateStep::Source => source_step(view, bound),
        MigrateStep::Check => check_step(view, now_ms, wide, bound),
        MigrateStep::Copy => copy_step(view, now_ms, bound),
        MigrateStep::CutOver => cutover_step(view, now_ms),
    });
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
#[path = "migrate_test.rs"]
mod migrate_test;

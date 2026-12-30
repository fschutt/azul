//! The pages: each renders the documents of its slots (`AzCtl::slots`) and offers its actions.
//!
//! Every page has the same frame ([`page`]): its title, when its data came and Refresh; the
//! outcome of the last action on it; the progress of its long commands (with Cancel); the error
//! of a slot whose fetch failed (over the data it still holds); then its body.

use azul::{prelude::*, shells::ShellEmptyState, widgets::Popover};
use azul_appkit::ui as kit;

use crate::{
    format,
    forms::{Field, Toggle},
    ids,
    l10n::{span, t, t_args, t_label, tr, Arg},
    local,
    look,
    model::{
        self, AuthorityDoc, AuthorityRequest, AuthorityShowDoc, BlockStatus, Body, CapacityDoc,
        CashShowDoc,
        DevKeysDoc, DiskStatusDoc, DisksDoc, Document, ImageRow, ImagesDoc,
        IncidentDriveDoc, LocateDiskDoc, LocateDoc,
        IncidentListDoc, LinkListDoc, LogEvent, NetDoc, PaymentShowDoc, PaymentsDoc, Probe,
        ReportShowDoc, ReportsDoc, RolloutStatusDoc, SecretsStatusDoc, SelfTestDoc, SpeedDoc,
        TestDrive,
    },
    pages::{place, Page, DISK_FILTERS, DISK_VIEWS, LOG_LEVELS, LOG_SINCE},
    RowAct,
    ui::{
        self, badge, button, card, card_row, card_with, data_table, div, facts, field,
        form_row, hrow, icon_button, or_dash, para, primary, quiet, segmented, table, text, toggle,
        unable, vcol, Row, Tone,
    },
    Act, AzCtl, Seg,
};

/// What a node's repair cell on the Overview says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    /// Nothing to rebuild.
    Nothing,
    /// Pieces repair can rebuild.
    Pieces(i64),
    /// Placement groups short of shards.
    Groups(i64),
    /// The node could not say (the wire's -1, `MISSING_UNKNOWN` of azlin-proto: it could not read
    /// its metadata, or did not report): that is not "nothing to repair" (K5-2).
    Unknown,
}

/// The repair cell from a node's two counts: what is known to be rebuilding first, else a count
/// that is negative (unread) is unknown, else the groups, else nothing.
#[must_use]
pub fn repair_of(missing_pieces: i64, pg_short_groups: i64) -> Repair {
    if missing_pieces > 0 {
        Repair::Pieces(missing_pieces)
    } else if missing_pieces < 0 || pg_short_groups < 0 {
        Repair::Unknown
    } else if pg_short_groups > 0 {
        Repair::Groups(pg_short_groups)
    } else {
        Repair::Nothing
    }
}

// ==== The frame ====

/// The slot whose arrival time the page's head shows.
fn main_slot(page: Page, s: &AzCtl) -> Option<String> {
    page.fetches(&s.filters).into_iter().next().map(|f| f.key)
}

/// "fetched 05:06:40 UTC", "fetching…": when the page's data came, or that it is on its way;
/// nothing before any came (a header says no "no data"). The time is the one fact that stays
/// true: a relative "12 s ago" was worked out when the window was built, and nothing rebuilds an
/// idle window, so it stayed on screen for hours (A1-7).
fn fetched_words(s: &AzCtl, key: Option<&str>) -> Option<String> {
    let slot = s.slots.get(key?)?;
    let when = slot
        .fetched_at
        .map(|at| t_args("azctl-frame-fetched", &[("time", Arg::from(format::utc_time(at)))]));
    match (slot.running.is_some(), when) {
        (true, Some(w)) => Some(t_args("azctl-frame-fetched-again", &[("fetched", Arg::from(w))])),
        (true, None) => Some(t("azctl-frame-fetching")),
        (false, w) => w,
    }
}

/// "checked 15:00:03 UTC": when the result of the check in slot `key` arrived. A check the
/// operator starts (the health check, the network checks, the speed and self-test) is never
/// fetched by a refresh, so the page header's time says nothing about it: a green verdict from
/// the morning stood under a header that read "3 s ago" (A1-7). None before any result came.
#[must_use]
pub fn checked_words(s: &AzCtl, key: &str) -> Option<String> {
    let at = s.slots.get(key)?.fetched_at?;
    Some(t_args("azctl-frame-checked", &[("time", Arg::from(format::utc_time(at)))]))
}

/// "8 of 9" in the window's language ("8 von 9").
#[must_use]
pub fn of_words(a: impl std::fmt::Display, b: impl std::fmt::Display) -> String {
    t_args("azctl-word-of", &[("a", Arg::from(a.to_string())), ("b", Arg::from(b.to_string()))])
}

/// The page's head: its title, when its data came, Refresh.
fn head(s: &AzCtl, app: &RefAny) -> Dom {
    let key = main_slot(s.page, s);
    let mut children = vec![para(tr(s.page.title()), look::PAGE_TITLE).with_id(ids::id(ids::PAGE_TITLE))];
    // a sub-page: its name after the page's
    if let Some(section) = s.page.sections().get(s.filters.section(s.page)) {
        children.push(para(tr(section.title), look::PAGE_SUBTITLE));
    }
    // the one status fact a header carries: when the data came (nothing before any came)
    if let Some(words) = fetched_words(s, key.as_deref()) {
        children.push(quiet(words).with_id(ids::id(ids::FETCHED)));
    }
    children.push(ui::spacer());
    if s.is_live() {
        children.push(badge(tr("azctl-sidebar-live"), Tone::Bad).with_css("margin-right: 8px;"));
    }
    if key.is_some() {
        children.push(icon_button("azctl-frame-refresh", "refresh", ids::REFRESH, app, Act::Refresh));
    }
    // the window's controls lie over the top right of the page: the head ends before them (the page's own
    // padding, 16 px, already counts)
    let clear = (s.title_right - 16.0).max(0.0);
    hrow(&format!("{} padding-right: {clear}px;", look::PAGE_HEAD), children)
}

/// The page pane.
#[must_use]
/// The shell's content: the page, and beside it the runbook being worked down (on every page
/// but Runbooks itself, which shows it in full).
pub fn content(s: &AzCtl, app: &RefAny) -> Dom {
    let pane = page(s, app);
    match &s.runbook {
        Some(run) if s.page != Page::Runbooks => hrow(
            "flex-grow: 1; min-width: 0px; min-height: 0px; width: 100%; height: 100%;",
            vec![
                pane,
                div(look::RUNBOOK_RAIL)
                    .with_id(ids::id("runbook-rail"))
                    .with_child(runbook_steps(app, run, "rail")),
            ],
        ),
        _ => pane,
    }
}

/// The steps of the runbook being worked down: a tick per step, Go to the page it names, the
/// progress and Close. `prefix` keeps the page's and the column's ids apart.
fn runbook_steps(app: &RefAny, run: &crate::RunbookRun, prefix: &str) -> Dom {
    let Some(book) = crate::runbooks::ALL.get(run.id) else {
        return vcol("", Vec::new());
    };
    let all = run.done.len();
    let ticked = run.ticked();
    let mut col = vcol("min-width: 0px;", Vec::new());
    col.add_child(hrow(
        "gap: 8px; align-items: center; flex-wrap: wrap; padding-bottom: 6px;",
        vec![
            para(tr(book.title), "font-weight: 700; font-size: 14px; flex-grow: 1; min-width: 0px;"),
            badge(
                t_args("azctl-runbooks-progress", &[("done", Arg::from(ticked)), ("all", Arg::from(all))]),
                if ticked == all { Tone::Ok } else { Tone::Muted },
            ),
            button("azctl-runbooks-close", &format!("{prefix}-close"), app, Act::RunbookClose),
        ],
    ));
    col.add_child(quiet(tr(book.when)));
    for (i, st) in book.steps.iter().enumerate() {
        let done = run.done.get(i).copied().unwrap_or(false);
        let mut row = hrow(
            look::RUNBOOK_STEP,
            vec![
                button(
                    if done { "azctl-runbooks-undo" } else { "azctl-runbooks-done" },
                    &format!("{prefix}-step-{i}"),
                    app,
                    Act::RunbookStep(i),
                ),
                para(
                    t_args("azctl-runbooks-step", &[("n", Arg::from(i + 1)), ("words", Arg::from(t(st.words)))]),
                    if done { look::RUNBOOK_WORDS_DONE } else { look::RUNBOOK_WORDS },
                ),
            ],
        );
        if st.go.is_some() {
            row.add_child(button("azctl-runbooks-go", &format!("{prefix}-go-{i}"), app, Act::RunbookGo(i)));
        }
        col.add_child(row);
    }
    col
}

/// An image's state in a tone: active green, verified amber (one step from active), the rest
/// grey.
fn image_tone(state: &str) -> Tone {
    match state {
        "active" => Tone::Ok,
        "verified" => Tone::Warn,
        _ => Tone::Muted,
    }
}

/// The Images page: the images per line and version, the one being prepared, the profiles, the
/// release key and the approvers (`image list`, `profile list`, `release key status`,
/// `approvers list`). The GUI starts every step and shows the prompt's outcome; it never holds
/// key material and never activates on its own.
fn images(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::IMAGES));
    match s.filters.section(Page::Images) {
        place::IMAGES_PROFILES => profiles_page(&mut col, s, app),
        place::IMAGES_KEYS => keys_page(&mut col, s, app),
        _ => images_page(&mut col, s, app),
    }
    col
}

fn when_or_dash(at: Option<i64>) -> String {
    at.map_or_else(|| "-".to_string(), format::utc)
}

/// The images and the one being prepared.
fn images_page(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let doc = slot(s, app, "images", "azctl-images-slot", col);
    let Some(Body::Images(d)) = doc.map(|d| &d.body) else {
        col.add_child(pending(s, "images", "azctl-images-slot"));
        return;
    };
    prepared_card(col, s, app, d);
    let rows = d
        .images
        .iter()
        .enumerate()
        .map(|(i, img)| image_row(s, app, i, img))
        .collect();
    let active = d.images.iter().filter(|i| i.state == "active").count();
    col.add_child(ui::card_help(
        "azctl-images-list",
        "azctl-images-list-tip",
        vec![
            badge(t_args("azctl-images-active-count", &[("n", Arg::from(active))]), Tone::Ok),
            button("azctl-images-gc", ids::IMAGE_GC, app, Act::PlanImageGc),
        ],
        table(
            "images-table",
            &[
                ("azctl-images-col-line", 14.0),
                ("azctl-images-col-version", 7.0),
                ("azctl-images-col-arch", 6.0),
                ("azctl-images-col-profiles", 16.0),
                ("azctl-overview-col-state", 9.0),
                ("azctl-images-col-kernel", 8.0),
                ("azctl-images-col-key", 9.0),
                ("azctl-images-col-approvals", 8.0),
                ("azctl-images-col-when", 12.0),
                ("", 10.0),
            ],
            rows,
            app,
        ),
    ));
    col.add_child(form_row(vec![
        field(
            "azctl-images-approval",
            Field::ImageApproval,
            s,
            app,
            ids::IMAGE_APPROVAL,
            "",
            320.0,
        ),
        button(
            "azctl-lt-browse",
            "image-approval-browse",
            app,
            Act::Browse {
                field: Field::ImageApproval,
                folder: false,
            },
        ),
        ui::info("azctl-images-approval-tip"),
    ]));
}

/// One image's row: its facts, and the button of its next step (Verify, Activate, Roll out,
/// Retire), also in its menu.
fn image_row(_s: &AzCtl, app: &RefAny, i: usize, img: &ImageRow) -> Row {
    let (slug, version) = (img.image_slug.clone(), img.version.clone());
    // the next step: its words, the id's word, the act
    let next: Option<(&str, &str, Act)> = match img.state.as_str() {
        "uploaded" => Some((
            "azctl-images-verify",
            "verify",
            Act::ImageVerify {
                slug: slug.clone(),
                version: version.clone(),
            },
        )),
        "verified" => Some((
            "azctl-images-activate",
            "activate",
            Act::PlanImageActivate {
                slug: slug.clone(),
                version: version.clone(),
            },
        )),
        "active" => Some(("azctl-images-roll-out", "roll-out", Act::ImageRollout(version.clone()))),
        _ => None,
    };
    let when = match img.state.as_str() {
        "active" => img.activated_at,
        "verified" => img.verified_at,
        "retired" => img.retired_at,
        _ => img.uploaded_at,
    };
    let mut menu: Vec<(String, Act)> = Vec::new();
    if let Some((label, _, act)) = &next {
        menu.push((t(label), act.clone()));
    }
    if img.state == "active" || img.state == "verified" {
        menu.push((
            t("azctl-images-retire"),
            Act::PlanImageRetire {
                slug: slug.clone(),
                version: version.clone(),
            },
        ));
    }
    let action = match next {
        Some((label, word, act)) => {
            let stem = format!("image-{word}-{i}");
            if word == "activate" {
                primary(label, &stem, app, act)
            } else {
                button(label, &stem, app, act)
            }
        }
        None => text(String::new()),
    };
    let approvals = t_args("azctl-images-approvals-n", &[("n", Arg::from(img.approvals))]);
    Row {
        label: format!("{} {} {}", img.image_slug, img.version, img.state),
        cells: vec![
            text(img.image_slug.clone()),
            text(img.version.clone()),
            text(format!("{} {}", img.arch, img.cpu_baseline)),
            text(img.profiles.join(", ")),
            badge(crate::plain::image_state(&img.state), image_tone(&img.state)),
            text(format::bytes(img.kernel_size)),
            text(img.uploaded_by.clone()),
            text(approvals.clone()),
            text(when_or_dash(when)),
            action,
        ],
        pick: None,
        picked: false,
        values: vec![
            img.image_slug.clone(),
            img.version.clone(),
            format!("{} {}", img.arch, img.cpu_baseline),
            img.profiles.join(", "),
            img.state.clone(),
            format::bytes(img.kernel_size),
            img.uploaded_by.clone(),
            approvals,
            when_or_dash(when),
        ],
        menu,
    }
}

/// The image being prepared on this computer: import from CI, reproduce, sign, upload - each
/// step a button once the one before it is done.
fn prepared_card(col: &mut Dom, s: &AzCtl, app: &RefAny, d: &ImagesDoc) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        field("azctl-images-run", Field::ImageRun, s, app, ids::IMAGE_RUN, "1234", 100.0),
        field("azctl-images-dir", Field::ImageDir, s, app, ids::IMAGE_DIR, "", 300.0),
        button(
            "azctl-lt-browse",
            "image-dir-browse",
            app,
            Act::Browse {
                field: Field::ImageDir,
                folder: true,
            },
        ),
        button("azctl-images-import", ids::IMAGE_IMPORT, app, Act::ImageImport),
    ]));
    if let Some(p) = &d.prepared {
        let step = |done: bool| {
            if done {
                badge(tr("azctl-images-step-done"), Tone::Ok)
            } else {
                badge(tr("azctl-images-step-open"), Tone::Muted)
            }
        };
        let reproduced = p.reproduced == Some(true);
        body.add_child(ui::facts_dom(vec![
            ("azctl-images-prepared-image", text(format!("{} {}", p.image_slug, p.version))),
            (
                "azctl-images-imported",
                text(t_args(
                    "azctl-images-imported-value",
                    &[("from", Arg::from(format::home(&p.staging))), ("when", Arg::from(when_or_dash(p.imported_at)))],
                )),
            ),
            (
                "azctl-images-reproduced",
                if p.reproduced == Some(false) {
                    badge(tr("azctl-images-step-differs"), Tone::Bad)
                } else {
                    step(reproduced)
                },
            ),
            ("azctl-images-signed", step(p.signed)),
            ("azctl-images-uploaded", step(p.uploaded)),
        ]));
        if !p.differences.is_empty() {
            body.add_child(para(tr("azctl-images-differences"), look::FIELD_LABEL));
            for line in &p.differences {
                body.add_child(ui::note(line.clone(), Tone::Muted));
            }
        }
        for e in &p.errors {
            body.add_child(ui::note(e.clone(), Tone::Bad));
        }
        let (slug, version) = (p.image_slug.clone(), p.version.clone());
        let mut actions = Vec::new();
        if !reproduced {
            actions.push(primary(
                "azctl-images-reproduce",
                ids::IMAGE_REPRODUCE,
                app,
                Act::ImageReproduce {
                    slug: slug.clone(),
                    version: version.clone(),
                },
            ));
        } else if !p.signed {
            let passphrase_phase = matches!(
                s.doc("release-key").map(|d| &d.body),
                Some(Body::ReleaseKey(k)) if k.phase == "dev-passphrase"
            );
            if passphrase_phase {
                actions.push(field(
                    "azctl-images-passphrase",
                    Field::SignPassphrase,
                    s,
                    app,
                    ids::IMAGE_PASSPHRASE,
                    "",
                    200.0,
                ));
            }
            actions.push(ui::primary_with_tip(
                "azctl-images-sign",
                ids::IMAGE_SIGN,
                app,
                Act::ImageSign {
                    slug: slug.clone(),
                    version: version.clone(),
                },
                t(if passphrase_phase {
                    "azctl-images-sign-passphrase-tip"
                } else {
                    "azctl-images-sign-tip"
                }),
            ));
        } else if !p.uploaded {
            actions.push(primary(
                "azctl-images-upload",
                ids::IMAGE_UPLOAD,
                app,
                Act::ImageUpload {
                    slug: slug.clone(),
                    version: version.clone(),
                },
            ));
        } else {
            actions.push(quiet(tr("azctl-images-prepared-uploaded")));
        }
        body.add_child(form_row(actions));
    } else {
        body.add_child(quiet(tr("azctl-images-nothing-prepared")));
    }
    col.add_child(ui::card_help("azctl-images-prepare", "azctl-images-prepare-tip", Vec::new(), body));
}

/// The hardware profiles: what each image line is built for, and which servers run each.
fn profiles_page(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let doc = slot(s, app, "profiles", "azctl-images-profiles-slot", col);
    let Some(Body::Profiles(d)) = doc.map(|d| &d.body) else {
        col.add_child(pending(s, "profiles", "azctl-images-profiles-slot"));
        return;
    };
    let rows = d
        .profiles
        .iter()
        .map(|p| {
            let state = if p.retired_at.is_some() {
                badge(tr("azctl-images-profile-retired"), Tone::Muted)
            } else if p.draft {
                badge(tr("azctl-images-profile-draft"), Tone::Warn)
            } else {
                badge(tr("azctl-images-profile-confirmed"), Tone::Ok)
            };
            Row {
                label: format!("{} {}", p.slug, p.arch),
                cells: vec![
                    text(p.slug.clone()),
                    text(format!("{} {}", p.arch, p.cpu_level)),
                    text(p.drivers.join(", ")),
                    text(if p.servers.is_empty() { "-".to_string() } else { p.servers.join(", ") }),
                    state,
                    text(when_or_dash(p.confirmed_at)),
                ],
                pick: None,
                picked: false,
                values: vec![
                    p.slug.clone(),
                    format!("{} {}", p.arch, p.cpu_level),
                    p.drivers.join(", "),
                    p.servers.join(", "),
                ],
                menu: Vec::new(),
            }
        })
        .collect();
    let drafts = d.profiles.iter().filter(|p| p.draft && p.retired_at.is_none()).count();
    col.add_child(ui::card_help(
        "azctl-images-profiles",
        "azctl-images-profiles-tip",
        vec![if drafts == 0 {
            badge(tr("azctl-images-profiles-all-confirmed"), Tone::Ok)
        } else {
            badge(t_args("azctl-images-profiles-drafts", &[("n", Arg::from(drafts))]), Tone::Warn)
        }],
        table(
            "profiles-table",
            &[
                ("azctl-images-col-profile", 24.0),
                ("azctl-images-col-arch", 10.0),
                ("azctl-images-col-drivers", 28.0),
                ("azctl-images-col-servers", 14.0),
                ("azctl-overview-col-state", 12.0),
                ("azctl-images-col-confirmed", 12.0),
            ],
            rows,
            app,
        ),
    ));
}

/// The release key (what this computer holds, never the key itself) and the approvers.
fn keys_page(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut key = vcol("min-width: 0px;", Vec::new());
    if let Some(Body::ReleaseKey(k)) = slot(s, app, "release-key", "azctl-images-key-slot", &mut key).map(|d| &d.body) {
        let yes_no = |b: bool| if b { badge(tr("azctl-word-yes"), Tone::Ok) } else { badge(tr("azctl-word-no"), Tone::Bad) };
        let mut rows: Vec<(&str, Dom)> = vec![(
            "azctl-images-key-phase",
            text(t(if k.phase == "touch-id" {
                "azctl-images-phase-touch-id"
            } else {
                "azctl-images-phase-passphrase"
            })),
        )];
        match &k.current {
            Some(c) => {
                rows.push(("azctl-images-key-current", text(c.id.clone())));
                rows.push(("azctl-images-key-in-keychain", yes_no(c.in_keychain)));
            }
            None => rows.push(("azctl-images-key-current", badge(tr("azctl-images-key-none"), Tone::Warn))),
        }
        rows.push((
            "azctl-images-key-next",
            text(k.next.as_ref().map_or_else(|| "-".to_string(), |n| n.id.clone())),
        ));
        rows.push((
            "azctl-images-key-shares",
            hrow(
                "gap: 6px;",
                vec![
                    badge("A", if k.shares.a { Tone::Ok } else { Tone::Muted }),
                    badge("B", if k.shares.b { Tone::Ok } else { Tone::Muted }),
                    badge("C", if k.shares.c { Tone::Ok } else { Tone::Muted }),
                ],
            ),
        ));
        key.add_child(ui::facts_dom(rows));
    }
    col.add_child(ui::card_help("azctl-images-key", "azctl-images-key-tip", Vec::new(), key));
    let mut approvers = vcol("min-width: 0px;", Vec::new());
    let mut head = Vec::new();
    if let Some(Body::Approvers(a)) = slot(s, app, "approvers", "azctl-images-approvers-slot", &mut approvers).map(|d| &d.body) {
        head.push(badge(
            t_args("azctl-images-approvers-seq", &[("seq", Arg::from(a.seq)), ("min", Arg::from(a.min))]),
            Tone::Muted,
        ));
        let rows = a
            .members
            .iter()
            .map(|m| Row::texts(vec![m.name.clone(), m.kind.clone(), m.id.clone()]))
            .collect();
        approvers.add_child(table(
            "approvers-table",
            &[
                ("azctl-images-col-approver", 40.0),
                ("azctl-images-col-kind", 20.0),
                ("azctl-images-col-id", 40.0),
            ],
            rows,
            app,
        ));
    }
    col.add_child(ui::card_help("azctl-images-approvers", "azctl-images-approvers-tip", head, approvers));
}

/// The Runbooks page: the one being worked down in full, then the list to pick from.
fn runbooks_page(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    if let Some(run) = &s.runbook {
        col.add_child(ui::card_help(
            "azctl-runbooks-working",
            "azctl-runbooks-working-tip",
            Vec::new(),
            runbook_steps(app, run, "runbook"),
        ));
    }
    let rows = crate::runbooks::ALL
        .iter()
        .enumerate()
        .map(|(i, r)| Row {
            label: t(r.title),
            cells: vec![
                text(tr(r.title)),
                quiet(tr(r.when)),
                text(r.steps.len().to_string()),
                button("azctl-runbooks-start", &format!("runbook-{}", r.name), app, Act::RunbookStart(i)),
            ],
            pick: None,
            picked: s.runbook.as_ref().is_some_and(|run| run.id == i),
            values: vec![t(r.title), t(r.when), r.steps.len().to_string()],
            menu: vec![(t("azctl-runbooks-start"), Act::RunbookStart(i))],
        })
        .collect();
    col.add_child(ui::card_help(
        "azctl-runbooks-list",
        "azctl-runbooks-list-tip",
        Vec::new(),
        table(
            "runbooks-table",
            &[
                ("azctl-runbooks-col-runbook", 26.0),
                ("azctl-runbooks-col-when", 54.0),
                ("azctl-runbooks-col-steps", 8.0),
                ("", 12.0),
            ],
            rows,
            app,
        ),
    ));
    col
}

pub fn page(s: &AzCtl, app: &RefAny) -> Dom {
    let mut pane = Dom::create_div()
        .with_css(look::PAGE)
        .with_id(ids::id(ids::PAGE));
    pane.add_child(head(s, app));
    if let Some(o) = s.outcome.as_ref().filter(|o| o.page == s.page) {
        pane.add_child(ui::outcome_banner(s, o, app));
    }
    for job in s.long_jobs(s.page) {
        pane.add_child(ui::progress_panel(job, app));
    }
    // the local environment does not run, the control database does not answer: one banner
    if let Some(f) = page_trouble(s) {
        pane.add_child(ui::error_banner(s, app, PAGE_TROUBLE, s.page.title(), f));
    }
    let body = match s.page {
        Page::Overview => overview(s, app),
        Page::Connections => connections(s, app),
        Page::Capacity => capacity(s, app),
        Page::Logs => logs(s, app),
        Page::Disks => disks(s, app),
        Page::Servers => crate::servers::view(s, app),
        Page::Health => crate::health::view(s, app),
        Page::Network => network(s, app),
        Page::SelfTest => selftest(s, app),
        Page::Keys => keys(s, app),
        Page::Customers => customers(s, app),
        Page::Releases => releases(s, app),
        Page::Alerts => crate::alerts::view(s, app),
        Page::Local => local_page(s, app),
        Page::Finance => crate::finance::view(s, app),
        Page::Prices => crate::prices::view(s, app),
        Page::Setup => crate::setup::view(s, app),
        Page::Settings => settings(s, app),
        Page::Images => images(s, app),
        Page::Runbooks => runbooks_page(s, app),
        Page::Help => crate::help::view(s, app),
    };
    pane.add_child(body);
    pane
}

/// The slot `key`'s document and its error banner (if its last fetch failed); `what` names it
/// (a key of the resources). A failure that takes the whole page down has the page's one banner
/// instead ([`page_trouble`]).
pub(crate) fn slot<'a>(s: &'a AzCtl, app: &RefAny, key: &str, what: &str, col: &mut Dom) -> Option<&'a Document> {
    if let Some(f) = s.slots.get(key).and_then(|slot| slot.error.as_ref()) {
        if !(crate::trouble::page_wide(f, s.env_or_dev()) && page_trouble(s).is_some()) {
            col.add_child(ui::error_banner(s, app, key, what, f));
        }
    }
    let doc = s.doc(key);
    if let Some(d) = doc {
        if d.findings {
            col.add_child(ui::findings_banner(what));
        }
    }
    doc
}

/// The banner key of the page's one banner.
const PAGE_TROUBLE: &str = "page";

/// The failure of one of the page's own slots that takes the whole page down (the local
/// environment does not run, the control database does not answer): the page shows it once,
/// over everything. The Local page says it with its light and Start instead, and Setup's
/// screens with their own banners.
pub(crate) fn page_trouble(s: &AzCtl) -> Option<&model::Failure> {
    if matches!(s.page, Page::Local | Page::Setup) {
        return None;
    }
    let fetches = s.page.fetches(&s.filters);
    let failures = fetches
        .iter()
        .filter_map(|f| s.slots.get(&f.key).and_then(|x| x.error.as_ref()));
    crate::trouble::page_failure(failures, s.env_or_dev())
}

/// What a page shows before its first document (`what` names it: a key of the resources): that
/// it is on its way, or none yet; nothing when its fetch failed (the banner says that).
pub(crate) fn pending(s: &AzCtl, key: &str, what: &str) -> Dom {
    let what = [("what", Arg::from(t_label(what)))];
    let (title, icon) = if s.fetching(key) {
        (t_args("azctl-frame-fetching-what", &what), "hourglass_empty")
    } else if s.slots.get(key).is_some_and(|slot| slot.error.is_some()) {
        return Dom::create_div().with_id(ids::id(ids::EMPTY));
    } else {
        (t_args("azctl-frame-none-yet", &what), "refresh")
    };
    ShellEmptyState::create(title)
        .with_icon(icon)
        .dom()
        .with_id(ids::id(ids::EMPTY))
}

/// A probe's cell: ok and its time, or what went wrong.
fn probe_words(p: &Probe) -> String {
    if p.ok {
        let ms = ("ms", Arg::from(format::millis(p.ms)));
        match p.status {
            Some(st) => t_args("azctl-probe-status", &[("status", Arg::from(st)), ms]),
            None => t_args("azctl-probe-ok", &[ms]),
        }
    } else {
        t_args("azctl-probe-failed", &[("error", Arg::from(or_dash(p.error.as_deref())))])
    }
}

/// A probe as a badge-led cell.
fn probe_cell(p: Option<&Probe>) -> Dom {
    match p {
        None => quiet("-"),
        Some(p) => hrow(
            "gap: 4px; min-width: 0px;",
            vec![
                badge(
                    tr(if p.ok { "azctl-word-ok" } else { "azctl-word-fail" }),
                    if p.ok { Tone::Ok } else { Tone::Bad },
                ),
                text(probe_words(p)),
            ],
        ),
    }
}

/// `yes` / `no`.
fn yes_no(v: bool) -> String {
    t(if v { "azctl-word-yes" } else { "azctl-word-no" })
}

/// A time as `2026-10-08 05:06:40 UTC (3 h ago)`, `-` for none.
fn when(at: Option<i64>) -> String {
    match at {
        Some(t) if t > 0 => format!("{} ({})", format::utc(t), format::ago(t, format::now())),
        _ => "-".to_string(),
    }
}

// ==== Overview ====

fn health_badge(health: &str) -> Dom {
    match health {
        "healthy" => badge(tr("azctl-overview-healthy"), Tone::Ok),
        "degraded" => badge(tr("azctl-overview-degraded"), Tone::Warn),
        "cannot_serve" => badge(tr("azctl-overview-cannot-serve"), Tone::Bad),
        other => badge(other.to_string(), Tone::Muted),
    }
}

fn state_badge(state: &str) -> Dom {
    match state {
        "up" => badge(tr("azctl-word-up"), Tone::Ok),
        "not_ready" => badge(tr("azctl-overview-not-ready"), Tone::Warn),
        "down" => badge(tr("azctl-word-down"), Tone::Bad),
        other => badge(other.to_string(), Tone::Muted),
    }
}

/// Where a block's fill bar is marked: azctl's warning, order and stop thresholds, as the
/// Capacity page marks them.
pub(crate) fn fill_marks() -> [f64; 3] {
    let th = azctl::api::thresholds();
    [th.warn, th.order, th.stop_placing]
}

/// A block's fill as a tone: red from where no new customers are placed, amber from where
/// servers should be ordered.
pub(crate) fn fill_tone(fill: f64) -> Tone {
    let th = azctl::api::thresholds();
    if fill >= th.stop_placing {
        Tone::Bad
    } else if fill >= th.order {
        Tone::Warn
    } else {
        Tone::Ok
    }
}

/// A block's card: its health, its fill against the target, its nodes; its live figures on a
/// button.
fn block_card(s: &AzCtl, app: &RefAny, b: &BlockStatus) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(facts(vec![
        ("azctl-overview-endpoint", b.endpoint.clone()),
        ("azctl-overview-layout", format!("{}+{} ({})", b.k, b.m, b.backend)),
        (
            "azctl-overview-fill",
            t_args("azctl-overview-fill-value", &[("fill", Arg::from(format::percent(b.fill)))]),
        ),
        (
            "azctl-capacity-used",
            t_args(
                "azctl-capacity-used-value",
                &[
                    ("used", Arg::from(format::bytes(b.used_bytes))),
                    ("total", Arg::from(format::bytes(b.total_bytes))),
                ],
            ),
        ),
    ]));
    body.add_child(ui::meter(
        b.fill,
        &fill_marks(),
        fill_tone(b.fill),
        &t_args("azctl-overview-fill-of", &[("block", Arg::from(&b.name))]),
    ));
    if let Some(page) = &b.page {
        body.add_child(vcol(
            &format!("{} {}", look::BANNER, look::BANNER_BAD),
            vec![para(
                t_args("azctl-overview-page", &[("page", Arg::from(page))]),
                look::BANNER_TITLE,
            )],
        ));
    }
    let rows: Vec<Row> = b
        .nodes
        .iter()
        .map(|n| {
            // the pieces repair can rebuild, else the placement groups short of shards (their own
            // count, ARCH27 K1-10); a node that could not say is "unknown", never "nothing" (A1-5)
            let rebuilding = |key: &str, what: &str, n_of: i64| {
                text(t_args(
                    key,
                    &[
                        (what, Arg::from(n_of)),
                        ("left", Arg::from(format::bytes(n.repair_bytes_left))),
                        (
                            "eta",
                            Arg::from(n.repair_eta_secs.map_or_else(|| "-".to_string(), format::duration)),
                        ),
                    ],
                ))
            };
            let repair = match repair_of(n.missing_pieces, n.pg_short_groups) {
                Repair::Pieces(n_of) => rebuilding("azctl-overview-repair", "pieces", n_of),
                Repair::Groups(n_of) => rebuilding("azctl-overview-repair-groups", "groups", n_of),
                Repair::Nothing => text("-".to_string()),
                Repair::Unknown => badge(t("azctl-word-unknown"), Tone::Warn),
            };
            let release = match (&n.release, &n.desired_release) {
                (Some(r), Some(d)) if r != d => format!("{r} -> {d}"),
                (r, _) => or_dash(r.as_deref()),
            };
            let mut disk = format!("{} / {}", format::bytes(n.disk_used), format::bytes(n.disk_total));
            if !n.failed_disks.is_empty() {
                disk.push(' ');
                disk.push_str(&t_args(
                    "azctl-overview-failed-disks",
                    &[("disks", Arg::from(n.failed_disks.join(",")))],
                ));
            }
            let seen = n.heartbeat_age_secs.map_or_else(
                || t("azctl-word-never"),
                |a| t_args("azctl-word-ago", &[("duration", Arg::from(format::duration(a)))]),
            );
            Row {
                label: format!("{} {}", n.name, n.state),
                cells: vec![
                    crate::netops::node_cell(s, &b.name, &n.name),
                    text(n.slot.to_string()),
                    state_badge(&n.state),
                    text(or_dash(n.role.as_deref())),
                    text(release),
                    text(seen),
                    text(disk),
                    repair,
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: ui::node_menu(&n.name),
            }
        })
        .collect();
    body.add_child(table(
        &format!("nodes-{}", b.name),
        &[
            ("azctl-overview-col-node", 8.0),
            ("azctl-overview-col-slot", 5.0),
            ("azctl-overview-col-state", 10.0),
            ("azctl-overview-col-role", 11.0),
            ("azctl-overview-col-release", 14.0),
            ("azctl-overview-col-seen", 12.0),
            ("azctl-overview-col-disk", 19.0),
            ("azctl-overview-col-repair", 19.0),
        ],
        rows,
        app,
    ));
    let live_key = format!("live:{}", b.name);
    if let Some(Body::Status(live)) = s.doc(&live_key).map(|d| &d.body) {
        if let Some(lb) = live.blocks.iter().find(|x| x.name == b.name) {
            let rows: Vec<Row> = lb
                .nodes
                .iter()
                .map(|n| match &n.live {
                    Some(l) => Row::texts(vec![
                        n.name.clone(),
                        // the coordination's counters, from the block's status
                        b.nodes
                            .iter()
                            .find(|x| x.name == n.name)
                            .and_then(|x| x.term)
                            .map_or_else(|| "-".to_string(), |t| t.to_string()),
                        b.nodes
                            .iter()
                            .find(|x| x.name == n.name)
                            .and_then(|x| x.applied_index)
                            .map_or_else(|| "-".to_string(), |t| t.to_string()),
                        format::duration(l.uptime_secs),
                        l.objects.to_string(),
                        format::bytes(i64::try_from(l.stored_bytes).unwrap_or(i64::MAX)),
                        format::bytes(i64::try_from(l.garbage_bytes).unwrap_or(i64::MAX)),
                        l.requests.to_string(),
                        l.errors.to_string(),
                        l.s3_connections.map_or_else(|| "-".to_string(), |c| c.to_string()),
                        yes_no(l.control_fresh),
                    ]),
                    None => Row::texts(vec![n.name.clone(), t("azctl-overview-no-answer")]),
                })
                .collect();
            body.add_child(para(tr("azctl-overview-live"), "font-weight: 600; padding-top: 10px;"));
            body.add_child(table(
                &format!("live-table-{}", b.name),
                &[
                    ("azctl-overview-col-node", 9.0),
                    ("azctl-overview-col-term", 6.0),
                    ("azctl-overview-col-applied", 8.0),
                    ("azctl-overview-col-uptime", 10.0),
                    ("azctl-overview-col-objects", 9.0),
                    ("azctl-overview-col-stored", 10.0),
                    ("azctl-overview-col-garbage", 10.0),
                    ("azctl-overview-col-requests", 10.0),
                    ("azctl-overview-col-errors", 8.0),
                    ("azctl-overview-col-s3", 9.0),
                    ("azctl-overview-col-control", 11.0),
                ],
                rows,
                app,
            ));
            let iso_left_in: Vec<&str> =
                lb.nodes.iter().filter(|n| n.iso_left_in()).map(|n| n.name.as_str()).collect();
            if !iso_left_in.is_empty() {
                body.add_child(ui::note(
                    t_args(
                        "azctl-overview-iso-left-in",
                        &[("servers", Arg::from(iso_left_in.join(", ")))],
                    ),
                    Tone::Warn,
                ));
            }
        }
    }
    let live_button = if s.fetching(&live_key) {
        unable("azctl-overview-live", "azctl-word-fetching", &format!("live-{}", b.name))
    } else {
        button(
            "azctl-overview-live",
            &format!("live-{}", b.name),
            app,
            Act::Live(b.name.clone()),
        )
    };
    let mut head = vec![health_badge(&b.health)];
    // a node with neither the provider's firewall nor its own, once the Network page checked
    head.extend(crate::netops::block_badge(s, &b.name));
    head.push(live_button);
    ui::card_help(
        &t_args("azctl-overview-block", &[("name", Arg::from(&b.name))]),
        "azctl-overview-block-tip",
        head,
        body,
    )
}

fn overview(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::BLOCKS));
    let Some(Body::Status(st)) = slot(s, app, "status", "azctl-overview-status", &mut col).map(|d| &d.body) else {
        // no data: on dev the sidebar's light says why and starts it; elsewhere how far Setup is
        if s.env_kind().is_dev() {
            col.add_child(pending(s, "status", "azctl-overview-status"));
        } else {
            col.add_child(overview_env(s, app));
        }
        return col;
    };
    if !st.open_pages.is_empty() {
        let rows = st
            .open_pages
            .iter()
            .map(|p| Row::texts(vec![p.kind.clone(), p.message.clone(), when(Some(p.sent_at))]))
            .collect();
        col.add_child(
            ui::card_help(
                "azctl-overview-open-pages",
                "azctl-overview-open-pages-tip",
                Vec::new(),
                table(
                    "open-pages-table",
                    &[
                        ("azctl-overview-col-kind", 18.0),
                        ("azctl-overview-col-message", 52.0),
                        ("azctl-overview-col-since", 30.0),
                    ],
                    rows,
                    app,
                ),
            )
            .with_id(ids::id(ids::OPEN_PAGES)),
        );
    }
    if st.blocks.is_empty() {
        col.add_child(hrow(
            "gap: 8px; padding: 4px 0px 12px 0px;",
            vec![
                quiet(tr("azctl-overview-no-blocks")),
                ui::info("azctl-overview-no-blocks-tip"),
                button("azctl-overview-order", "overview-order", app, Act::Section(Page::Servers, place::SERVERS_ADD)),
            ],
        ));
    }
    for b in &st.blocks {
        col.add_child(block_card(s, app, b));
    }
    crate::cover::placement(&mut col, s, app);
    col.add_child(div(look::QUIET).with_child(span(
        "azctl-overview-control",
        &[("url", Arg::from(&st.control_url))],
    )));
    col
}

/// The Overview of a trial or live environment without its status: when its data last came,
/// how far Setup is, and Open Setup unless the page's banner offers it already.
fn overview_env(s: &AzCtl, app: &RefAny) -> Dom {
    let env = s.env_or_dev().to_string();
    let fetched = s.slots.get("status").and_then(|x| x.fetched_at);
    let last = fetched.map_or_else(|| t("azctl-overview-never"), |at| when(Some(at)));
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(facts(vec![("azctl-overview-env-name", env), ("azctl-overview-last-data", last)]));
    let steps = crate::setup::steps();
    let words = if crate::setup::status_doc(s).is_some() {
        let (done, total) = crate::setup::progress(&steps, &crate::setup::states(s, &steps));
        t_args(
            "azctl-overview-setup-progress",
            &[("done", Arg::from(done)), ("total", Arg::from(total))],
        )
    } else {
        t("azctl-overview-setup-unknown")
    };
    body.add_child(quiet(words));
    if page_trouble(s).is_none() {
        body.add_child(form_row(vec![button(
            "azctl-trouble-open-setup",
            "overview-open-setup",
            app,
            Act::Page(Page::Setup),
        )]));
    }
    ui::card_help("azctl-overview-env", "azctl-overview-env-tip", Vec::new(), body)
        .with_id(ids::id(ids::OVERVIEW_ENV))
}

// ==== Connections ====

/// The Connections page: the drives, devices and open S3 connections, the nodes, the load
/// balancer, the drive pool.
fn connections(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    let Some(Body::Connections(c)) = slot(s, app, "connections", "azctl-connections-slot", &mut col).map(|d| &d.body)
    else {
        col.add_child(pending(s, "connections", "azctl-connections-slot"));
        return col;
    };
    let d = &c.drives;
    let v = &c.devices;
    col.add_child(card_row(vec![
        ui::card_help(
            "azctl-connections-drives",
            "azctl-connections-drives-tip",
            Vec::new(),
            ui::tile(
                tr("azctl-connections-active-drives"),
                of_words(d.active, d.total),
                vec![
                    ("azctl-connections-signups", text(d.signups_24h.to_string())),
                    ("azctl-connections-cancellations", ui::count_badge(d.cancellations_24h, Tone::Warn)),
                    ("azctl-connections-read-only", ui::count_badge(d.read_only, Tone::Warn)),
                    ("azctl-connections-cancelled", ui::count_badge(d.cancelled, Tone::Muted)),
                    ("azctl-connections-locked-down", ui::count_badge(d.locked_down, Tone::Bad)),
                ],
            ),
        ),
        ui::card_help(
            "azctl-connections-devices",
            "azctl-connections-devices-tip",
            Vec::new(),
            ui::tile(
                tr("azctl-connections-devices-active"),
                t_args(
                    "azctl-connections-active-of",
                    &[("active", Arg::from(v.active_24h)), ("total", Arg::from(v.total))],
                ),
                vec![
                    ("azctl-connections-last-hour", text(v.active_1h.to_string())),
                    ("azctl-connections-30-days", text(v.active_30d.to_string())),
                    ("azctl-connections-revoked", ui::count_badge(v.revoked, Tone::Warn)),
                    ("azctl-connections-members", text(c.members.total.to_string())),
                ],
            ),
        ),
        ui::card_help(
            "azctl-connections-s3",
            "azctl-connections-s3-tip",
            Vec::new(),
            ui::tile(
                tr("azctl-connections-on-nodes"),
                c.s3_connections.map_or_else(|| "-".to_string(), |n| n.to_string()),
                vec![
                    (
                        "azctl-connections-via-lb",
                        text(c.lb.connections.map_or_else(|| t("azctl-connections-no-count"), |n| n.to_string())),
                    ),
                    ("azctl-connections-source", text(c.lb.source.clone())),
                ],
            ),
        ),
    ]));
    let rows: Vec<Row> = c
        .nodes
        .iter()
        .map(|n| Row {
            label: format!("{} {}", n.name, if n.reachable { "reachable" } else { "unreachable" }),
            cells: vec![
                text(n.name.clone()),
                text(n.block.clone()),
                if n.reachable {
                    badge(tr("azctl-connections-reachable"), Tone::Ok)
                } else {
                    badge(tr("azctl-connections-unreachable"), Tone::Bad)
                },
                text(n.s3_connections.map_or_else(|| "-".to_string(), |x| x.to_string())),
                text(n.requests.map_or_else(|| "-".to_string(), |x| x.to_string())),
                text(n.errors.map_or_else(|| "-".to_string(), |x| x.to_string())),
                text(or_dash(n.error.as_deref())),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: ui::node_menu(&n.name),
        })
        .collect();
    col.add_child(card(
        "azctl-connections-nodes",
        table(
            "connections-nodes",
            &[
                ("azctl-overview-col-node", 10.0),
                ("azctl-overview-col-block", 8.0),
                ("azctl-connections-col-reachable", 14.0),
                ("azctl-overview-col-s3", 12.0),
                ("azctl-overview-col-requests", 12.0),
                ("azctl-overview-col-errors", 10.0),
                ("azctl-connections-col-error", 34.0),
            ],
            rows,
            app,
        ),
    ));
    col.add_child(ui::card_help(
        "azctl-connections-lb",
        "azctl-connections-lb-tip",
        Vec::new(),
        facts(vec![
            ("azctl-connections-source", c.lb.source.clone()),
            (
                "azctl-connections-connections",
                c.lb.connections.map_or_else(|| "-".to_string(), |n| n.to_string()),
            ),
            (
                "azctl-connections-healthy",
                match (c.lb.healthy, c.lb.backends) {
                    (Some(h), Some(b)) => of_words(h, b),
                    _ => t("azctl-connections-no-counts"),
                },
            ),
            ("azctl-connections-note", or_dash(c.lb.note.as_deref())),
        ]),
    ));
    crate::cover::pool(&mut col, s, app);
    col
}

// ==== Capacity & orders ====

fn level_tone(level: &str) -> Tone {
    match level {
        "ok" => Tone::Ok,
        "warn" => Tone::Warn,
        "order" | "stop_placing" => Tone::Bad,
        _ => Tone::Muted,
    }
}

/// The Capacity & orders page: Fill (the blocks against the thresholds, what to do), Orders
/// (order servers, provision one, an overflow block), Providers (their servers next to ours) or
/// Buckets (the buckets and the cold archive).
fn capacity(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::CAPACITY));
    match s.filters.section(Page::Capacity) {
        place::CAPACITY_GROWTH => capacity_orders(&mut col, s, app),
        place::CAPACITY_PROVIDERS if !s.filters.providers => col.add_child(provider_setup_card(s, app)),
        place::CAPACITY_PROVIDERS => {
            let mut pv = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PROVIDERS));
            match slot(s, app, "providers", "azctl-capacity-providers-slot", &mut pv).map(|d| &d.body) {
                Some(Body::Providers(d)) => provider_tables(&mut pv, d, app),
                _ => pv.add_child(pending(s, "providers", "azctl-capacity-providers-slot")),
            }
            col.add_child(ui::card_help(
                "azctl-capacity-providers",
                "azctl-capacity-providers-tip",
                Vec::new(),
                pv,
            ));
        }
        place::CAPACITY_BUCKETS => {
            crate::cover::buckets(&mut col, s, app);
            crate::cover::cold(&mut col, s, app);
        }
        _ => match slot(s, app, "capacity", "azctl-capacity-slot", &mut col).map(|d| &d.body) {
            Some(Body::Capacity(c)) => capacity_blocks(&mut col, c, app),
            _ => col.add_child(pending(s, "capacity", "azctl-capacity-slot")),
        },
    }
    col
}

/// What a published layout survives: a lost disk, a lost server, a lost datacenter. A loss is
/// survived when the rule puts no more of a chunk's pieces in it than a chunk may lose, there is
/// more than one of them, and there are enough of them to hold a chunk's pieces within the rule
/// (`max_per_server`, `max_per_dc`: the map's rule). Too few, and the placement goes past the rule
/// on that level, so a loss there takes more pieces than a chunk may lose (TESTREVIEW27
/// view_tests.rs:28: two servers at two each claimed to survive a lost server).
pub(crate) fn survives(max_per_server: u8, max_per_dc: u8, servers: usize, dcs: usize) -> (bool, bool, bool) {
    let (total, spare) = (azctl::api::SHARDS, azctl::api::PARITY_SHARDS);
    let losable = |at_most: u8| usize::from(at_most) <= spare;
    let holds = |count: usize, at_most: u8| count.saturating_mul(usize::from(at_most)) >= total;
    (
        spare >= 1,
        servers > 1 && losable(max_per_server) && holds(servers, max_per_server),
        dcs > 1 && losable(max_per_dc) && holds(dcs, max_per_dc),
    )
}

/// What would make a layout survive more, in words: as many servers, then datacenters, as hold
/// a chunk's pieces with no more in each than a chunk may lose; then only more space.
pub(crate) fn growth_next(max_per_server: u8, max_per_dc: u8, servers: usize, dcs: usize) -> String {
    let (total, spare) = (azctl::api::SHARDS, azctl::api::PARITY_SHARDS.max(1));
    let (_, server, dc) = survives(max_per_server, max_per_dc, servers, dcs);
    let args = [
        ("total", Arg::from(total)),
        ("need", Arg::from(total.div_ceil(spare))),
        ("m", Arg::from(spare)),
    ];
    if !server {
        t_args("azctl-capacity-next-server", &args)
    } else if !dc {
        t_args("azctl-capacity-next-dc", &args)
    } else {
        t("azctl-capacity-next-more")
    }
}

/// What the published map's layout survives and what would make it survive more.
fn growth_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let Some(m) = crate::servers::map_doc_at(s, crate::pages::CAPACITY_MAP_KEY).and_then(|d| d.published.as_ref()) else {
        col.add_child(ui::card_help(
            "azctl-capacity-growth",
            "azctl-capacity-growth-tip",
            Vec::new(),
            hrow(
                "gap: 8px; align-items: center;",
                vec![
                    quiet(tr("azctl-capacity-no-map")),
                    button("azctl-servers-section-map", "growth-map", app, Act::Section(Page::Servers, place::SERVERS_MAP)),
                ],
            ),
        ));
        return;
    };
    let disks_in = m.disks.iter().filter(|d| d.state == "in").count();
    let spread = m.rule();
    let rule = t_args(
        "azctl-servers-rule",
        &[
            ("cluster", Arg::from(&m.cluster)),
            ("total", Arg::from(azctl::api::SHARDS)),
            ("dc", Arg::from(u32::from(spread.max_per_dc))),
            ("server", Arg::from(u32::from(spread.max_per_server))),
        ],
    );
    let (disk, server, dc) = survives(spread.max_per_server, spread.max_per_dc, m.servers.len(), m.dcs.len());
    let yes = |b: bool| {
        if b {
            badge(tr("azctl-word-yes"), Tone::Ok)
        } else {
            badge(tr("azctl-word-no"), Tone::Warn)
        }
    };
    let body = vcol(
        "min-width: 0px;",
        vec![
            ui::facts_dom(vec![
                ("azctl-capacity-col-datacenters", text(m.dcs.len().to_string())),
                ("azctl-capacity-servers-in-map", text(m.servers.len().to_string())),
                (
                    "azctl-capacity-disks-in",
                    text(t_args(
                        "azctl-capacity-disks-in-value",
                        &[("in", Arg::from(disks_in)), ("total", Arg::from(m.disks.len()))],
                    )),
                ),
                ("azctl-capacity-rule", text(rule)),
                ("azctl-servers-survives-disk", yes(disk)),
                ("azctl-servers-survives-server", yes(server)),
                ("azctl-servers-survives-dc", yes(dc)),
                (
                    "azctl-capacity-next-step",
                    text(growth_next(spread.max_per_server, spread.max_per_dc, m.servers.len(), m.dcs.len())),
                ),
            ]),
            form_row(vec![
                button("azctl-servers-section-disks", "growth-disks", app, Act::Section(Page::Servers, place::SERVERS_DISKS)),
                button("azctl-servers-section-add", "growth-add", app, Act::Section(Page::Servers, place::SERVERS_ADD)),
                button("azctl-servers-section-map", "growth-map", app, Act::Section(Page::Servers, place::SERVERS_MAP)),
            ]),
        ],
    );
    col.add_child(ui::card_help(
        "azctl-capacity-growth",
        "azctl-capacity-growth-tip",
        vec![badge(
            t_args("azctl-capacity-epoch", &[("epoch", Arg::from(m.epoch))]),
            Tone::Muted,
        )],
        body,
    ));
}

/// Where the environment has no server provider with an API: what that means, and the way to
/// the providers screen, where one is added (a type, its fields) for its servers and forms to show.
fn provider_setup_card(_s: &AzCtl, app: &RefAny) -> Dom {
    let providers = crate::setup::section_of(crate::setup::providers::ID).unwrap_or(0);
    ui::card_help(
        "azctl-capacity-no-provider",
        "azctl-capacity-no-provider-tip",
        Vec::new(),
        vcol(
            "",
            vec![
                quiet(tr("azctl-capacity-no-provider-text")),
                form_row(vec![button(
                    "azctl-capacity-provider-open",
                    "provider-open",
                    app,
                    Act::Section(Page::Setup, providers),
                )]),
            ],
        ),
    )
}

fn capacity_orders(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    growth_card(col, s, app);
    // a provider's order and provisioning forms only where one is set up
    if s.filters.providers {
        let f = &s.forms;
        col.add_child(ui::card_help(
            "azctl-capacity-order",
            "azctl-capacity-order-tip",
            Vec::new(),
            vcol(
                "",
                vec![form_row(vec![
                    field("azctl-capacity-server-type", Field::OrderType, s, app, ids::ORDER_TYPE, "azctl-capacity-server-type-hint", 140.0),
                    field("azctl-capacity-count", Field::OrderCount, s, app, ids::ORDER_COUNT, "3", 60.0),
                    field(
                        "azctl-capacity-locations",
                        Field::OrderLocations,
                        s,
                        app,
                        ids::ORDER_LOCATIONS,
                        "azctl-capacity-locations-hint",
                        140.0,
                    ),
                    toggle("azctl-capacity-uplink", f.order_uplink, ids::ORDER_UPLINK, app, Toggle::OrderUplink),
                    primary("azctl-capacity-order-button", ids::ORDER_PLAN, app, Act::PlanOrder),
                ])],
            ),
        ));
        col.add_child(ui::card_help(
            "azctl-capacity-provision",
            "azctl-capacity-provision-tip",
            Vec::new(),
            vcol(
                "",
                vec![
                    form_row(vec![
                        field("azctl-capacity-server", Field::ProvServer, s, app, ids::PROV_SERVER, "azctl-capacity-server-hint", 200.0),
                        field("azctl-capacity-block", Field::ProvBlock, s, app, ids::PROV_BLOCK, "b2", 70.0),
                        field("azctl-capacity-slot-field", Field::ProvSlot, s, app, ids::PROV_SLOT, "0", 50.0),
                        field("azctl-capacity-cloud-type", Field::ProvCloud, s, app, ids::PROV_CLOUD, "azctl-capacity-cloud-type-hint", 150.0),
                        field("azctl-capacity-location", Field::ProvLocation, s, app, ids::PROV_LOCATION, "", 80.0),
                        field("azctl-capacity-ipv4", Field::ProvIp, s, app, ids::PROV_IP, "", 130.0),
                    ]),
                    // a dedicated server's disks: the image's and the data's (a Cloud server's
                    // are its own)
                    form_row(vec![
                        field("azctl-capacity-boot-disk", Field::ProvBootDisk, s, app, ids::PROV_BOOT_DISK, "/dev/disk/by-id/…", 220.0),
                        field("azctl-capacity-data-disks", Field::ProvDataDisks, s, app, ids::PROV_DATA_DISKS, "/dev/sdb, /dev/sdc", 320.0),
                        field("azctl-capacity-meta-disk", Field::ProvMetaDisk, s, app, ids::PROV_META_DISK, "azctl-capacity-meta-disk-hint", 200.0),
                        field("azctl-capacity-host-key", Field::ProvHostKey, s, app, ids::PROV_HOST_KEY, "SHA256:…", 220.0),
                        primary("azctl-capacity-provision-button", ids::PROV_PLAN, app, Act::PlanProvision),
                    ]),
                    quiet(tr("azctl-capacity-provision-note")),
                ],
            ),
        ));
    } else {
        col.add_child(provider_setup_card(s, app));
    }
    col.add_child(ui::card_help(
        "azctl-capacity-overflow",
        "azctl-capacity-overflow-tip",
        Vec::new(),
        vcol(
            "",
            vec![form_row(vec![
                field(
                    "azctl-capacity-s3-endpoint",
                    Field::OvfEndpoint,
                    s,
                    app,
                    ids::OVF_ENDPOINT,
                    "https://s3.example.com",
                    280.0,
                ),
                field("azctl-capacity-bucket", Field::OvfBucket, s, app, ids::OVF_BUCKET, "azlin-overflow", 150.0),
                field("azctl-capacity-block-name", Field::OvfName, s, app, ids::OVF_NAME, "b-overflow", 110.0),
                field("azctl-capacity-layout", Field::OvfLayout, s, app, ids::OVF_LAYOUT, "2+1", 60.0),
                primary("azctl-capacity-overflow-button", ids::OVF_PLAN, app, Act::PlanOverflow),
            ])],
        ),
    ));
}

/// Each block's fill against the thresholds, and what azctl suggests.
fn capacity_blocks(col: &mut Dom, c: &CapacityDoc, app: &RefAny) {
    let th = &c.thresholds;
    let mark = |key: &str, share: f64| t_args(key, &[("p", Arg::from(format::percent(share)))]);
    col.add_child(hrow(
        "gap: 6px; padding-bottom: 8px;",
        vec![
            badge(mark("azctl-capacity-mark-target", th.fill_target), Tone::Muted),
            badge(mark("azctl-capacity-mark-warn", th.warn), Tone::Warn),
            badge(mark("azctl-capacity-mark-order", th.order), Tone::Bad),
            badge(mark("azctl-capacity-mark-stop", th.stop_placing), Tone::Bad),
            ui::info("azctl-capacity-thresholds-tip"),
        ],
    ));
    for b in &c.blocks {
        let tone = level_tone(&b.level);
        let body = vcol(
            "",
            vec![
                ui::meter(
                    b.fill,
                    &[th.warn, th.order, th.stop_placing],
                    tone,
                    &t_args("azctl-overview-fill-of", &[("block", Arg::from(&b.name))]),
                ),
                facts(vec![
                    ("azctl-overview-fill", format::percent(b.fill)),
                    (
                        "azctl-capacity-used",
                        t_args(
                            "azctl-capacity-used-value",
                            &[
                                ("used", Arg::from(format::bytes(b.used_bytes))),
                                ("total", Arg::from(format::bytes(b.total_bytes))),
                            ],
                        ),
                    ),
                    ("azctl-capacity-sellable", format::bytes(b.sellable_bytes)),
                    ("azctl-capacity-quota-sold", format::bytes(b.quota_sold_bytes)),
                    (
                        "azctl-capacity-growth",
                        t_args(
                            "azctl-capacity-growth-value",
                            &[("bytes", Arg::from(format::rate(b.growth_bytes_per_day).replace("/s", "")))],
                        ),
                    ),
                    (
                        "azctl-capacity-order-by",
                        match b.order_by.as_deref() {
                            Some("now") => t("azctl-capacity-now"),
                            Some(d) => t_args("azctl-capacity-by", &[("date", Arg::from(d))]),
                            None => t("azctl-capacity-no-growth"),
                        },
                    ),
                    (
                        "azctl-overview-layout",
                        t_args(
                            "azctl-capacity-layout-value",
                            &[
                                ("k", Arg::from(b.k)),
                                ("m", Arg::from(b.m)),
                                ("nodes", Arg::from(b.nodes)),
                                ("backend", Arg::from(&b.backend)),
                            ],
                        ),
                    ),
                ]),
            ],
        );
        col.add_child(card_with(
            &t_args("azctl-overview-block", &[("name", Arg::from(&b.name))]),
            vec![badge(crate::plain::capacity_level(&b.level), tone)],
            body,
        ));
    }
    if !c.suggestions.is_empty() {
        let mut list = vcol("", Vec::new()).with_id(ids::id(ids::SUGGESTIONS));
        for (i, sug) in c.suggestions.iter().enumerate() {
            list.add_child(hrow(
                "gap: 8px; padding: 4px 0px;",
                vec![
                    badge(crate::plain::capacity_level(&sug.level), level_tone(&sug.level)),
                    text(format!("{}: {}", sug.block, sug.message)),
                    ui::spacer(),
                    primary("azctl-capacity-plan", &format!("suggestion-{i}"), app, Act::Suggestion(i)),
                ],
            ));
        }
        col.add_child(ui::card_help(
            "azctl-capacity-what-to-do",
            "azctl-capacity-what-to-do-tip",
            Vec::new(),
            list,
        ));
    }
}

/// Each server provider's servers, each marked when it is one of ours.
fn provider_tables(col: &mut Dom, d: &azctl::api::ProvidersStatusDoc, app: &RefAny) {
    for (i, p) in d.providers.iter().enumerate() {
        let pad = if i == 0 { "font-weight: 600;" } else { "font-weight: 600; padding-top: 8px;" };
        col.add_child(para(format!("{} ({})", p.name, p.label), pad));
        if let Some(e) = &p.error {
            col.add_child(quiet(t_args("azctl-capacity-provider-error", &[("error", Arg::from(e))])));
        }
        let rows = p
            .servers
            .iter()
            .map(|r| {
                let x = &r.server;
                Row::texts(vec![
                    format!("#{}", x.id),
                    x.ip.clone(),
                    x.product.clone(),
                    x.datacenter.clone().unwrap_or_else(|| x.location.clone()),
                    x.status.clone(),
                    yes_no(x.cancelled),
                    or_dash(r.ours.as_deref()),
                ])
            })
            .collect();
        col.add_child(table(
            &format!("provider-{}", p.name),
            &[
                ("azctl-capacity-col-server", 13.0),
                ("azctl-capacity-col-ip", 17.0),
                ("azctl-capacity-col-product", 15.0),
                ("azctl-capacity-col-dc", 13.0),
                ("azctl-capacity-col-status", 14.0),
                ("azctl-capacity-col-cancelled", 12.0),
                ("azctl-capacity-col-ours", 16.0),
            ],
            rows,
            app,
        ));
    }
    col.add_child(quiet(t_args("azctl-capacity-api-calls", &[("n", Arg::from(d.calls))])));
}

// ==== Logs ====

/// The rows of the logs table: the fetched events, then what `--follow` brought (newer ids).
pub(crate) fn log_rows(s: &AzCtl) -> Vec<LogEvent> {
    let mut rows: Vec<LogEvent> = match s.doc("logs").map(|d| &d.body) {
        Some(Body::Logs(l)) => l.events.clone(),
        _ => Vec::new(),
    };
    let newest = rows.iter().filter_map(|e| e.id).max().unwrap_or(0);
    rows.extend(
        s.follow
            .events
            .iter()
            .filter(|e| e.id.is_none_or(|id| id > newest))
            .cloned(),
    );
    rows
}

/// The Logs page: Events (the filters, the table, the rollups, a trace), Node log (one node's
/// ring, its own log and boots) or Operator actions (the audit).
fn logs(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    match s.filters.section(Page::Logs) {
        place::LOGS_NODE => {
            col.add_child(form_row(vec![field(
                "azctl-logs-node",
                Field::LogsNode,
                s,
                app,
                ids::LOGS_NODE,
                "n1",
                110.0,
            )]));
            log_ring(&mut col, s);
            crate::cover::node_log(&mut col, s, app);
        }
        place::LOGS_AUDIT => crate::cover::audit(&mut col, s, app),
        _ => log_events(&mut col, s, app),
    }
    col
}

/// One node's live log ring (`logs --node`).
fn log_ring(col: &mut Dom, s: &AzCtl) {
    let Some(Body::Logs(l)) = s.doc("logs").map(|d| &d.body) else {
        return;
    };
    let Some(ring) = &l.ring else {
        return;
    };
    let mut lines = vcol("max-height: 320px; overflow-y: auto;", Vec::new()).with_id(ids::id(ids::RING));
    if let Some(e) = &ring.error {
        lines.add_child(quiet(t_args("azctl-logs-ring-unavailable", &[("error", Arg::from(e))])));
    }
    let skip = ring.lines.len().saturating_sub(200);
    for line in ring.lines.iter().skip(skip) {
        lines.add_child(para(line.clone(), look::MONO));
    }
    col.add_child(ui::card_help(
        &t_args("azctl-logs-ring", &[("node", Arg::from(&ring.node))]),
        "azctl-logs-ring-tip",
        Vec::new(),
        lines,
    ));
}

/// The events: the filters, Follow, a trace by request id, the rollups, the table.
fn log_events(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let following = s.follow.job.is_some();
    col.add_child(form_row(vec![
        vcol(
            "",
            vec![
                para(tr("azctl-logs-since"), look::FIELD_LABEL),
                segmented(&LOG_SINCE, s.filters.logs_since, ids::LOGS_SINCE, app, Seg::LogsSince),
            ],
        ),
        vcol(
            "",
            vec![
                para(tr("azctl-logs-level"), look::FIELD_LABEL),
                segmented(&LOG_LEVELS, s.filters.logs_level, ids::LOGS_LEVEL, app, Seg::LogsLevel),
            ],
        ),
        field("azctl-logs-node", Field::LogsNode, s, app, ids::LOGS_NODE, "n1", 110.0),
        if following {
            icon_button("azctl-logs-stop", "stop", ids::FOLLOW, app, Act::FollowStop)
        } else {
            icon_button("azctl-logs-follow", "play_arrow", ids::FOLLOW, app, Act::FollowStart)
        },
        field("azctl-logs-request-id", Field::TraceId, s, app, ids::TRACE_ID, "n1-4711", 120.0),
        button("azctl-logs-trace", ids::TRACE_RUN, app, Act::Trace),
    ]));
    if let Some(f) = &s.follow.error {
        col.add_child(ui::error_banner(s, app, "azctl-logs-following", "azctl-logs-following", f));
    }
    let doc = slot(s, app, "logs", "azctl-logs-slot", col);
    if doc.is_none() && s.follow.events.is_empty() {
        col.add_child(pending(s, "logs", "azctl-logs-slot"));
    }
    if let Some(Body::Logs(l)) = doc.map(|d| &d.body) {
        if l.truncated {
            col.add_child(quiet(tr("azctl-logs-capped")));
        }
        if !l.rollups.is_empty() {
            let rows = l
                .rollups
                .iter()
                .map(|r| {
                    Row::texts(vec![
                        r.day.clone(),
                        r.node.clone(),
                        r.level.clone(),
                        r.kind.clone(),
                        r.count.to_string(),
                        or_dash(r.sample.as_deref()),
                    ])
                })
                .collect();
            col.add_child(ui::card_help(
                "azctl-logs-rollups",
                "azctl-logs-rollups-tip",
                Vec::new(),
                table(
                    "rollups",
                    &[
                        ("azctl-logs-col-day", 12.0),
                        ("azctl-logs-col-node", 8.0),
                        ("azctl-logs-col-level", 8.0),
                        ("azctl-logs-col-kind", 18.0),
                        ("azctl-logs-col-count", 8.0),
                        ("azctl-logs-col-sample", 46.0),
                    ],
                    rows,
                    app,
                ),
            ));
        }
    }
    let rows = log_rows(s);
    if !rows.is_empty() || doc.is_some() {
        let width = ui::content_width(s);
        let message_w = (width - 150.0 - 70.0 - 70.0 - 150.0 - 60.0 - 24.0).max(200.0);
        let cells: Vec<Vec<(String, f64)>> = rows
            .iter()
            .map(|e| {
                #[allow(clippy::cast_precision_loss)] // unix seconds and counts
                let (at, count) = (e.at as f64, e.count as f64);
                vec![
                    (format::utc(e.at).trim_end_matches(" UTC").to_string(), at),
                    (e.node.clone(), 0.0),
                    (e.level.clone(), 0.0),
                    (e.kind.clone(), 0.0),
                    (e.message.clone(), 0.0),
                    (e.count.to_string(), count),
                ]
            })
            .collect();
        let rollups = match doc.map(|d| &d.body) {
            Some(Body::Logs(l)) => l.rollups.len(),
            _ => 0,
        };
        let capped = matches!(doc.map(|d| &d.body), Some(Body::Logs(l)) if l.truncated);
        let height = logs_table_height(s.window.1, rollups, capped, s.follow.error.is_some());
        let mut title = t_args("azctl-logs-events-count", &[("n", Arg::from(rows.len()))]);
        if following {
            title.push(' ');
            title.push_str(&t_args(
                "azctl-logs-following-lines",
                &[("n", Arg::from(s.follow.lines))],
            ));
        }
        col.add_child(card(
            &title,
            data_table(
                s,
                app,
                ids::LOGS_TABLE,
                "azctl-logs-events",
                &[
                    ("azctl-logs-col-time", 150.0, false),
                    ("azctl-logs-col-node", 70.0, false),
                    ("azctl-logs-col-level", 70.0, false),
                    ("azctl-logs-col-kind", 150.0, false),
                    ("azctl-logs-col-message", message_w, false),
                    ("azctl-logs-col-count", 60.0, true),
                ],
                cells,
                (width - 24.0, height),
            )
            .with_context_menu(ui::table_menu(
                app,
                ids::LOGS_TABLE,
                &[
                    ("azctl-menu-copy-row", RowAct::Copy),
                    ("azctl-menu-node-log", RowAct::NodeLog),
                    ("azctl-menu-node-disks", RowAct::NodeDisks),
                ],
            )),
        ));
    }
    let mut tr_col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::TRACE));
    if let Some(Body::Trace(t)) = slot(s, app, "trace", "azctl-logs-trace-slot", &mut tr_col).map(|d| &d.body) {
        let rows: Vec<Row> = t
            .events
            .iter()
            .map(|e| {
                Row::texts(vec![
                    format::utc(e.at),
                    e.node.clone(),
                    e.level.clone(),
                    e.kind.clone(),
                    e.message.clone(),
                ])
            })
            .collect();
        tr_col.add_child(table(
            "trace-events",
            &[
                ("azctl-logs-col-time", 22.0),
                ("azctl-logs-col-node", 8.0),
                ("azctl-logs-col-level", 8.0),
                ("azctl-logs-col-kind", 16.0),
                ("azctl-logs-col-message", 46.0),
            ],
            rows,
            app,
        ));
        for r in &t.ring {
            tr_col.add_child(para(
                t_args("azctl-logs-ring-line", &[("node", Arg::from(&r.node)), ("line", Arg::from(&r.line))]),
                look::MONO,
            ));
        }
        if t.events.is_empty() && t.ring.is_empty() {
            tr_col.add_child(quiet(t_args(
                "azctl-logs-trace-nothing",
                &[("id", Arg::from(&t.request_id))],
            )));
        }
        col.add_child(card(
            &t_args("azctl-logs-trace-of", &[("id", Arg::from(&t.request_id))]),
            tr_col,
        ));
    } else if s.slots.contains_key("trace") {
        col.add_child(tr_col);
    }
}

// ==== Disks ====

fn disk_state_tone(state: &str) -> Tone {
    match state {
        "ok" => Tone::Ok,
        "unhealthy" => Tone::Warn,
        "failed" => Tone::Bad,
        _ => Tone::Muted,
    }
}

/// A disk as the Disks page shows it: its SMART row, its life row, its node's view of it.
struct DiskView<'a> {
    node: &'a str,
    label: &'a str,
    smart: Option<&'a model::DiskHealth>,
    life: Option<&'a crate::servers::LifeRowBody>,
    status: Option<&'a model::NodeDisk>,
}

impl DiskView<'_> {
    /// The disk's state in a word and its tone: the SMART state first, then the node's word,
    /// then the lifecycle.
    fn state(&self) -> (String, Tone) {
        if let Some(x) = self.smart {
            if x.state != "ok" {
                return (crate::plain::smart_state(&x.state), disk_state_tone(&x.state));
            }
        }
        if let Some(st) = self.status {
            if st.failed {
                return (t("azctl-word-failed"), Tone::Bad);
            }
            if st.evacuating {
                return (t("azctl-disks-evacuating"), Tone::Warn);
            }
        }
        if let Some(l) = self.life {
            let tone = match l.level.as_deref() {
                Some("out-now" | "drain") => Tone::Bad,
                Some("suspect") => Tone::Warn,
                _ => crate::servers::life_tone(&l.lifecycle),
            };
            return (crate::plain::lifecycle(&l.lifecycle), tone);
        }
        match self.smart {
            Some(x) => (crate::plain::smart_state(&x.state), disk_state_tone(&x.state)),
            None => (t("azctl-disks-unknown"), Tone::Muted),
        }
    }

    /// Whether the filter (`pages::DISK_FILTERS`) shows the disk.
    fn shown(&self, filter: usize) -> bool {
        let lifecycle = self.life.map_or("", |l| l.lifecycle.as_str());
        let level = self.life.and_then(|l| l.level.as_deref()).unwrap_or("");
        match filter {
            1 => {
                self.smart.is_some_and(|x| x.state != "ok")
                    || self.status.is_some_and(|st| st.failed)
                    || matches!(level, "suspect" | "drain" | "out-now")
                    || matches!(
                        lifecycle,
                        "burn-in-failed" | "suspect" | "drain-advised" | "safe-to-remove" | "unknown"
                    )
                    || self.life.is_some_and(|l| {
                        l.hot || l.smart.as_ref().is_some_and(|m| m.passed == Some(false))
                    })
            }
            2 => {
                matches!(lifecycle, "burn-in" | "untested")
                    || self
                        .life
                        .and_then(|l| l.burnin.as_ref())
                        .is_some_and(|b| b.result.is_none())
            }
            3 => {
                matches!(lifecycle, "draining" | "drained" | "out" | "safe-to-remove")
                    || self.life.is_some_and(|l| l.map_state.as_deref() == Some("draining"))
                    || self.status.is_some_and(|st| st.evacuating)
            }
            _ => true,
        }
    }
}

/// The Disks page: every disk as a box (or the SMART table), the filters, a node's disks with
/// evacuate and rebalance.
fn disks(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    if s.filters.section(Page::Disks) == place::DISKS_LOCATE {
        locate_page(&mut col, s, app);
        return col;
    }
    disks_list(&mut col, s, app);
    col
}

/// Every disk as boxes or a table (all, the problems, the burn-ins, the drains), and a node's
/// disks: Servers & disks' Disks, with the disks' tests, health and removals under it.
pub(crate) fn disks_list(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let doc = slot(s, app, "disks", "azctl-disks-slot", col);
    let boxes = s.filters.disks_view == 0;
    let mut controls = Vec::new();
    if boxes {
        controls.push(vcol(
            "",
            vec![
                para(tr("azctl-disks-filter"), look::FIELD_LABEL),
                segmented(&DISK_FILTERS, s.filters.disks_filter, ids::DISKS_FILTER, app, Seg::DisksFilter),
            ],
        ));
    }
    controls.push(vcol(
        "",
        vec![
            para(tr("azctl-disks-view"), look::FIELD_LABEL),
            segmented(&DISK_VIEWS, s.filters.disks_view, ids::DISKS_VIEW, app, Seg::DisksView),
        ],
    ));
    controls.push(ui::info("azctl-disks-filters-tip"));
    col.add_child(form_row(controls));
    match doc.map(|d| &d.body) {
        Some(Body::Disks(d)) if boxes => disk_boxes(col, s, app, d),
        Some(Body::Disks(d)) => disks_table(col, s, app, d),
        _ => col.add_child(pending(s, "disks", "azctl-disks-slot")),
    }
    let picked = s.picked_disk();
    let node = picked
        .as_ref()
        .map(|(n, _)| n.clone())
        .unwrap_or_else(|| s.forms.get(Field::DiskNode).trim().to_string());
    let mut actions = vec![field("azctl-disks-node", Field::DiskNode, s, app, "disk-node", "n1", 80.0)];
    if let Some((n, d)) = &picked {
        actions.push(quiet(t_args(
            "azctl-disks-picked",
            &[("node", Arg::from(n)), ("disk", Arg::from(d))],
        )));
    }
    if node.is_empty() {
        actions.push(unable("azctl-disks-show", "azctl-disks-pick-or-type", ids::DISK_STATUS));
        actions.push(unable("azctl-disks-rebalance", "azctl-disks-pick-or-type", ids::DISK_REBALANCE));
    } else {
        actions.push(button("azctl-disks-show", ids::DISK_STATUS, app, Act::DiskStatus));
        actions.push(button("azctl-disks-rebalance", ids::DISK_REBALANCE, app, Act::PlanRebalance));
    }
    match &picked {
        Some(_) => actions.push(primary("azctl-disks-evacuate", ids::DISK_EVACUATE, app, Act::PlanEvacuate)),
        None => actions.push(unable("azctl-disks-evacuate", "azctl-disks-pick-first", ids::DISK_EVACUATE)),
    }
    col.add_child(ui::card_help(
        "azctl-disks-a-node",
        "azctl-disks-a-node-tip",
        Vec::new(),
        vcol("", vec![form_row(actions)]),
    ));
    let mut nd = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::NODE_DISKS));
    if let Some(Body::DiskStatus(ds)) = slot(s, app, "disk-status", "azctl-disks-node-slot", &mut nd).map(|d| &d.body) {
        node_disks(&mut nd, ds, app);
        col.add_child(card(
            &t_args("azctl-disks-of", &[("node", Arg::from(&ds.node))]),
            nd,
        ));
    } else if s.slots.contains_key("disk-status") {
        col.add_child(nd);
    }
}

/// The tone of a shard's state as a node found it.
fn shard_tone(state: &str) -> Tone {
    match state {
        "ok" => Tone::Ok,
        "substitute" => Tone::Warn,
        "missing" | "unreachable" => Tone::Bad,
        _ => Tone::Muted,
    }
}

/// Disks / Locate: where an object's chunks or one chunk lie (the map's placement, what the
/// nodes hold, the spread against the rule, the off-site copy), and what a disk holds.
fn locate_page(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let run = if s.fetching("locate") {
        unable("azctl-locate-run", "azctl-network-check-runs", ids::LOCATE_RUN)
    } else {
        primary("azctl-locate-run", ids::LOCATE_RUN, app, Act::LocateObject)
    };
    col.add_child(ui::card_help(
        "azctl-locate-object",
        "azctl-locate-object-tip",
        Vec::new(),
        vcol(
            "min-width: 0px;",
            vec![
                form_row(vec![
                    field("azctl-locate-bucket", Field::LocateBucket, s, app, ids::LOCATE_BUCKET, "d-devtest", 160.0),
                    field("azctl-locate-key", Field::LocateKey, s, app, ids::LOCATE_KEY, "photos/2026/a.jpg", 280.0),
                    run,
                ]),
                form_row(vec![
                    field("azctl-locate-chunk", Field::LocateChunk, s, app, ids::LOCATE_CHUNK, "", 300.0),
                    button("azctl-locate-chunk-run", ids::LOCATE_CHUNK_RUN, app, Act::LocateChunk(String::new())),
                ]),
            ],
        ),
    ));
    let mut out = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCATE));
    match slot(s, app, "locate", "azctl-locate-slot", &mut out).map(|d| &d.body) {
        Some(Body::Locate(d)) => locate_result(&mut out, app, d),
        _ => {
            if !s.fetching("locate") && !s.slots.contains_key("locate") {
                out.add_child(quiet(tr("azctl-locate-nothing-yet")));
            }
        }
    }
    col.add_child(out);
    let mut disk = vcol("min-width: 0px;", Vec::new());
    if let Some(Body::LocateDisk(d)) = slot(s, app, "locate-disk", "azctl-locate-disk-slot", &mut disk).map(|d| &d.body) {
        locate_disk_result(&mut disk, app, d);
        col.add_child(card(
            &t_args(
                "azctl-locate-disk-of",
                &[("node", Arg::from(&d.node)), ("disk", Arg::from(&d.disk_tag))],
            ),
            disk,
        ));
    } else if s.slots.contains_key("locate-disk") {
        col.add_child(disk);
    }
}

/// A count of `n` chunks that are `what`: all of them in green, fewer in red.
fn of_all(n: u64, all: u64) -> Dom {
    let words = t_args("azctl-locate-of-all", &[("n", Arg::from(n)), ("all", Arg::from(all))]);
    badge(words, if n == all && all > 0 { Tone::Ok } else { Tone::Bad })
}

/// The spread in three badges: disks, servers, datacenters.
fn spread_badges(disks: u64, servers: u64, dcs: u64) -> Dom {
    hrow(
        "gap: 6px; flex-wrap: wrap;",
        vec![
            badge(t_args("azctl-locate-n-disks", &[("n", Arg::from(disks))]), Tone::Muted),
            badge(t_args("azctl-locate-n-servers", &[("n", Arg::from(servers))]), Tone::Muted),
            badge(t_args("azctl-locate-n-dcs", &[("n", Arg::from(dcs))]), Tone::Muted),
        ],
    )
}

/// The located object or chunk: the summary, the copy, then a card per chunk with its six
/// shards as boxes.
fn locate_result(col: &mut Dom, _app: &RefAny, d: &LocateDoc) {
    let chunks = d.chunks();
    let mut rows: Vec<(&str, Dom)> = Vec::new();
    if !d.bucket.is_empty() {
        rows.push(("azctl-locate-object-row", text(format!("{}/{}", d.bucket, d.key))));
        rows.push((
            "azctl-locate-version",
            text(t_args(
                "azctl-locate-version-value",
                &[("version", Arg::from(d.version)), ("size", Arg::from(format::bytes(i64::try_from(d.size).unwrap_or(i64::MAX))))],
            )),
        ));
        if let Some(when) = d.deleted_at {
            rows.push(("azctl-locate-deleted", badge(format::utc(when), Tone::Warn)));
        }
    }
    rows.push((
        "azctl-locate-rule",
        text(t_args(
            "azctl-locate-rule-value",
            &[
                ("name", Arg::from(&d.rule.name)),
                ("dc", Arg::from(u32::from(d.rule.max_per_dc))),
                ("server", Arg::from(u32::from(d.rule.max_per_server))),
                ("epoch", Arg::from(d.epoch)),
            ],
        )),
    ));
    if let Some(sm) = &d.summary {
        rows.push(("azctl-locate-chunks", text(sm.chunks.to_string())));
        rows.push(("azctl-locate-whole", of_all(sm.whole, sm.chunks)));
        rows.push(("azctl-locate-readable", of_all(sm.readable, sm.chunks)));
        rows.push(("azctl-locate-rule-kept", of_all(sm.rule_kept, sm.chunks)));
        rows.push(("azctl-locate-spread", spread_badges(sm.disks, sm.servers, sm.datacenters)));
    }
    if let Some(o) = &d.offsite {
        let mut cell = hrow("gap: 6px; align-items: center; flex-wrap: wrap;", vec![match o.present {
            Some(true) => badge(tr("azctl-locate-copy-present"), Tone::Ok),
            Some(false) => badge(tr("azctl-locate-copy-missing"), Tone::Bad),
            None => badge(tr("azctl-locate-copy-unknown"), Tone::Muted),
        }]);
        if let Some(target) = &o.target {
            cell.add_child(quiet(target.clone()));
        }
        if !o.detail.is_empty() {
            cell.add_child(quiet(o.detail.clone()));
        }
        rows.push(("azctl-locate-copy", cell));
    }
    let mut body = vcol("min-width: 0px;", vec![ui::facts_dom(rows)]);
    for e in &d.errors {
        body.add_child(ui::note(e.clone(), Tone::Warn));
    }
    col.add_child(ui::card_help("azctl-locate-result", "azctl-locate-result-tip", Vec::new(), body));
    for c in chunks {
        let mut head = vec![if c.whole {
            badge(tr("azctl-locate-whole-badge"), Tone::Ok)
        } else if c.readable {
            badge(tr("azctl-locate-readable-badge"), Tone::Warn)
        } else {
            badge(tr("azctl-locate-not-readable"), Tone::Bad)
        }];
        head.push(if c.spread.rule_kept {
            badge(tr("azctl-locate-rule-held"), Tone::Ok)
        } else {
            badge(tr("azctl-locate-rule-broken"), Tone::Bad)
        });
        let mut boxes = div(look::DISK_BOXES);
        for sh in &c.shards {
            let mut b = vcol(
                &format!("{} {}", look::DISK_BOX, shard_tone(&sh.state).css()),
                vec![
                    para(t_args("azctl-locate-pos", &[("pos", Arg::from(u32::from(sh.pos)))]), look::DISK_BOX_SMALL),
                    para(format!("{} / {}", sh.server_name, sh.disk_tag), look::DISK_BOX_LABEL),
                    para(sh.dc_name.clone(), look::DISK_BOX_SMALL),
                    para(sh.state.clone(), look::DISK_BOX_SMALL),
                ],
            );
            if let Some(at) = sh.at.filter(|a| *a != sh.disk) {
                b.add_child(para(t_args("azctl-locate-held-on", &[("disk", Arg::from(at))]), look::DISK_BOX_SMALL));
            }
            boxes.add_child(b);
        }
        let mut body = vcol("min-width: 0px;", vec![boxes]);
        body.add_child(ui::facts_dom(vec![
            (
                "azctl-locate-spread",
                spread_badges(u64::from(c.spread.disks), u64::from(c.spread.servers), u64::from(c.spread.datacenters)),
            ),
            (
                "azctl-locate-most-on-one",
                text(t_args(
                    "azctl-locate-most-on-one-value",
                    &[
                        ("disk", Arg::from(u32::from(c.spread.max_per_disk))),
                        ("server", Arg::from(u32::from(c.spread.max_per_server))),
                        ("dc", Arg::from(u32::from(c.spread.max_per_dc))),
                    ],
                )),
            ),
            ("azctl-locate-asked", text(c.asked.clone().unwrap_or_else(|| "-".to_string()))),
        ]));
        for e in &c.errors {
            body.add_child(ui::note(e.clone(), Tone::Warn));
        }
        let short: String = c.chunk.chars().take(12).collect();
        col.add_child(ui::card_help(
            &t_args("azctl-locate-chunk-title", &[("chunk", Arg::from(short)), ("pg", Arg::from(c.pg))]),
            "azctl-locate-chunk-tip",
            head,
            body,
        ));
    }
}

/// What a disk holds: the totals and a page of its live shards; a row's menu locates its chunk.
fn locate_disk_result(col: &mut Dom, app: &RefAny, d: &LocateDiskDoc) {
    col.add_child(ui::facts_dom(vec![
        ("azctl-locate-total-shards", text(d.total_shards.to_string())),
        ("azctl-locate-groups", text(d.groups.to_string())),
        (
            "azctl-locate-shown",
            text(if d.more {
                t_args(
                    "azctl-locate-shown-more",
                    &[("n", Arg::from(d.shown)), ("pg", Arg::from(d.next_pg.unwrap_or(0)))],
                )
            } else {
                d.shown.to_string()
            }),
        ),
    ]));
    let rows = d
        .entries
        .iter()
        .map(|e| {
            Row::texts(vec![
                e.pg.to_string(),
                e.chunk.clone(),
                e.pos.to_string(),
                format::bytes(i64::try_from(e.len).unwrap_or(i64::MAX)),
                e.epoch.to_string(),
            ])
            .with_menu(vec![(t("azctl-locate-chunk-run"), Act::LocateChunk(e.chunk.clone()))])
        })
        .collect();
    col.add_child(table(
        "locate-disk-table",
        &[
            ("azctl-locate-col-group", 10.0),
            ("azctl-locate-col-chunk", 50.0),
            ("azctl-locate-col-position", 10.0),
            ("azctl-locate-col-bytes", 15.0),
            ("azctl-prices-map-epoch", 15.0),
        ],
        rows,
        app,
    ));
    for e in &d.errors {
        col.add_child(ui::note(e.clone(), Tone::Warn));
    }
}

/// Every disk as a box, grouped by node: the SMART rows, the life rows the map knows, the node's
/// own view when it was read.
fn disk_boxes(col: &mut Dom, s: &AzCtl, app: &RefAny, d: &DisksDoc) {
    let mut views: std::collections::BTreeMap<(&str, &str), DiskView<'_>> = std::collections::BTreeMap::new();
    for x in &d.disks {
        views.insert(
            (x.node.as_str(), x.disk.as_str()),
            DiskView {
                node: &x.node,
                label: &x.disk,
                smart: Some(x),
                life: None,
                status: None,
            },
        );
    }
    if let Some(life) = crate::servers::life_doc(s) {
        for l in life.disks.iter().filter(|l| l.unverified.is_none() && !l.label.is_empty()) {
            views
                .entry((l.node.as_str(), l.label.as_str()))
                .or_insert(DiskView {
                    node: &l.node,
                    label: &l.label,
                    smart: None,
                    life: None,
                    status: None,
                })
                .life = Some(l);
        }
    }
    if let Some(Body::DiskStatus(ds)) = s.doc("disk-status").map(|x| &x.body) {
        for st in &ds.disks {
            if let Some(v) = views.get_mut(&(ds.node.as_str(), st.label.as_str())) {
                v.status = Some(st);
            }
        }
    }
    let shown: Vec<&DiskView<'_>> = views.values().filter(|v| v.shown(s.filters.disks_filter)).collect();
    let nodes = shown.iter().map(|v| v.node).collect::<std::collections::BTreeSet<_>>();
    let problems = views.values().filter(|v| v.shown(1)).count();
    let head = vec![if problems == 0 {
        badge(tr("azctl-word-all-ok"), Tone::Ok)
    } else {
        badge(t_args("azctl-disks-not-ok", &[("n", Arg::from(problems))]), Tone::Bad)
    }];
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::DISK_BOXES));
    if shown.is_empty() {
        body.add_child(quiet(tr("azctl-disks-none-shown")));
    }
    for node in nodes {
        body.add_child(para(node.to_string(), look::DISK_NODE));
        let mut row = div(look::DISK_BOXES);
        for v in shown.iter().filter(|v| v.node == node) {
            row.add_child(disk_box(app, v));
        }
        body.add_child(row);
    }
    col.add_child(ui::card_help(
        &t_args(
            "azctl-disks-boxes",
            &[("n", Arg::from(views.len())), ("nodes", Arg::from(views.values().map(|v| v.node).collect::<std::collections::BTreeSet<_>>().len()))],
        ),
        "azctl-disks-boxes-tip",
        head,
        body,
    ));
}

/// A disk's box: its name, its state, its bay; a click opens its details in a window.
fn disk_box(app: &RefAny, v: &DiskView<'_>) -> Dom {
    let (word, tone) = v.state();
    let mut anchor = vcol(
        &format!("{} {}", look::DISK_BOX, tone.css()),
        vec![para(v.label.to_string(), look::DISK_BOX_LABEL), para(word, look::DISK_BOX_SMALL)],
    );
    if let Some(l) = v.life {
        if !l.slot.is_empty() {
            anchor.add_child(para(l.slot.clone(), look::DISK_BOX_SMALL));
        }
    }
    let anchor = anchor.with_id(ids::id(&format!("disk-box-{}-{}", slug(v.node), slug(v.label))));
    Popover::create(anchor, disk_details(app, v)).dom()
}

/// What a disk's window shows: every fact the three documents hold, then the actions.
fn disk_details(app: &RefAny, v: &DiskView<'_>) -> Dom {
    let (word, tone) = v.state();
    let mut rows: Vec<(&str, Dom)> = vec![("azctl-disks-state", badge(word, tone))];
    if let Some(l) = v.life {
        if !l.slot.is_empty() {
            rows.push(("azctl-disks-bay", text(l.slot.clone())));
        }
        if !l.serial.is_empty() {
            rows.push(("azctl-servers-col-serial", text(l.serial.clone())));
        }
        if !l.model.is_empty() {
            rows.push(("azctl-disks-model", text(l.model.clone())));
        }
        rows.push((
            "azctl-disks-lifecycle",
            badge(crate::plain::lifecycle(&l.lifecycle), crate::servers::life_tone(&l.lifecycle)),
        ));
        if let Some(level) = &l.level {
            let mut health = vcol("min-width: 0px;", vec![text(level.clone())]);
            if !l.reasons.is_empty() {
                health.add_child(quiet(l.reasons.join("; ")));
            }
            if l.hot {
                health.add_child(badge(tr("azctl-servers-hot"), Tone::Warn));
            }
            rows.push(("azctl-disks-health", health));
        }
        if let Some(b) = &l.burnin {
            rows.push(("azctl-servers-col-burnin", text(crate::servers::burnin_text(b))));
        }
        if let Some(bytes) = l.live_bytes {
            rows.push(("azctl-disks-live-data", text(format::bytes(i64::try_from(bytes).unwrap_or(i64::MAX)))));
        }
        if let Some(p) = &l.safe_to_remove {
            rows.push(("azctl-disks-safe-to-remove", badge(p.clone(), Tone::Bad)));
        }
        if l.stale {
            rows.push(("azctl-disks-row", badge(tr("azctl-servers-stale"), Tone::Warn)));
        }
    }
    if let Some(x) = v.smart {
        let opt = |v: Option<i64>| v.map_or_else(|| "-".to_string(), |v| v.to_string());
        rows.push(("azctl-disks-smart-state", text(x.state.clone())));
        rows.push(("azctl-disks-col-pending", text(opt(x.pending))));
        rows.push(("azctl-disks-col-realloc", text(opt(x.reallocated))));
        rows.push(("azctl-disks-col-temp", text(opt(x.temp_c))));
        rows.push(("azctl-disks-col-hours", text(opt(x.power_on_hours))));
        rows.push(("azctl-disks-col-io-errors", text(x.io_errors.to_string())));
        rows.push(("azctl-disks-col-seen", text(format::utc(x.at))));
    }
    if let Some(st) = v.status {
        rows.push((
            "azctl-disks-col-used",
            text(format!("{} / {}", format::bytes(st.used), format::bytes(st.total))),
        ));
    }
    let stem = format!("box-{}-{}", slug(v.node), slug(v.label));
    let (node, disk) = (v.node.to_string(), v.label.to_string());
    let mut actions = vec![
        button("azctl-disks-show", &format!("{stem}-show"), app, Act::DiskStatusOf(node.clone())),
        button("azctl-disks-rebalance", &format!("{stem}-rebalance"), app, Act::PlanRebalanceOf(node.clone())),
        primary(
            "azctl-disks-evacuate",
            &format!("{stem}-evacuate"),
            app,
            Act::PlanEvacuateOf {
                node: node.clone(),
                disk: disk.clone(),
            },
        ),
        button("azctl-menu-node-log", &format!("{stem}-log"), app, Act::LogsOf(node.clone())),
        button(
            "azctl-locate-disk-button",
            &format!("{stem}-shards"),
            app,
            Act::LocateDisk {
                node: node.clone(),
                disk: disk.clone(),
            },
        ),
    ];
    if let Some(l) = v.life {
        let in_use = matches!(l.map_state.as_deref(), Some("in" | "draining"));
        match l.lifecycle.as_str() {
            "burn-in" => actions.push(button(
                "azctl-servers-stop",
                &format!("{stem}-stop"),
                app,
                Act::PlanDiskBurninAbort {
                    node: node.clone(),
                    disk: disk.clone(),
                },
            )),
            "untested" | "burn-in-failed" | "ready" if !in_use => actions.push(button(
                "azctl-servers-burn-in",
                &format!("{stem}-burnin"),
                app,
                Act::PlanDiskBurnin {
                    node: node.clone(),
                    disk: disk.clone(),
                },
            )),
            _ => {}
        }
    }
    vcol(
        look::DISK_POP,
        vec![
            para(format!("{node} / {disk}"), "font-weight: 600; font-size: 14px; padding-bottom: 6px;"),
            ui::facts_dom(rows),
            form_row(actions),
        ],
    )
}

/// The events table's viewport height: the page under the filters, less the rollups card, the
/// capped line and the follow error when they show.
pub(crate) fn logs_table_height(window_h: f32, rollup_rows: usize, capped: bool, follow_error: bool) -> f32 {
    // the page's padding, its head, the filters' row, the card's band and padding, the status bar
    let mut taken = 232.0;
    if rollup_rows > 0 {
        #[allow(clippy::cast_precision_loss)] // a count of rollups
        let rows = rollup_rows as f32;
        taken += 72.0 + 24.0 * rows;
    }
    if capped {
        taken += 22.0;
    }
    if follow_error {
        taken += 64.0;
    }
    (window_h - taken).max(220.0)
}

/// The disks table's viewport: its card's width, a row per disk up to a screen's worth.
pub(crate) fn disks_table_viewport(content_w: f32, rows: usize) -> (f32, f32) {
    #[allow(clippy::cast_precision_loss)] // a count of disks
    let height = (34.0 + 24.0 * rows as f32).clamp(120.0, 340.0);
    ((content_w - 24.0).max(200.0), height)
}

fn disks_table(col: &mut Dom, s: &AzCtl, app: &RefAny, d: &DisksDoc) {
    let width = ui::content_width(s);
    let cells: Vec<Vec<(String, f64)>> = d
        .disks
        .iter()
        .map(|x| {
            #[allow(clippy::cast_precision_loss)] // small counts
            let n = |v: i64| (v.to_string(), v as f64);
            let opt = |v: Option<i64>| match v {
                #[allow(clippy::cast_precision_loss)] // small counts
                Some(v) => (v.to_string(), v as f64),
                None => ("-".to_string(), -1.0),
            };
            vec![
                (x.node.clone(), 0.0),
                (x.disk.clone(), 0.0),
                (x.state.clone(), 0.0),
                opt(x.pending),
                opt(x.reallocated),
                opt(x.temp_c),
                opt(x.power_on_hours),
                n(x.io_errors),
                (format::utc(x.at), 0.0),
            ]
        })
        .collect();
    let failed = d.disks.iter().filter(|x| x.state != "ok").count();
    let (table_w, height) = disks_table_viewport(width, d.disks.len());
    let seen_w = (table_w - 630.0).max(200.0);
    col.add_child(ui::card_help(
        &t_args("azctl-disks-worst-first", &[("n", Arg::from(d.disks.len()))]),
        "azctl-disks-worst-first-tip",
        vec![if failed == 0 {
            badge(tr("azctl-word-all-ok"), Tone::Ok)
        } else {
            badge(t_args("azctl-disks-not-ok", &[("n", Arg::from(failed))]), disk_state_tone("failed"))
        }],
        data_table(
            s,
            app,
            ids::DISKS_TABLE,
            "azctl-disks-table-name",
            &[
                ("azctl-overview-col-node", 70.0, false),
                ("azctl-overview-col-disk", 120.0, false),
                ("azctl-overview-col-state", 90.0, false),
                ("azctl-disks-col-pending", 70.0, true),
                ("azctl-disks-col-realloc", 70.0, true),
                ("azctl-disks-col-temp", 60.0, true),
                ("azctl-disks-col-hours", 70.0, true),
                ("azctl-disks-col-io-errors", 80.0, true),
                ("azctl-disks-col-seen", seen_w, false),
            ],
            cells,
            (table_w, height),
        )
        .with_context_menu(ui::table_menu(
            app,
            ids::DISKS_TABLE,
            &[
                ("azctl-menu-copy-row", RowAct::Copy),
                ("azctl-menu-node-disks", RowAct::NodeDisks),
                ("azctl-menu-node-log", RowAct::NodeLog),
            ],
        )),
    ));
}

fn node_disks(col: &mut Dom, d: &DiskStatusDoc, app: &RefAny) {
    let rows = d
        .disks
        .iter()
        .map(|x| Row {
            label: format!("{} {}", x.label, if x.failed { "failed" } else { "ok" }),
            cells: vec![
                text(x.label.clone()),
                text(format::bytes(x.used)),
                text(format::bytes(x.total)),
                if x.failed {
                    badge(tr("azctl-word-failed"), Tone::Bad)
                } else if x.evacuating {
                    badge(tr("azctl-disks-evacuating"), Tone::Warn)
                } else {
                    badge(tr("azctl-word-ok"), Tone::Ok)
                },
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    col.add_child(table(
        "node-disks-table",
        &[
            ("azctl-overview-col-disk", 30.0),
            ("azctl-disks-col-used", 22.0),
            ("azctl-disks-col-total", 22.0),
            ("azctl-overview-col-state", 26.0),
        ],
        rows,
        app,
    ));
    for e in &d.evacuations {
        let mut words = t_args(
            "azctl-disks-evacuation",
            &[
                ("disk", Arg::from(&e.label)),
                ("state", Arg::from(&e.state)),
                ("pieces", Arg::from(e.moved)),
                ("bytes", Arg::from(format::bytes(e.bytes))),
            ],
        );
        if let Some(x) = &e.error {
            words.push_str(": ");
            words.push_str(x);
        }
        col.add_child(text(words));
    }
    if !d.evacuated.is_empty() {
        col.add_child(text(t_args(
            "azctl-disks-evacuated",
            &[("disks", Arg::from(d.evacuated.join(", ")))],
        )));
    }
    if d.rebalancing {
        col.add_child(text(tr("azctl-disks-rebalancing")));
    } else if let Some(r) = &d.last_rebalance {
        col.add_child(quiet(t_args(
            "azctl-disks-last-rebalance",
            &[
                ("state", Arg::from(&r.state)),
                ("pieces", Arg::from(r.moved)),
                ("bytes", Arg::from(format::bytes(r.bytes))),
            ],
        )));
    }
}

// ==== Network ====

/// The Network page: Checks (DNS, reverse DNS, ping, TCP, /health), Speed, Failover, Firewalls
/// & vSwitch or Stale names.
fn network(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    match s.filters.section(Page::Network) {
        place::NETWORK_SPEED => network_speed(&mut col, s, app),
        place::NETWORK_FAILOVER => crate::cover::failover(&mut col, s, app),
        place::NETWORK_FIREWALLS => crate::netops::firewalls(&mut col, s, app),
        place::NETWORK_STALE => crate::netops::stale(&mut col, s, app),
        _ => network_checks(&mut col, s, app),
    }
    col
}

/// DNS, reverse DNS, ping, TCP and /health: the button and the last answer.
fn network_checks(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let f = &s.forms;
    let net_running = s.fetching("net");
    col.add_child(ui::card_help(
        "azctl-network-checks",
        "azctl-network-checks-tip",
        Vec::new(),
        form_row(vec![
            toggle("azctl-network-ping", f.net_ping, ids::NET_PING, app, Toggle::NetPing),
            if net_running {
                unable("azctl-network-check", "azctl-network-check-runs", ids::NET_RUN)
            } else {
                primary("azctl-network-check", ids::NET_RUN, app, Act::NetCheck)
            },
        ]),
    ));
    let mut net = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::NET));
    if let Some(Body::Net(n)) = slot(s, app, "net", "azctl-network-net-slot", &mut net).map(|d| &d.body) {
        if let Some(when) = checked_words(s, "net") {
            net.add_child(quiet(when));
        }
        net_tables(&mut net, n, app);
        col.add_child(card_with(
            "azctl-network-result",
            vec![if n.ok {
                badge(tr("azctl-word-all-ok"), Tone::Ok)
            } else {
                badge(tr("azctl-word-problems"), Tone::Bad)
            }],
            net,
        ));
    } else if s.slots.contains_key("net") {
        col.add_child(net);
    }
}

/// The speed test: its fields, the button and the last answer.
fn network_speed(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let f = &s.forms;
    let speed_running = s.fetching("speed");
    col.add_child(ui::card_help(
        "azctl-network-speed",
        "azctl-network-speed-tip",
        Vec::new(),
        form_row(vec![
            field("azctl-network-object-size", Field::SpeedSize, s, app, ids::SPEED_SIZE, "8MB", 80.0),
            field("azctl-network-objects", Field::SpeedCount, s, app, ids::SPEED_COUNT, "3", 60.0),
            toggle("azctl-network-every-node", f.speed_nodes, ids::SPEED_NODES, app, Toggle::SpeedNodes),
            if speed_running {
                unable("azctl-network-run", "azctl-network-test-runs", ids::SPEED_RUN)
            } else {
                primary("azctl-network-run", ids::SPEED_RUN, app, Act::SpeedTest)
            },
        ]),
    ));
    let mut sp = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::SPEED));
    if let Some(Body::Speed(sd)) = slot(s, app, "speed", "azctl-network-speed-slot", &mut sp).map(|d| &d.body) {
        if let Some(when) = checked_words(s, "speed") {
            sp.add_child(quiet(when));
        }
        speed_table(&mut sp, sd, app);
        col.add_child(card(
            &t_args("azctl-network-throughput", &[("bucket", Arg::from(&sd.bucket))]),
            sp,
        ));
    } else if s.slots.contains_key("speed") {
        col.add_child(sp);
    }
}

fn net_tables(col: &mut Dom, n: &NetDoc, app: &RefAny) {
    if n.names.is_empty() {
        col.add_child(quiet(t_args(
            "azctl-network-no-names",
            &[("domain", Arg::from(or_dash(Some(n.domain.as_str()))))],
        )));
    } else {
        let rows = n
            .names
            .iter()
            .map(|x| Row {
                label: format!("{} {}", x.name, if x.ok { "ok" } else { "problem" }),
                cells: vec![
                    text(x.name.clone()),
                    text(x.expected.join(", ")),
                    text(match &x.cloudflare {
                        Some(c) => match &c.error {
                            Some(e) => t_args("azctl-network-error", &[("error", Arg::from(e))]),
                            None => c.records.join(", "),
                        },
                        None => "-".to_string(),
                    }),
                    text(match &x.resolver {
                        Some(r) => match &r.error {
                            Some(e) => t_args("azctl-network-error", &[("error", Arg::from(e))]),
                            None => format!("{} ({})", r.addrs.join(", "), format::millis(r.ms)),
                        },
                        None => "-".to_string(),
                    }),
                    if x.ok {
                        badge(tr("azctl-word-ok"), Tone::Ok)
                    } else {
                        badge(x.problems.join("; "), Tone::Bad)
                    },
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            })
            .collect();
        col.add_child(para(tr("azctl-network-names"), "font-weight: 600;"));
        col.add_child(table(
            "net-names",
            &[
                ("azctl-network-col-name", 24.0),
                ("azctl-network-col-turso", 16.0),
                ("azctl-network-col-cloudflare", 18.0),
                ("azctl-network-col-resolver", 22.0),
                ("azctl-network-col-check", 20.0),
            ],
            rows,
            app,
        ));
    }
    if !n.reverse.is_empty() {
        let rows = n
            .reverse
            .iter()
            .map(|r| {
                Row::texts(vec![
                    r.ip.clone(),
                    r.expected.clone(),
                    match &r.error {
                        Some(e) => t_args("azctl-network-error", &[("error", Arg::from(e))]),
                        None => r.ptr.join(", "),
                    },
                    t(if r.ok { "azctl-word-ok" } else { "azctl-network-mismatch" }),
                ])
            })
            .collect();
        col.add_child(para(tr("azctl-network-reverse"), "font-weight: 600; padding-top: 8px;"));
        col.add_child(table(
            "net-reverse",
            &[
                ("azctl-network-col-ip", 22.0),
                ("azctl-network-col-expected", 30.0),
                ("azctl-network-col-ptr", 34.0),
                ("azctl-network-col-check", 14.0),
            ],
            rows,
            app,
        ));
    }
    let rows = n
        .nodes
        .iter()
        .map(|x| Row {
            label: x.name.clone(),
            cells: vec![
                text(x.name.clone()),
                text(format!("{}:{}", x.host, x.port)),
                probe_cell(x.ping.as_ref()),
                probe_cell(Some(&x.tcp)),
                probe_cell(Some(&x.health)),
                probe_cell(Some(&x.admin)),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    col.add_child(para(tr("azctl-network-nodes"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "net-nodes",
        &[
            ("azctl-overview-col-node", 8.0),
            ("azctl-network-col-address", 18.0),
            ("azctl-network-col-ping", 16.0),
            ("azctl-network-col-tcp", 18.0),
            ("azctl-network-col-health", 20.0),
            ("azctl-network-col-admin", 20.0),
        ],
        rows,
        app,
    ));
    let rows = n
        .endpoints
        .iter()
        .map(|e| Row {
            label: e.block.clone(),
            cells: vec![
                text(e.block.clone()),
                text(e.url.clone()),
                probe_cell(Some(&e.tcp)),
                probe_cell(Some(&e.health)),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    col.add_child(para(tr("azctl-network-endpoints"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "net-endpoints",
        &[
            ("azctl-overview-col-block", 10.0),
            ("azctl-network-col-url", 40.0),
            ("azctl-network-col-tcp", 25.0),
            ("azctl-network-col-health", 25.0),
        ],
        rows,
        app,
    ));
}

fn speed_table(col: &mut Dom, sd: &SpeedDoc, app: &RefAny) {
    col.add_child(quiet(t_args(
        "azctl-network-objects-of",
        &[("n", Arg::from(sd.count)), ("size", Arg::from(format::bytes(sd.size)))],
    )));
    let rows = sd
        .results
        .iter()
        .map(|r| Row {
            label: r.target.clone(),
            cells: vec![
                text(match &r.node {
                    Some(n) => format!("{} ({n})", r.block),
                    None => r.target.clone(),
                }),
                text(r.kind.clone()),
                text(format::rate(r.upload_bytes_per_sec)),
                text(format::rate(r.download_bytes_per_sec)),
                text(format::millis(r.first_byte_ms)),
                if r.ok {
                    badge(tr("azctl-word-ok"), Tone::Ok)
                } else {
                    badge(or_dash(r.error.as_deref()), Tone::Bad)
                },
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    col.add_child(table(
        "speed-results",
        &[
            ("azctl-network-col-target", 18.0),
            ("azctl-network-col-through", 12.0),
            ("azctl-network-col-upload", 18.0),
            ("azctl-network-col-download", 18.0),
            ("azctl-network-col-first-byte", 14.0),
            ("azctl-network-col-result", 20.0),
        ],
        rows,
        app,
    ));
}

// ==== Self-test ====

/// The Self-test page: a test object put, read back, compared and deleted.
fn selftest(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    let running = s.fetching("selftest");
    col.add_child(ui::card_help(
        "azctl-selftest-card",
        "azctl-selftest-tip",
        Vec::new(),
        form_row(vec![
            field("azctl-network-object-size", Field::SelftestSize, s, app, ids::SELFTEST_SIZE, "1MB", 80.0),
            toggle(
                "azctl-selftest-every-node",
                s.forms.selftest_nodes,
                ids::SELFTEST_NODES,
                app,
                Toggle::SelftestNodes,
            ),
            if running {
                unable("azctl-network-run", "azctl-network-test-runs", ids::SELFTEST_RUN)
            } else {
                primary("azctl-network-run", ids::SELFTEST_RUN, app, Act::SelfTest)
            },
        ]),
    ));
    let mut st = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::SELFTEST));
    if let Some(Body::SelfTest(t)) = slot(s, app, "selftest", "azctl-selftest-slot", &mut st).map(|d| &d.body) {
        if let Some(when) = checked_words(s, "selftest") {
            st.add_child(quiet(when));
        }
        selftest_targets(&mut st, t, app);
        col.add_child(card_with(
            "azctl-selftest-result",
            vec![if t.ok {
                badge(tr("azctl-word-passed"), Tone::Ok)
            } else {
                badge(tr("azctl-word-failed"), Tone::Bad)
            }],
            st,
        ));
    } else if s.slots.contains_key("selftest") {
        col.add_child(st);
    }
    col
}

fn selftest_targets(col: &mut Dom, t: &SelfTestDoc, app: &RefAny) {
    col.add_child(facts(vec![
        ("azctl-customers-bucket", t.bucket.clone()),
        ("azctl-customers-object", t.key.clone()),
        ("azctl-selftest-size", format::bytes(t.size)),
        ("azctl-selftest-blake3", t.blake3.clone()),
    ]));
    for (i, target) in t.targets.iter().enumerate() {
        let rows = target
            .steps
            .iter()
            .map(|st| Row {
                label: format!("{} {}", st.step, if st.ok { "ok" } else { "failed" }),
                cells: vec![
                    text(st.step.clone()),
                    if st.ok {
                        badge(tr("azctl-word-ok"), Tone::Ok)
                    } else {
                        badge(tr("azctl-word-failed"), Tone::Bad)
                    },
                    text(format::millis(st.ms)),
                    text(st.detail.clone()),
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            })
            .collect();
        let mut title = format!("{} ({})", target.target, target.url);
        if !target.ok {
            title.push_str(": ");
            title.push_str(&crate::l10n::t("azctl-word-failed"));
        }
        col.add_child(para(title, "font-weight: 600; padding-top: 8px;"));
        col.add_child(table(
            &format!("selftest-steps-{i}"),
            &[
                ("azctl-selftest-col-step", 16.0),
                ("azctl-network-col-result", 14.0),
                ("azctl-selftest-col-time", 14.0),
                ("azctl-customers-col-detail", 56.0),
            ],
            rows,
            app,
        ));
    }
}

// ==== Keys & secrets ====

/// The Keys & secrets page: Keys (the token master, the generations, what the nodes trust,
/// the admin tokens, the issuer keys, the S3 keys), Secrets repo, Certificates or Node tokens.
fn keys(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::SECRETS));
    match s.filters.section(Page::Keys) {
        place::KEYS_REPO => secrets_repo(&mut col, s, app),
        place::KEYS_CERTS => crate::cover::certs(&mut col, s, app),
        place::KEYS_TOKENS => crate::cover::node_tokens(&mut col, s, app),
        _ => match slot(s, app, "secrets-status", "azctl-keys-status-slot", &mut col).map(|d| &d.body) {
            Some(Body::SecretsStatus(st)) => secrets_cards(&mut col, s, app, st),
            _ => col.add_child(pending(s, "secrets-status", "azctl-keys-status-slot")),
        },
    }
    col
}

/// No secrets repo yet: the repository to use, or a local one made on this computer.
fn repo_setup(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(ui::card_help(
        "azctl-keys-repo-setup",
        "azctl-keys-repo-setup-tip",
        vec![badge(tr("azctl-err-not-configured"), Tone::Warn)],
        vcol(
            "min-width: 0px;",
            vec![
                form_row(vec![
                    field(
                        "azctl-keys-repo-field",
                        Field::SecretsRepo,
                        s,
                        app,
                        ids::SECRETS_REPO,
                        "git@host:azlin-secrets.git",
                        340.0,
                    ),
                    primary("azctl-keys-repo-use", ids::SECRETS_REPO_USE, app, Act::SetSecretsRepo),
                ]),
                hrow(
                    "gap: 8px; align-items: center; padding-top: 6px;",
                    vec![
                        quiet(tr("azctl-keys-repo-or")),
                        button(
                            "azctl-keys-repo-create-local",
                            ids::SECRETS_REPO_INIT,
                            app,
                            Act::PlanSecretsInit,
                        ),
                    ],
                ),
            ],
        ),
    ));
}

/// The secrets repo: its files per environment; the set-up when there is none.
fn secrets_repo(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let not_set_up = s
        .slots
        .get("secrets-list")
        .and_then(|sl| sl.error.as_ref())
        .is_some_and(|f| f.kind == azctl::api::kinds::NOT_CONFIGURED)
        || matches!(
            s.doc("secrets-status").map(|d| &d.body),
            Some(Body::SecretsStatus(st)) if st.repo.is_none()
        );
    if not_set_up {
        repo_setup(col, s, app);
    }
    let mut repo = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::REPO_FILES));
    match slot(s, app, "secrets-list", "azctl-keys-repo-slot", &mut repo).map(|d| &d.body) {
        Some(Body::SecretsList(l)) => {
            repo.add_child(quiet(t_args("azctl-keys-repository", &[("path", Arg::from(&l.repo))])));
            if let Some(why) = &l.history_error {
                repo.add_child(quiet(t_args("azctl-keys-history-error", &[("why", Arg::from(why))])));
            }
            let rows = l
                .files
                .iter()
                .map(|f| {
                    Row::texts(vec![
                        f.path.clone(),
                        or_dash(f.env.as_deref()),
                        when(f.changed_at),
                    ])
                })
                .collect();
            repo.add_child(table(
                "repo-files-table",
                &[
                    ("azctl-keys-col-file", 45.0),
                    ("azctl-keys-col-env", 15.0),
                    ("azctl-keys-col-changed", 40.0),
                ],
                rows,
                app,
            ));
        }
        _ => {
            if !s.fetching("secrets-list") && !s.slots.contains_key("secrets-list") {
                repo.add_child(quiet(tr("azctl-frame-not-fetched")));
            }
        }
    }
    col.add_child(ui::card_help("azctl-keys-repo", "azctl-keys-repo-tip", Vec::new(), repo));
}

fn secrets_cards(col: &mut Dom, s: &AzCtl, app: &RefAny, st: &SecretsStatusDoc) {
    col.add_child(quiet(t_args("azctl-keys-keychain", &[("path", Arg::from(&st.keychain))])));
    if let Some(why) = &st.rows_error {
        // the lists of the servers and the clusters below are empty because of it
        col.add_child(ui::note(why.clone(), Tone::Warn));
    }
    let mut master = vcol(
        "",
        vec![facts(vec![
            ("azctl-keys-present", yes_no(st.token_master.present)),
            (
                "azctl-keys-generation",
                st.token_master
                    .generation
                    .map_or_else(|| "-".to_string(), |g| format!("g{g}")),
            ),
            ("azctl-keys-rotated", when(st.token_master.rotated_at)),
            ("azctl-keys-jwt-seed", yes_no(st.jwt_seed.present)),
        ])],
    );
    if st.token_master.pending {
        master.add_child(hrow(
            "gap: 6px; padding-top: 4px;",
            vec![
                badge(tr("azctl-keys-rotation-unfinished"), Tone::Warn),
                ui::info("azctl-keys-rotation-unfinished-tip"),
            ],
        ));
    }
    master.add_child(form_row(vec![primary("azctl-keys-rotate", ids::ROTATE_MASTER, app, Act::PlanRotate)]));
    let blocks = st
        .block_secrets
        .iter()
        .map(|b| {
            let mut row = Row::texts(vec![
                b.block.clone(),
                b.epochs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                generations_words(&b.generations),
                when(b.valid_until),
            ]);
            // a new key for the block's sealed secrets (every fence does it too)
            row.cells.push(button(
                "azctl-keys-rekey",
                &format!("{}-{}", ids::BLOCK_REKEY, b.block),
                app,
                Act::PlanBlockRekey(b.block.clone()),
            ));
            row
        })
        .collect();
    col.add_child(card_row(vec![
        ui::card_help("azctl-keys-token-master", "azctl-keys-token-master-tip", Vec::new(), master),
        ui::card_help(
            "azctl-keys-block-secrets",
            "azctl-keys-block-secrets-tip",
            Vec::new(),
            table(
                "block-secrets",
                &[
                    ("azctl-overview-col-block", 14.0),
                    ("azctl-keys-col-sealed-epochs", 22.0),
                    ("azctl-keys-col-generations", 18.0),
                    ("azctl-keys-col-valid-until", 30.0),
                    ("", 16.0),
                ],
                blocks,
                app,
            ),
        ),
    ]));
    let generations = st
        .generations
        .iter()
        .map(|g| Row {
            label: format!("generation {} {}", g.gen, g.state),
            cells: vec![
                text(format!("g{}", g.gen)),
                text(g.key_id.clone()),
                text(match (g.vouched_by, g.vouch_ok) {
                    (None, _) => t("azctl-keys-the-root"),
                    (Some(v), Some(true)) => t_args("azctl-keys-vouched-verified", &[("gen", Arg::from(v))]),
                    (Some(v), Some(false)) => t_args("azctl-keys-vouched-not", &[("gen", Arg::from(v))]),
                    (Some(v), None) => format!("g{v}"),
                }),
                text(when(Some(g.activated_at))),
                text(when(g.retires_at)),
                generation_badge(&g.state),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    let trust = st
        .node_trust
        .iter()
        .map(|n| Row {
            label: format!("{} trusts {}", n.node, generations_words(&n.trusted)),
            cells: vec![
                text(n.node.clone()),
                if n.error.is_some() {
                    badge(tr("azctl-keys-no-answer"), Tone::Bad)
                } else {
                    trust_badge(&n.mode)
                },
                text(generations_words(&n.trusted)),
                text(n.newest.map_or_else(|| "-".to_string(), |g| format!("g{g}"))),
                text(match &n.error {
                    Some(e) => e.clone(),
                    None if n.refused.is_empty() => "-".to_string(),
                    None => n
                        .refused
                        .iter()
                        .map(|r| format!("g{}: {}", r.gen, r.why))
                        .collect::<Vec<_>>()
                        .join("; "),
                }),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    col.add_child(card_row(vec![
        ui::card_help(
            "azctl-keys-generations",
            "azctl-keys-generations-tip",
            Vec::new(),
            table(
                ids::GENERATIONS,
                &[
                    ("azctl-keys-col-gen", 8.0),
                    ("azctl-keys-col-key", 14.0),
                    ("azctl-keys-col-vouched-by", 22.0),
                    ("azctl-keys-col-activated", 20.0),
                    ("azctl-keys-col-retires", 20.0),
                    ("azctl-keys-col-state", 16.0),
                ],
                generations,
                app,
            ),
        ),
        ui::card_help(
            "azctl-keys-trust",
            "azctl-keys-trust-tip",
            Vec::new(),
            table(
                ids::NODE_TRUST,
                &[
                    ("azctl-overview-col-node", 12.0),
                    ("azctl-keys-col-mode", 16.0),
                    ("azctl-keys-col-trusted", 18.0),
                    ("azctl-keys-col-newest", 12.0),
                    ("azctl-keys-col-refused", 42.0),
                ],
                trust,
                app,
            ),
        ),
    ]));
    let issuers = st
        .issuer_keys
        .iter()
        .map(|k| Row::texts(vec![k.tier.clone(), k.year.to_string()]))
        .collect();
    let admins = st
        .node_admin_tokens
        .iter()
        .map(|n| {
            let mut token = vec![if n.present {
                badge(tr("azctl-keys-in-keychain"), Tone::Ok)
            } else {
                badge(tr("azctl-word-missing"), Tone::Warn)
            }];
            if n.pending {
                token.push(badge(tr("azctl-word-pending"), Tone::Warn));
            }
            let action = if n.present {
                button(
                    "azctl-keys-rotate",
                    &format!("{}-{}", ids::ADMIN_ROTATE, n.node),
                    app,
                    Act::PlanAdminRotate(n.node.clone()),
                )
            } else {
                quiet(tr("azctl-keys-hard-reset-only"))
            };
            Row {
                label: format!(
                    "{} {}{}",
                    n.node,
                    if n.present { "present" } else { "missing" },
                    if n.pending { ", a rotation pending" } else { "" }
                ),
                cells: vec![text(n.node.clone()), hrow("gap: 4px;", token), action],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            }
        })
        .collect();
    col.add_child(card_row(vec![
        ui::card_help(
            "azctl-keys-admin-tokens",
            "azctl-keys-admin-tokens-tip",
            Vec::new(),
            vcol(
                "",
                vec![
                    table(
                        ids::ADMIN_TOKENS,
                        &[
                            ("azctl-overview-col-node", 24.0),
                            ("azctl-keys-col-token", 46.0),
                            ("", 30.0),
                        ],
                        admins,
                        app,
                    ),
                    form_row(vec![
                        primary("azctl-keys-rotate-all", ids::ADMIN_ROTATE_ALL, app, Act::PlanAdminRotateAll),
                        button("azctl-keys-anchor-all", ids::ANCHOR_ALL, app, Act::PlanAnchorAll),
                    ]),
                ],
            ),
        ),
        ui::card_help(
            "azctl-keys-issuer-keys",
            "azctl-keys-issuer-keys-tip",
            vec![if st.issuer_year_complete {
                badge(t_args("azctl-keys-year-complete", &[("year", Arg::from(st.issuer_year))]), Tone::Ok)
            } else {
                badge(t_args("azctl-keys-year-incomplete", &[("year", Arg::from(st.issuer_year))]), Tone::Warn)
            }],
            vcol(
                "",
                vec![
                    table(
                        "issuer-keys",
                        &[("azctl-keys-col-tier", 60.0), ("azctl-keys-col-year", 40.0)],
                        issuers,
                        app,
                    ),
                    form_row(vec![
                        field("azctl-keys-year", Field::IssuerYear, s, app, ids::ISSUER_YEAR, "azctl-keys-this-year", 90.0),
                        primary("azctl-keys-issue", ids::ISSUER_PLAN, app, Act::PlanIssuerKeys),
                    ]),
                ],
            ),
        ),
    ]));
    let expiring = st
        .access_keys
        .expiring_14d
        .iter()
        .map(|k| Row::texts(vec![k.id.clone(), k.bucket.clone(), when(Some(k.expires_at))]))
        .collect();
    col.add_child(ui::card_help(
        &t_args("azctl-keys-s3-keys", &[("n", Arg::from(st.access_keys.active))]),
        "azctl-keys-s3-keys-tip",
        Vec::new(),
        table(
            "expiring-keys",
            &[
                ("azctl-keys-col-key-id", 35.0),
                ("azctl-keys-col-bucket", 25.0),
                ("azctl-keys-col-expires", 40.0),
            ],
            expiring,
            app,
        ),
    ));
    if st.repo.is_none() {
        col.add_child(hrow(
            "gap: 8px; align-items: center; padding-top: 4px;",
            vec![
                badge(tr("azctl-keys-repo-not-set-up"), Tone::Warn),
                button("azctl-keys-repo-set-up", ids::SECRETS_REPO_GO, app, Act::Section(Page::Keys, place::KEYS_REPO)),
            ],
        ));
    }
}

/// `g0, g1`, `-` for none.
fn generations_words(gens: &[i64]) -> String {
    if gens.is_empty() {
        return "-".to_string();
    }
    gens.iter()
        .map(|g| format!("g{g}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn generation_badge(state: &str) -> Dom {
    match state {
        "active" => badge(tr("azctl-keys-active"), Tone::Ok),
        "retiring" => badge(tr("azctl-keys-retiring"), Tone::Warn),
        "refused" => badge(tr("azctl-keys-refused"), Tone::Bad),
        "" => quiet("-"),
        other => badge(other.to_string(), Tone::Muted),
    }
}

fn trust_badge(mode: &str) -> Dom {
    match mode {
        "anchored" | "pinned" => badge(crate::plain::trust_mode(mode), Tone::Ok),
        "tofu" | "legacy" => badge(crate::plain::trust_mode(mode), Tone::Warn),
        // a release build without an anchor trusts nothing until anchored (AZLINSEC17 fix 6)
        "unanchored" => badge(tr("azctl-keys-unanchored"), Tone::Bad),
        "" => quiet("-"),
        other => badge(other.to_string(), Tone::Muted),
    }
}

// ==== Customers ====

fn customers(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    match s.filters.section(Page::Customers) {
        place::CUSTOMERS_INCIDENTS => incidents(&mut col, s, app),
        place::CUSTOMERS_LINKS => link_blocks(&mut col, s, app),
        place::CUSTOMERS_PAYMENTS => payments(&mut col, s, app),
        place::CUSTOMERS_AUTHORITY => authority(&mut col, s, app),
        place::CUSTOMERS_CASH => {
            crate::cover::cash_waiting(&mut col, s, app);
            cash(&mut col, s, app);
        }
        place::CUSTOMERS_VOUCHERS => crate::cover::vouchers(&mut col, s, app),
        place::CUSTOMERS_BANS => crate::cover::bans(&mut col, s, app),
        _ => reports(&mut col, s, app),
    }
    col
}

/// Content reports (DSA notices): the list, the picked one with its decision, a notice typed in.
fn reports(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![toggle(
        "azctl-customers-every-report",
        s.filters.reports_all,
        ids::REPORTS_ALL,
        app,
        Toggle::ReportsAll,
    )]));
    let mut list = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::REPORTS));
    match slot(s, app, "reports", "azctl-customers-reports-slot", &mut list).map(|d| &d.body) {
        Some(Body::Reports(r)) => report_rows(&mut list, s, app, r),
        _ => list.add_child(pending(s, "reports", "azctl-customers-reports-slot")),
    }
    col.add_child(ui::card_help(
        "azctl-customers-reports-card",
        "azctl-customers-reports-tip",
        Vec::new(),
        list,
    ));
    let mut detail = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::REPORT));
    if let Some(Body::ReportShow(r)) = slot(s, app, "report-show", "azctl-customers-report-slot", &mut detail).map(|d| &d.body)
    {
        report_detail(&mut detail, s, app, r);
        col.add_child(card(
            &t_args("azctl-customers-report-n", &[("id", Arg::from(r.report.id))]),
            detail,
        ));
    } else if s.slots.contains_key("report-show") {
        col.add_child(detail);
    }
    col.add_child(ui::card_help(
        "azctl-customers-enter-notice",
        "azctl-customers-enter-notice-tip",
        Vec::new(),
        vcol(
            "",
            vec![
                form_row(vec![
                    field(
                        "azctl-customers-reported-link",
                        Field::AddUrl,
                        s,
                        app,
                        ids::ADD_URL,
                        "https://dl.azlin.io/l/...",
                        260.0,
                    ),
                    field("azctl-customers-category", Field::AddCategory, s, app, ids::ADD_CATEGORY, "copyright", 110.0),
                    field("azctl-customers-reporter-email", Field::AddEmail, s, app, ids::ADD_EMAIL, "azctl-word-optional", 180.0),
                ]),
                form_row(vec![
                    field("azctl-customers-reason", Field::AddReason, s, app, ids::ADD_REASON, "azctl-customers-reason-placeholder", 480.0),
                    primary("azctl-customers-enter", ids::ADD_SUBMIT, app, Act::SubmitReport),
                ]),
            ],
        ),
    ));
}

fn report_rows(col: &mut Dom, s: &AzCtl, app: &RefAny, r: &ReportsDoc) {
    let rows = r
        .reports
        .iter()
        .map(|x| {
            let status = match x.status.as_str() {
                "open" => badge(tr("azctl-customers-open"), Tone::Warn),
                "actioned" => badge(tr("azctl-customers-actioned"), Tone::Ok),
                other => badge(other.to_string(), Tone::Muted),
            };
            Row {
                label: format!("Report {} {} {}", x.id, x.category, x.status),
                cells: vec![
                    text(format!("#{}", x.id)),
                    text(format::utc(x.received_at)),
                    text(x.category.clone()),
                    status,
                    text(x.url.clone()),
                    text(x.reason.clone()),
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            }
            .picks(Act::ShowReport(x.id), s.report_pick == Some(x.id))
        })
        .collect();
    col.add_child(table(
        "reports-table",
        &[
            ("azctl-customers-col-id", 6.0),
            ("azctl-customers-col-received", 19.0),
            ("azctl-customers-col-category", 11.0),
            ("azctl-customers-col-status", 10.0),
            ("azctl-customers-col-link", 22.0),
            ("azctl-customers-col-reason", 32.0),
        ],
        rows,
        app,
    ));
}

fn report_detail(col: &mut Dom, s: &AzCtl, app: &RefAny, r: &ReportShowDoc) {
    let x = &r.report;
    col.add_child(facts(vec![
        ("azctl-customers-received", when(Some(x.received_at))),
        ("azctl-customers-link", x.url.clone()),
        ("azctl-customers-category", x.category.clone()),
        ("azctl-customers-status", x.status.clone()),
        ("azctl-customers-reporter", or_dash(x.reporter_name.as_deref())),
        ("azctl-customers-reporter-email", or_dash(x.reporter_email.as_deref())),
        ("azctl-customers-reason", x.reason.clone()),
        ("azctl-customers-decided", when(x.decided_at)),
        ("azctl-customers-decision", or_dash(x.decision.as_deref())),
        ("azctl-customers-appeal", when(x.appeal_at)),
        ("azctl-customers-link-key-sent", yes_no(x.has_key_material)),
    ]));
    match &r.link {
        Some(l) => col.add_child(facts(vec![
            ("azctl-customers-bucket", l.bucket.clone()),
            ("azctl-customers-object", l.object_key.clone()),
            ("azctl-customers-downloads", l.downloads.to_string()),
            ("azctl-customers-created", when(Some(l.created_at))),
            ("azctl-customers-revoked", when(l.revoked_at)),
        ])),
        None => col.add_child(quiet(tr("azctl-customers-no-link"))),
    }
    for b in &r.link_blocks {
        let mut words = t_args(
            "azctl-customers-blocked-at",
            &[("when", Arg::from(format::utc(b.created_at))), ("reason", Arg::from(&b.reason))],
        );
        if let Some(t) = b.lifted_at {
            words.push_str(&t_args("azctl-customers-lifted-at", &[("when", Arg::from(format::utc(t)))]));
        }
        col.add_child(text(words));
    }
    col.add_child(form_row(vec![
        field(
            "azctl-customers-decision-field",
            Field::Decision,
            s,
            app,
            ids::DECISION,
            "copyright: confirmed",
            320.0,
        ),
        toggle(
            "azctl-customers-block-link",
            s.forms.decide_block,
            ids::DECIDE_BLOCK,
            app,
            Toggle::DecideBlock,
        ),
        primary("azctl-customers-decide", ids::DECIDE_PLAN, app, Act::PlanDecide),
    ]));
}

/// Incidents: lockdowns, revocations, restores, token reuse, client errors; a drive looked up
/// with its ban and its objects' deletion.
fn incidents(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut list = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::INCIDENTS));
    match slot(s, app, "incidents", "azctl-customers-incidents-slot", &mut list).map(|d| &d.body) {
        Some(Body::IncidentList(i)) => incident_tables(&mut list, app, i),
        _ => list.add_child(pending(s, "incidents", "azctl-customers-incidents-slot")),
    }
    col.add_child(card(
        &t_args("azctl-customers-last-days", &[("days", Arg::from(s.filters.incident_days))]),
        list,
    ));
    col.add_child(ui::card_help(
        "azctl-customers-a-drive",
        "azctl-customers-a-drive-tip",
        Vec::new(),
        vcol(
            "",
            vec![form_row(vec![
                field("azctl-customers-drive-id", Field::DriveId, s, app, ids::DRIVE_ID, "d_...", 160.0),
                button("azctl-customers-show", ids::DRIVE_SHOW, app, Act::ShowDriveField),
                field("azctl-customers-member", Field::RevokeMember, s, app, ids::REVOKE_MEMBER, "", 180.0),
                primary("azctl-customers-revoke", ids::REVOKE_PLAN, app, Act::PlanRevoke),
            ])],
        ),
    ));
    let mut drive = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::DRIVE));
    if let Some(Body::IncidentDrive(d)) = slot(s, app, "incident-drive", "azctl-customers-drive-slot", &mut drive).map(|d| &d.body) {
        drive_detail(&mut drive, s, app, d);
        col.add_child(card(
            &t_args("azctl-customers-drive-n", &[("id", Arg::from(&d.drive.id))]),
            drive,
        ));
    } else if s.slots.contains_key("incident-drive") {
        col.add_child(drive);
    }
}

fn incident_tables(col: &mut Dom, app: &RefAny, i: &IncidentListDoc) {
    let drive_cell = |d: &Option<String>| or_dash(d.as_deref());
    let lockdowns = i
        .lockdowns
        .iter()
        .map(|l| {
            let row = Row::texts(vec![
                drive_cell(&l.drive),
                format::utc(l.at),
                l.action.clone(),
                l.authorized_by.clone(),
                l.detail.clone(),
            ]);
            match &l.drive {
                Some(d) => row.picks(Act::ShowDrive(d.clone()), false),
                None => row,
            }
        })
        .collect();
    col.add_child(para(tr("azctl-customers-lockdowns"), "font-weight: 600;"));
    col.add_child(table(
        "lockdowns",
        &[
            ("azctl-customers-col-drive", 16.0),
            ("azctl-customers-col-at", 22.0),
            ("azctl-customers-col-action", 14.0),
            ("azctl-customers-col-by", 14.0),
            ("azctl-customers-col-detail", 34.0),
        ],
        lockdowns,
        app,
    ));
    let revocations = i
        .revocations
        .iter()
        .map(|r| {
            Row::texts(vec![
                drive_cell(&r.drive),
                or_dash(r.member.as_deref()),
                format::utc(r.created_at),
            ])
        })
        .collect();
    col.add_child(para(tr("azctl-customers-revocations"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "revocations",
        &[
            ("azctl-customers-col-drive", 30.0),
            ("azctl-customers-col-member", 35.0),
            ("azctl-customers-col-at", 35.0),
        ],
        revocations,
        app,
    ));
    let restores = i
        .restores
        .iter()
        .map(|r| {
            Row::texts(vec![
                or_dash(r.bucket.as_deref()),
                r.status.clone(),
                format::utc(r.requested_at),
                or_dash(r.error.as_deref()),
            ])
        })
        .collect();
    col.add_child(para(tr("azctl-customers-restores"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "restores",
        &[
            ("azctl-customers-col-bucket", 22.0),
            ("azctl-customers-col-status", 14.0),
            ("azctl-customers-col-requested", 30.0),
            ("azctl-customers-col-error", 34.0),
        ],
        restores,
        app,
    ));
    let reuse = i
        .token_reuse
        .iter()
        .map(|t| {
            Row::texts(vec![
                drive_cell(&t.drive),
                t.member.clone(),
                format::utc(t.revoked_at),
                t.reason.clone(),
            ])
        })
        .collect();
    col.add_child(hrow(
        "gap: 4px; padding-top: 8px;",
        vec![
            para(tr("azctl-customers-token-reuse"), "font-weight: 600;"),
            ui::info("azctl-customers-token-reuse-tip"),
        ],
    ));
    col.add_child(table(
        "token-reuse",
        &[
            ("azctl-customers-col-drive", 22.0),
            ("azctl-customers-col-member", 22.0),
            ("azctl-customers-col-revoked", 30.0),
            ("azctl-customers-col-reason", 26.0),
        ],
        reuse,
        app,
    ));
    let errors = i
        .client_errors
        .iter()
        .map(|e| {
            Row::texts(vec![
                e.day.clone(),
                e.code.clone(),
                e.app_version.clone(),
                e.os.clone(),
                or_dash(e.block.as_deref()),
                e.count.to_string(),
            ])
        })
        .collect();
    col.add_child(hrow(
        "gap: 4px; padding-top: 8px;",
        vec![
            para(tr("azctl-customers-client-errors"), "font-weight: 600;"),
            ui::info("azctl-customers-client-errors-tip"),
        ],
    ));
    col.add_child(table(
        "client-errors",
        &[
            ("azctl-customers-col-day", 16.0),
            ("azctl-customers-col-code", 22.0),
            ("azctl-customers-col-version", 14.0),
            ("azctl-customers-col-os", 14.0),
            ("azctl-overview-col-block", 14.0),
            ("azctl-customers-col-count", 20.0),
        ],
        errors,
        app,
    ));
}

fn drive_detail(col: &mut Dom, s: &AzCtl, app: &RefAny, d: &IncidentDriveDoc) {
    crate::cover::drive_claims(col, d);
    let x = &d.drive;
    col.add_child(facts(vec![(
        "azctl-customers-ban",
        match (&x.ban_reason, x.ban_until) {
            (Some(r), Some(until)) => t_args(
                "azctl-customers-ban-until",
                &[("until", Arg::from(format::utc(until))), ("reason", Arg::from(r))],
            ),
            _ => t("azctl-word-none"),
        },
    )]));
    drive_ban_forms(col, s, app, x.ban_until.is_some());
    col.add_child(facts(vec![
        ("azctl-customers-bucket", x.bucket.clone()),
        ("azctl-customers-block", x.block_id.to_string()),
        ("azctl-customers-tier", x.tier.clone()),
        ("azctl-customers-status", x.status.clone()),
        ("azctl-customers-created", when(Some(x.created_at))),
        (
            "azctl-customers-lockdown",
            match x.lockdown_at {
                Some(t) => t_args(
                    "azctl-customers-lockdown-since",
                    &[
                        ("when", Arg::from(format::utc(t))),
                        ("by", Arg::from(or_dash(x.lockdown_by.as_deref()))),
                    ],
                ),
                None => t("azctl-word-none"),
            },
        ),
    ]));
    let members = d
        .members
        .iter()
        .map(|m| {
            Row::texts(vec![
                m.member.clone(),
                m.role.clone(),
                format::utc(m.added_at),
                m.removed_at.map_or_else(|| "-".to_string(), format::utc),
            ])
        })
        .collect();
    col.add_child(para(tr("azctl-customers-members"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "drive-members",
        &[
            ("azctl-customers-col-member", 25.0),
            ("azctl-customers-col-role", 15.0),
            ("azctl-customers-col-added", 30.0),
            ("azctl-customers-col-removed", 30.0),
        ],
        members,
        app,
    ));
    let log = d
        .lockdown_log
        .iter()
        .map(|l| {
            Row::texts(vec![
                format::utc(l.at),
                l.action.clone(),
                l.authorized_by.clone(),
                l.detail.clone(),
            ])
        })
        .collect();
    col.add_child(para(tr("azctl-customers-lockdown-log"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "drive-lockdowns",
        &[
            ("azctl-customers-col-at", 26.0),
            ("azctl-customers-col-action", 18.0),
            ("azctl-customers-col-by", 16.0),
            ("azctl-customers-col-detail", 40.0),
        ],
        log,
        app,
    ));
    let announced = d
        .restore_announcements
        .iter()
        .map(|a| {
            Row::texts(vec![
                format::utc(a.announced_at),
                a.epoch.to_string(),
                a.kind.clone(),
                a.as_of.map_or_else(|| "-".to_string(), format::utc),
                a.announced_by.clone(),
                t(if a.verified { "azctl-word-yes" } else { "azctl-word-no" }),
            ])
        })
        .collect();
    col.add_child(hrow(
        "gap: 4px; padding-top: 8px;",
        vec![
            para(tr("azctl-customers-restore-announcements"), "font-weight: 600;"),
            ui::info("azctl-customers-restore-announcements-tip"),
        ],
    ));
    col.add_child(table(
        "drive-restore-announcements",
        &[
            ("azctl-customers-col-at", 24.0),
            ("azctl-customers-col-epoch", 10.0),
            ("azctl-customers-col-kind", 16.0),
            ("azctl-customers-col-as-of", 24.0),
            ("azctl-customers-col-by", 14.0),
            ("azctl-customers-col-signed", 12.0),
        ],
        announced,
        app,
    ));
    let shares = d
        .shares
        .iter()
        .map(|x| {
            Row::texts(vec![
                x.prefix.clone(),
                x.owner.clone(),
                x.grantee.clone(),
                x.perms.clone(),
                format::bytes(x.cap_bytes),
                match (x.accepted_at, x.revoked_at) {
                    (_, Some(t)) => t_args("azctl-customers-share-ended", &[("when", Arg::from(format::utc(t)))]),
                    (Some(t), None) => t_args("azctl-customers-share-taken", &[("when", Arg::from(format::utc(t)))]),
                    (None, None) => t("azctl-customers-share-offered"),
                },
                t(if x.verified { "azctl-word-yes" } else { "azctl-word-no" }),
            ])
        })
        .collect();
    col.add_child(hrow(
        "gap: 4px; padding-top: 8px;",
        vec![
            para(tr("azctl-customers-shares"), "font-weight: 600;"),
            ui::info("azctl-customers-shares-tip"),
        ],
    ));
    col.add_child(table(
        "drive-shares",
        &[
            ("azctl-customers-col-folder", 20.0),
            ("azctl-customers-col-owner", 14.0),
            ("azctl-customers-col-grantee", 14.0),
            ("azctl-customers-col-perms", 8.0),
            ("azctl-customers-col-cap", 12.0),
            ("azctl-customers-col-state", 20.0),
            ("azctl-customers-col-signed", 12.0),
        ],
        shares,
        app,
    ));
    let events = d
        .events
        .iter()
        .map(|e| {
            Row::texts(vec![
                format::utc(e.at),
                format!("node {}", e.node_id),
                e.level.clone(),
                e.kind.clone(),
                e.message.clone(),
            ])
        })
        .collect();
    col.add_child(para(tr("azctl-customers-node-events"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "drive-events",
        &[
            ("azctl-customers-col-at", 22.0),
            ("azctl-overview-col-node", 10.0),
            ("azctl-logs-col-level", 8.0),
            ("azctl-logs-col-kind", 18.0),
            ("azctl-logs-col-message", 42.0),
        ],
        events,
        app,
    ));
}

/// The drive's moderation (CONTRACT ban v1): Ban or Unban, and Delete objects. Each is planned
/// first; the plan - what stops working and when - shows in the confirm.
fn drive_ban_forms(col: &mut Dom, s: &AzCtl, app: &RefAny, banned: bool) {
    if banned {
        col.add_child(form_row(vec![button("azctl-customers-unban", ids::UNBAN_PLAN, app, Act::PlanUnban)]));
    } else {
        col.add_child(form_row(vec![
            field(
                "azctl-customers-ban-reason",
                Field::BanReason,
                s,
                app,
                ids::BAN_REASON,
                "azctl-customers-ban-reason-placeholder",
                360.0,
            ),
            field("azctl-customers-grace", Field::BanGrace, s, app, ids::BAN_GRACE, "48", 90.0),
            ui::button_with_tip(
                "azctl-customers-ban-button",
                ids::BAN_PLAN,
                app,
                Act::PlanBan,
                t("azctl-customers-ban-tip"),
            ),
        ]));
    }
    col.add_child(form_row(vec![
        field(
            "azctl-customers-share-link",
            Field::DeleteShare,
            s,
            app,
            ids::DELETE_SHARE,
            "https://.../#m=...&k=...",
            320.0,
        ),
        field("azctl-customers-object-keys", Field::DeleteKeys, s, app, ids::DELETE_KEYS, "data/ab/...", 200.0),
        field("azctl-customers-delete-reason", Field::DeleteReason, s, app, ids::DELETE_REASON, "", 220.0),
        button("azctl-customers-delete-objects", ids::DELETE_PLAN, app, Act::PlanDeleteObjects),
    ]));
}

fn link_blocks(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut list = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LINKS));
    match slot(s, app, "links", "azctl-customers-links-slot", &mut list).map(|d| &d.body) {
        Some(Body::LinkList(l)) => link_rows(&mut list, app, l),
        _ => list.add_child(pending(s, "links", "azctl-customers-links-slot")),
    }
    col.add_child(ui::card_help(
        "azctl-customers-blocked-links",
        "azctl-customers-blocked-links-tip",
        Vec::new(),
        list,
    ));
}

fn link_rows(col: &mut Dom, app: &RefAny, l: &LinkListDoc) {
    let rows = l
        .blocks
        .iter()
        .map(|b| {
            let link = or_dash(b.link_id.as_deref());
            let action = match (&b.link_id, b.lifted_at) {
                (Some(id), None) => button(
                    "azctl-customers-unblock",
                    &format!("unblock-{id}"),
                    app,
                    Act::PlanUnblock(id.clone()),
                ),
                (_, Some(t)) => quiet(t_args("azctl-customers-lifted", &[("when", Arg::from(format::utc(t)))])),
                (None, None) => quiet("-"),
            };
            Row {
                label: format!("Block {} of {link}", b.id),
                cells: vec![
                    text(format!("#{}", b.id)),
                    text(link),
                    text(b.bucket.clone()),
                    text(or_dash(b.object_key.as_deref())),
                    text(b.reason.clone()),
                    text(b.report_id.map_or_else(|| "-".to_string(), |r| format!("#{r}"))),
                    text(format::utc(b.created_at)),
                    action,
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            }
        })
        .collect();
    col.add_child(table(
        "links-table",
        &[
            ("azctl-customers-col-id", 6.0),
            ("azctl-customers-col-link", 12.0),
            ("azctl-customers-col-bucket", 10.0),
            ("azctl-customers-col-object", 16.0),
            ("azctl-customers-col-reason", 16.0),
            ("azctl-customers-col-report", 8.0),
            ("azctl-customers-col-blocked", 18.0),
            ("", 14.0),
        ],
        rows,
        app,
    ));
}

fn payment_kind_badge(kind: &str) -> Dom {
    match kind {
        "chargeback" => badge(tr("azctl-customers-chargeback"), Tone::Bad),
        "sepa_return" => badge(tr("azctl-customers-sepa-return"), Tone::Warn),
        "refund" => badge(tr("azctl-customers-refund"), Tone::Warn),
        "paid" => badge(tr("azctl-customers-paid"), Tone::Ok),
        other => badge(other.to_string(), Tone::Muted),
    }
}

/// Payment events: the reversals (chargebacks, SEPA returns, refunds), the picked one with
/// its checkout and mandate, accepted or its mandate stopped.
fn payments(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![toggle(
        "azctl-customers-every-payment",
        s.filters.payments_all,
        ids::PAYMENTS_ALL,
        app,
        Toggle::PaymentsAll,
    )]));
    let mut list = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PAYMENTS));
    match slot(s, app, "payments", "azctl-customers-payments-slot", &mut list).map(|d| &d.body) {
        Some(Body::Payments(p)) => payment_rows(&mut list, s, app, p),
        _ => list.add_child(pending(s, "payments", "azctl-customers-payments-slot")),
    }
    col.add_child(ui::card_help(
        "azctl-customers-payments-card",
        "azctl-customers-payments-tip",
        Vec::new(),
        list,
    ));
    let mut detail = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PAYMENT));
    if let Some(Body::PaymentShow(p)) =
        slot(s, app, "payment-show", "azctl-customers-payment-slot", &mut detail).map(|d| &d.body)
    {
        payment_detail(&mut detail, s, app, p);
        col.add_child(card(
            &t_args("azctl-customers-payment-n", &[("id", Arg::from(p.event.id))]),
            detail,
        ));
    } else if s.slots.contains_key("payment-show") {
        col.add_child(detail);
    }
}

fn payment_rows(col: &mut Dom, s: &AzCtl, app: &RefAny, p: &PaymentsDoc) {
    col.add_child(hrow(
        "gap: 18px; flex-wrap: wrap; padding-bottom: 6px;",
        vec![
            ui::facts_dom(vec![("azctl-customers-open-count", ui::count_badge(p.summary.open, Tone::Warn))]),
            ui::facts_dom(vec![(
                "azctl-customers-reversals-count",
                text(t_args(
                    "azctl-customers-in-days",
                    &[("n", Arg::from(p.summary.reversals)), ("days", Arg::from(p.days))],
                )),
            )]),
            ui::facts_dom(vec![(
                "azctl-customers-reversed",
                text(if p.summary.reversed.is_empty() {
                    format::eur(p.summary.reversed_cents)
                } else {
                    p.summary
                        .reversed
                        .iter()
                        .map(|m| format::money(m.minor, Some(m.currency.as_str())))
                        .collect::<Vec<_>>()
                        .join(", ")
                }),
            )]),
        ],
    ));
    let rows = p
        .events
        .iter()
        .map(|e| {
            let done = match (&e.action, e.open) {
                (_, true) => badge(tr("azctl-customers-open"), Tone::Warn),
                (Some(a), false) => text(a.clone()),
                (None, false) => quiet("-"),
            };
            Row {
                label: format!(
                    "Payment event {} {} {}",
                    e.id,
                    e.kind,
                    format::money(e.amount_cents, e.currency.as_deref())
                ),
                cells: vec![
                    text(format!("#{}", e.id)),
                    text(format::utc(e.at)),
                    payment_kind_badge(&e.kind),
                    text(format::money(e.amount_cents, e.currency.as_deref())),
                    text(e.checkout_id.clone()),
                    text(or_dash(e.tier.as_deref())),
                    text(or_dash(e.mandate_ref.as_deref())),
                    done,
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            }
            .picks(Act::ShowPayment(e.id), s.payment_pick == Some(e.id))
        })
        .collect();
    col.add_child(table(
        "payments-table",
        &[
            ("azctl-customers-col-id", 6.0),
            ("azctl-customers-col-at", 18.0),
            ("azctl-logs-col-kind", 12.0),
            ("azctl-customers-col-amount", 11.0),
            ("azctl-customers-col-checkout", 14.0),
            ("azctl-customers-col-tier", 8.0),
            ("azctl-customers-col-mandate", 11.0),
            ("azctl-customers-col-done", 20.0),
        ],
        rows,
        app,
    ));
    col.add_child(quiet(tr("azctl-customers-unlinkable")));
}

fn payment_detail(col: &mut Dom, s: &AzCtl, app: &RefAny, p: &PaymentShowDoc) {
    let e = &p.event;
    col.add_child(facts(vec![
        ("azctl-customers-at", when(Some(e.at))),
        ("azctl-logs-col-kind", e.kind.clone()),
        ("azctl-customers-amount", format::money(e.amount_cents, e.currency.as_deref())),
        ("azctl-customers-vat-country", or_dash(e.vat_country.as_deref())),
        ("azctl-customers-provider-ref", or_dash(e.provider_ref.as_deref())),
        ("azctl-customers-reason", or_dash(e.reason.as_deref())),
        (
            "azctl-customers-done-about-it",
            match (&e.action, e.open) {
                (Some(a), _) => a.clone(),
                (None, true) => t("azctl-customers-nothing-yet"),
                (None, false) => "-".to_string(),
            },
        ),
    ]));
    col.add_child(para(tr("azctl-customers-the-checkout"), "font-weight: 600; padding-top: 8px;"));
    match &p.checkout {
        Some(c) => col.add_child(facts(vec![
            ("azctl-customers-checkout", c.id.clone()),
            (
                "azctl-customers-tier-method-months",
                format!("{}, {}, {}", c.tier, c.method, c.months),
            ),
            ("azctl-customers-amount", format::money(c.amount_cents, c.currency.as_deref())),
            ("azctl-customers-status", c.status.clone()),
            ("azctl-customers-tokens-issued", c.tokens_issued.to_string()),
            ("azctl-customers-created", when(Some(c.created_at))),
            ("azctl-customers-approved", when(c.approved_at)),
            ("azctl-customers-mandate", or_dash(c.mandate_ref.as_deref())),
        ])),
        None => col.add_child(quiet(tr("azctl-customers-checkout-gone"))),
    }
    let events = p
        .checkout_events
        .iter()
        .map(|x| {
            Row::texts(vec![
                format!("#{}", x.id),
                format::utc(x.at),
                x.kind.clone(),
                format::money(x.amount_cents, e.currency.as_deref()),
                or_dash(x.action.as_deref()),
            ])
        })
        .collect();
    col.add_child(table(
        "checkout-events",
        &[
            ("azctl-customers-col-id", 8.0),
            ("azctl-customers-col-at", 26.0),
            ("azctl-logs-col-kind", 16.0),
            ("azctl-customers-col-amount", 14.0),
            ("azctl-customers-col-done", 36.0),
        ],
        events,
        app,
    ));
    match &p.mandate {
        Some(m) => col.add_child(facts(vec![
            ("azctl-customers-mandate", m.reference.clone()),
            ("azctl-customers-its-checkouts", m.checkouts.to_string()),
            ("azctl-customers-its-reversals", m.reversals.to_string()),
            (
                "azctl-customers-period-tokens",
                t(if m.stopped { "azctl-customers-tokens-stopped" } else { "azctl-customers-tokens-issued-still" }),
            ),
        ])),
        None => col.add_child(quiet(tr("azctl-customers-no-mandate"))),
    }
    for n in &p.notes {
        col.add_child(quiet(n.clone()));
    }
    let mut row = Vec::new();
    if p.actions.iter().any(|a| a == "accept") {
        row.push(field(
            "azctl-customers-note",
            Field::PaymentNote,
            s,
            app,
            ids::PAYMENT_NOTE,
            "azctl-customers-note-placeholder",
            240.0,
        ));
        row.push(primary("azctl-customers-accept", ids::ACCEPT_PLAN, app, Act::PlanAccept));
    }
    if p.actions.iter().any(|a| a == "stop-mandate") {
        row.push(button("azctl-customers-stop-mandate", ids::STOP_MANDATE_PLAN, app, Act::PlanStopMandate));
    }
    if row.is_empty() {
        col.add_child(quiet(tr("azctl-customers-handled")));
    } else {
        col.add_child(form_row(row));
    }
}

/// Cash by post (CONTRACT cash v1): a letter's activation code typed in and checked, then
/// activated with what arrived or rejected with a reason the customer's app shows. Nobody tells
/// the customer anything: the app polls its checkout once a day.
fn cash(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("", Vec::new());
    body.add_child(form_row(vec![
        field(
            "azctl-customers-activation-code",
            Field::CashCode,
            s,
            app,
            ids::CASH_CODE,
            "AZC1-XXXX-XXXX-...",
            560.0,
        ),
        primary("azctl-customers-check-code", ids::CASH_CHECK, app, Act::CashShow),
    ]));
    let mut detail = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::CASH));
    if let Some(Body::CashShow(c)) =
        slot(s, app, "cash-show", "azctl-customers-cash-slot", &mut detail).map(|d| &d.body)
    {
        cash_detail(&mut detail, s, app, c);
        body.add_child(detail);
    } else if s.slots.contains_key("cash-show") {
        body.add_child(detail);
    }
    col.add_child(ui::card_help(
        "azctl-customers-the-code",
        "azctl-customers-the-code-tip",
        Vec::new(),
        body,
    ));
}

fn cash_mac_words(mac: &str) -> String {
    match mac {
        "ok" => t("azctl-customers-mac-ok"),
        "wrong" => t("azctl-customers-mac-wrong"),
        _ => t("azctl-customers-mac-unchecked"),
    }
}

fn cash_detail(col: &mut Dom, s: &AzCtl, app: &RefAny, c: &CashShowDoc) {
    if !c.reads {
        col.add_child(badge(tr("azctl-customers-does-not-read"), Tone::Bad));
        col.add_child(quiet(t_args(
            "azctl-customers-does-not-read-why",
            &[("error", Arg::from(or_dash(c.error.as_deref())))],
        )));
        return;
    }
    col.add_child(if c.can_activate {
        badge(tr("azctl-customers-can-activate"), Tone::Ok)
    } else {
        badge(tr("azctl-customers-cannot-activate"), Tone::Warn)
    });
    col.add_child(facts(vec![
        ("azctl-customers-checkout", or_dash(c.checkout_id.as_deref())),
        ("azctl-customers-amount-in-code", c.amount_cents.map_or_else(|| "-".to_string(), format::eur)),
        ("azctl-customers-check-digits", cash_mac_words(&c.mac)),
        ("azctl-customers-status", or_dash(c.status.as_deref())),
        ("azctl-customers-waits-until", or_dash(c.expires_at.as_deref())),
    ]));
    if let Some(k) = &c.checkout {
        col.add_child(facts(vec![
            ("azctl-customers-tier-months", format!("{}, {}", k.tier, k.months)),
            ("azctl-customers-price", format::eur(k.amount_cents)),
            ("azctl-customers-paid-by", k.method.clone()),
            ("azctl-customers-vat-country", or_dash(k.vat_country.as_deref())),
            ("azctl-customers-made", when(Some(k.created_at))),
        ]));
    }
    for p in &c.problems {
        col.add_child(quiet(format!("! {p}")));
    }
    if c.can_activate {
        col.add_child(form_row(vec![
            field(
                "azctl-customers-received-eur",
                Field::CashReceived,
                s,
                app,
                ids::CASH_RECEIVED,
                "11.88",
                140.0,
            ),
            toggle(
                "azctl-customers-accept-short",
                s.forms.cash_accept_short,
                ids::CASH_SHORT,
                app,
                Toggle::CashAcceptShort,
            ),
            primary("azctl-customers-activate", ids::CASH_ACTIVATE, app, Act::PlanCashActivate),
        ]));
    }
    let rejectable = c.mac == "ok"
        && matches!(c.status.as_deref(), Some("awaiting_cash") | Some("expired"));
    if rejectable {
        col.add_child(form_row(vec![
            field(
                "azctl-customers-reject-reason",
                Field::CashReason,
                s,
                app,
                ids::CASH_REASON,
                "azctl-customers-reject-reason-placeholder",
                420.0,
            ),
            button("azctl-customers-reject", ids::CASH_REJECT, app, Act::PlanCashReject),
        ]));
    }
}

fn authority_status_badge(status: &str) -> Dom {
    match status {
        "overdue" => badge(tr("azctl-customers-overdue"), Tone::Bad),
        "open" => badge(tr("azctl-customers-open"), Tone::Warn),
        "answered" => badge(tr("azctl-customers-answered"), Tone::Ok),
        other => badge(other.to_string(), Tone::Muted),
    }
}

/// `2026-10-11 (3 days left)`, `2026-10-07 (1 day late)`, `-`.
fn deadline_words(r: &AuthorityRequest) -> String {
    match (r.deadline, r.days_left) {
        (None, _) => "-".to_string(),
        (Some(d), Some(n)) if n < 0 => t_args(
            "azctl-customers-days-late",
            &[("date", Arg::from(format::utc_date(d))), ("n", Arg::from(-n))],
        ),
        (Some(d), Some(n)) => t_args(
            "azctl-customers-days-left",
            &[("date", Arg::from(format::utc_date(d))), ("n", Arg::from(n))],
        ),
        (Some(d), None) => format::utc_date(d),
    }
}

/// What exists for a scope id, as `name: value` pairs (times as dates).
fn facts_words(facts: Option<&std::collections::BTreeMap<String, serde_json::Value>>) -> String {
    let Some(f) = facts else {
        return "-".to_string();
    };
    f.iter()
        .map(|(k, v)| {
            let shown = match v {
                serde_json::Value::Number(n) if k.ends_with("_at") || k.ends_with("_until") => {
                    n.as_i64().map_or_else(|| n.to_string(), format::utc_date)
                }
                serde_json::Value::String(t) => t.clone(),
                other => other.to_string(),
            };
            format!("{k}: {shown}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Authority requests: the list, the picked one with what we hold and its response, one typed
/// in from a letter.
fn authority(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(form_row(vec![toggle(
        "azctl-customers-every-request",
        s.filters.authority_all,
        ids::AUTHORITY_ALL,
        app,
        Toggle::AuthorityAll,
    )]));
    let mut list = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::AUTHORITY));
    match slot(s, app, "authority", "azctl-customers-authority-slot", &mut list).map(|d| &d.body) {
        Some(Body::Authority(a)) => authority_rows(&mut list, s, app, a),
        _ => list.add_child(pending(s, "authority", "azctl-customers-authority-slot")),
    }
    col.add_child(ui::card_help(
        "azctl-customers-authority-card",
        "azctl-customers-authority-tip",
        Vec::new(),
        list,
    ));
    let mut detail =
        vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::AUTHORITY_REQUEST));
    if let Some(Body::AuthorityShow(a)) =
        slot(s, app, "authority-show", "azctl-customers-request-slot", &mut detail).map(|d| &d.body)
    {
        authority_detail(&mut detail, s, app, a);
        col.add_child(card(
            &t_args("azctl-customers-request-n", &[("id", Arg::from(a.request.id))]),
            detail,
        ));
    } else if s.slots.contains_key("authority-show") {
        col.add_child(detail);
    }
    col.add_child(ui::card_help(
        "azctl-customers-enter-request",
        "azctl-customers-enter-request-tip",
        Vec::new(),
        vcol(
            "",
            vec![
                form_row(vec![
                    field("azctl-customers-authority-field", Field::AuthAuthority, s, app, ids::AUTH_AUTHORITY, "LKA Berlin", 200.0),
                    field("azctl-customers-legal-basis", Field::AuthLegalBasis, s, app, ids::AUTH_LEGAL_BASIS, "§ 100j StPO", 150.0),
                    field(
                        "azctl-customers-scope",
                        Field::AuthScope,
                        s,
                        app,
                        ids::AUTH_SCOPE,
                        "d_7f3a, abc123",
                        220.0,
                    ),
                ]),
                form_row(vec![
                    field("azctl-customers-deadline", Field::AuthDeadline, s, app, ids::AUTH_DEADLINE, "YYYY-MM-DD", 120.0),
                    field("azctl-customers-notes", Field::AuthNotes, s, app, ids::AUTH_NOTES, "azctl-customers-notes-placeholder", 240.0),
                    toggle("azctl-customers-gag-order", s.forms.gag_order, ids::AUTH_GAG, app, Toggle::GagOrder),
                    primary("azctl-customers-enter", ids::AUTH_SUBMIT, app, Act::SubmitAuthority),
                ]),
            ],
        ),
    ));
}

fn authority_rows(col: &mut Dom, s: &AzCtl, app: &RefAny, a: &AuthorityDoc) {
    col.add_child(hrow(
        "gap: 18px; flex-wrap: wrap; padding-bottom: 6px;",
        vec![
            ui::facts_dom(vec![("azctl-customers-open-count", ui::count_badge(a.summary.open, Tone::Warn))]),
            ui::facts_dom(vec![("azctl-customers-overdue-count", ui::count_badge(a.summary.overdue, Tone::Bad))]),
            ui::facts_dom(vec![("azctl-customers-answered-count", text(a.summary.answered.to_string()))]),
        ],
    ));
    let rows = a
        .requests
        .iter()
        .map(|r| {
            Row {
                label: format!("Request {} {} {}", r.id, r.authority, r.status),
                cells: vec![
                    text(format!("#{}", r.id)),
                    text(format::utc_date(r.received_at)),
                    text(r.authority.clone()),
                    text(r.legal_basis.clone()),
                    text(r.scope.clone()),
                    text(deadline_words(r)),
                    authority_status_badge(&r.status),
                    if r.gag_order {
                        badge(tr("azctl-customers-gag-order-badge"), Tone::Bad)
                    } else {
                        quiet("-")
                    },
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            }
            .picks(Act::ShowAuthority(r.id), s.authority_pick == Some(r.id))
        })
        .collect();
    col.add_child(table(
        "authority-table",
        &[
            ("azctl-customers-col-id", 6.0),
            ("azctl-customers-col-received", 12.0),
            ("azctl-customers-col-authority", 18.0),
            ("azctl-customers-col-legal-basis", 12.0),
            ("azctl-customers-col-scope", 16.0),
            ("azctl-customers-col-deadline", 16.0),
            ("azctl-customers-col-status", 10.0),
            ("", 10.0),
        ],
        rows,
        app,
    ));
}

fn authority_detail(col: &mut Dom, s: &AzCtl, app: &RefAny, a: &AuthorityShowDoc) {
    let r = &a.request;
    col.add_child(facts(vec![
        ("azctl-customers-received", when(Some(r.received_at))),
        ("azctl-customers-authority-field", r.authority.clone()),
        ("azctl-customers-legal-basis", r.legal_basis.clone()),
        ("azctl-customers-scope", r.scope.clone()),
        ("azctl-customers-deadline", deadline_words(r)),
        (
            "azctl-customers-gag-order",
            t(if r.gag_order { "azctl-customers-gag-yes" } else { "azctl-word-no" }),
        ),
        ("azctl-customers-status", r.status.clone()),
        ("azctl-customers-decision", or_dash(r.decision.as_deref())),
        ("azctl-customers-handed-over", or_dash(r.provided.as_deref())),
        ("azctl-customers-responded", when(r.responded_at)),
        ("azctl-customers-notes", or_dash(r.notes.as_deref())),
    ]));
    let holdings = a
        .holdings
        .iter()
        .map(|h| Row {
            label: format!(
                "{} {}: {}",
                h.kind,
                h.id,
                if h.exists { "held" } else { "nothing held" }
            ),
            cells: vec![
                text(h.id.clone()),
                text(h.kind.clone()),
                if h.exists {
                    badge(tr("azctl-customers-held"), Tone::Warn)
                } else {
                    badge(tr("azctl-customers-nothing"), Tone::Muted)
                },
                text(facts_words(h.facts.as_ref())),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    col.add_child(para(tr("azctl-customers-what-we-hold"), "font-weight: 600; padding-top: 8px;"));
    col.add_child(table(
        "holdings",
        &[
            ("azctl-customers-col-id", 16.0),
            ("azctl-logs-col-kind", 10.0),
            ("azctl-customers-col-held", 12.0),
            ("azctl-customers-col-what-exists", 62.0),
        ],
        holdings,
        app,
    ));
    if !a.notes.is_empty() {
        let mut notes = vcol(
            &format!("{} {}", look::BANNER, look::BANNER_WARN),
            vec![para(tr("azctl-customers-before-you-answer"), look::BANNER_TITLE)],
        );
        for n in &a.notes {
            notes.add_child(para(n.clone(), ""));
        }
        col.add_child(ui::div("padding-top: 8px;").with_child(notes));
    }
    if r.status == "answered" {
        col.add_child(quiet(t_args(
            "azctl-customers-answered-at",
            &[("when", Arg::from(when(r.responded_at)))],
        )));
        return;
    }
    col.add_child(form_row(vec![
        field(
            "azctl-customers-decision",
            Field::RespondDecision,
            s,
            app,
            ids::RESPOND_DECISION,
            "azctl-customers-decision-placeholder",
            280.0,
        ),
        field(
            "azctl-customers-handed-over",
            Field::RespondProvided,
            s,
            app,
            ids::RESPOND_PROVIDED,
            "azctl-customers-handed-over-placeholder",
            300.0,
        ),
    ]));
    col.add_child(form_row(vec![
        field("azctl-customers-note", Field::RespondNotes, s, app, ids::RESPOND_NOTES, "", 300.0),
        primary("azctl-customers-respond", ids::RESPOND_PLAN, app, Act::PlanRespond),
    ]));
}

// ==== Releases ====

/// The Releases page: the nodes' releases, the published ones, the recent steps; roll out,
/// halt, resume, roll back.
fn releases(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::ROLLOUT));
    match slot(s, app, "rollout", "azctl-releases-slot", &mut col).map(|d| &d.body) {
        Some(Body::RolloutStatus(r)) => rollout_tables(&mut col, s, app, r),
        _ => col.add_child(pending(s, "rollout", "azctl-releases-slot")),
    }
    col.add_child(ui::card_help(
        "azctl-releases-roll-out",
        "azctl-releases-roll-out-tip",
        Vec::new(),
        form_row(vec![
            field("azctl-releases-version", Field::RolloutVersion, s, app, ids::RELEASE_VERSION, "v0.2.0", 120.0),
            field("azctl-releases-block", Field::RolloutBlock, s, app, ids::RELEASE_BLOCK, "b1", 100.0),
            primary("azctl-releases-roll-out-button", ids::ROLLOUT_PLAN, app, Act::PlanRollout),
        ]),
    ));
    col.add_child(ui::card_help(
        "azctl-releases-halt-card",
        "azctl-releases-halt-tip",
        Vec::new(),
        vcol(
            "",
            vec![
                form_row(vec![
                    field("azctl-releases-halt-reason", Field::HaltReason, s, app, ids::HALT_REASON, "azctl-releases-halt-placeholder", 220.0),
                    primary("azctl-releases-halt", ids::HALT_PLAN, app, Act::PlanHalt),
                    button("azctl-releases-resume", ids::RESUME_PLAN, app, Act::PlanResume),
                ]),
                form_row(vec![
                    field("azctl-releases-roll-back-to", Field::RollbackVersion, s, app, ids::ROLLBACK_VERSION, "v0.1.0", 120.0),
                    primary("azctl-releases-roll-back", ids::ROLLBACK_PLAN, app, Act::PlanRollback),
                ]),
            ],
        ),
    ));
    col
}

fn rollout_tables(col: &mut Dom, _s: &AzCtl, app: &RefAny, r: &RolloutStatusDoc) {
    if r.halted {
        col.add_child(vcol(
            &format!("{} {}", look::BANNER, look::BANNER_BAD),
            vec![
                para(tr("azctl-releases-halted"), look::BANNER_TITLE),
                para(tr("azctl-releases-halted-detail"), ""),
            ],
        ));
    }
    let mut rows = Vec::new();
    for b in &r.blocks {
        for n in &b.nodes {
            rows.push(Row {
                label: format!("{}/{}", b.name, n.name),
                cells: vec![
                    text(b.name.clone()),
                    text(n.name.clone()),
                    text(or_dash(n.running.as_deref())),
                    text(or_dash(n.desired.as_deref())),
                    if n.pending {
                        badge(tr("azctl-word-pending"), Tone::Warn)
                    } else {
                        badge(tr("azctl-releases-current"), Tone::Ok)
                    },
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            });
        }
    }
    col.add_child(card(
        "azctl-releases-nodes",
        table(
            "rollout-nodes",
            &[
                ("azctl-overview-col-block", 14.0),
                ("azctl-overview-col-node", 16.0),
                ("azctl-releases-col-running", 24.0),
                ("azctl-releases-col-desired", 24.0),
                ("", 22.0),
            ],
            rows,
            app,
        ),
    ));
    let releases = r
        .releases
        .iter()
        .map(|x| {
            Row::texts(vec![x.version.clone(), format::utc(x.created_at), x.targets.join(", ")])
                .picks(Act::PickRelease(x.version.clone()), false)
        })
        .collect();
    col.add_child(ui::card_help(
        "azctl-releases-published",
        "azctl-releases-published-tip",
        Vec::new(),
        table(
            "releases-table",
            &[
                ("azctl-prices-col-version", 20.0),
                ("azctl-releases-col-published", 35.0),
                ("azctl-releases-col-targets", 45.0),
            ],
            releases,
            app,
        ),
    ));
    let recent = r
        .recent
        .iter()
        .map(|x| Row::texts(vec![format::utc(x.at), x.action.clone(), or_dash(x.detail.as_deref())]))
        .collect();
    col.add_child(card(
        "azctl-releases-recent",
        table(
            "rollout-recent",
            &[
                ("azctl-customers-col-at", 30.0),
                ("azctl-customers-col-action", 20.0),
                ("azctl-customers-col-detail", 50.0),
            ],
            recent,
            app,
        ),
    ));
}

// ==== Local environment ====

/// The choices of "Nodes run as": keys of the resources.
const LOCAL_MODES: [&str; 2] = ["azctl-local-processes", "azctl-local-vms"];

/// `what` as an id stem: lower-case letters and digits, dashes between words.
#[must_use]
pub fn slug(what: &str) -> String {
    let mut out = String::new();
    for c in what.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// A copy button for `value`; the notice names `what` (never the value).
fn copy_button(what: &str, value: &str, app: &RefAny) -> Dom {
    icon_button(
        "azctl-local-copy",
        "content_copy",
        &format!("{}-{}", ids::COPY, slug(what)),
        app,
        Act::Copy {
            what: what.to_string(),
            value: value.to_string(),
        },
    )
    .with_accessibility_name(t_args("azctl-local-copy-name", &[("what", Arg::from(what))]))
}

/// A value in mono type with its copy button.
pub(crate) fn copyable(what: &str, value: &str, app: &RefAny) -> Dom {
    hrow(
        "gap: 6px; min-width: 0px;",
        vec![para(value.to_string(), look::MONO), copy_button(what, value, app)],
    )
}

/// The Local environment page: what it is and how the sidebar's Start starts it (a preset or
/// Custom, processes or VMs), its parts with their logs, the check and Wipe, the storage and its
/// moves while it runs, its access keys and test drives, AzDrive on this computer connected to it.
/// Start and Stop are the sidebar's light alone.
fn local_page(s: &AzCtl, app: &RefAny) -> Dom {
    let light = s.light();
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCAL));
    col.add_child(local_state(s, app, &light));
    // the whole local stack: the databases, the relay, the Workers beside the storage
    col.add_child(crate::stackview::card(s, app));
    if light.state.runs() {
        col.add_child(local_storage(s, app));
    }
    col.add_child(local_keys(s, app, &light));
    col.add_child(local_apps(s, app, &light));
    col
}

/// A preset's name as the facts name it; none: Custom.
fn preset_words(preset: Option<&str>) -> String {
    match preset.and_then(azctl::api::Preset::parse) {
        Some(p) => local::preset_name(p),
        None => t(local::StartChoice::Custom.label()),
    }
}

/// The store's words (`block`, `v1`).
fn store_words(store: &str) -> String {
    t(if store == "v1" {
        "azctl-local-store-v1"
    } else {
        "azctl-local-store-block"
    })
}

/// What the environment is (while it has a shape: its nodes, how they run, its preset, block,
/// layout, state folder and age) and, while it can start, how the sidebar's Start starts it.
fn local_state(s: &AzCtl, app: &RefAny, light: &local::Light) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if let Some(q) = s.quick().filter(|q| !q.mode.is_empty()) {
        body.add_child(facts(vec![
            ("azctl-local-nodes", q.nodes_total.to_string()),
            (
                "azctl-local-nodes-run-as",
                t(if q.mode == "vms" { "azctl-local-vms" } else { "azctl-local-processes" }),
            ),
            ("azctl-local-preset", preset_words(q.preset.as_deref())),
            ("azctl-local-store", store_words(&q.store)),
            ("azctl-capacity-block", q.block.clone()),
            ("azctl-capacity-layout", q.layout.clone()),
            ("azctl-local-state-folder", q.state_dir.clone()),
            ("azctl-local-since", when(q.started_at)),
        ]));
    }
    if light.state.startable() {
        body.add_child(local_start(s, app));
    }
    ui::card_help("azctl-local-card", "azctl-local-card-tip", Vec::new(), body)
}

/// How the sidebar's Start starts it: the presets and Custom (one this machine cannot hold
/// greyed out, with why), what the picked one starts, the mode, Custom's nodes and layout.
fn local_start(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCAL_PRESETS));
    let options = local::start_options(&s.local_cfg, s.forms.local_vms, s.host_mb);
    let picked = local::StartChoice::of_index(s.forms.local_preset);
    let choices: Vec<Dom> = options
        .iter()
        .map(|o| {
            let c = o.choice;
            if o.fits {
                ui::tip_words(
                    ui::choice(&o.words, c == picked, c.id(), app, Act::LocalPreset(c.index())),
                    o.tip.clone(),
                )
            } else {
                unable(&o.words, o.why.as_deref().unwrap_or_default(), c.id())
            }
        })
        .collect();
    col.add_child(
        div(look::FIELD)
            .with_child(para(tr("azctl-local-start-as"), look::FIELD_LABEL))
            .with_child(hrow("gap: 6px; flex-wrap: wrap;", choices)),
    );
    let picked_option = options.iter().find(|o| o.choice == picked);
    if let Some(o) = picked_option.filter(|o| !o.detail.is_empty()) {
        col.add_child(quiet(o.detail.clone()));
    }
    // why a preset is greyed out, readable without hovering over it
    for o in options.iter().filter(|o| !o.fits) {
        col.add_child(ui::note(
            t_args(
                "azctl-local-preset-does-not-fit",
                &[
                    ("preset", Arg::from(o.words.as_str())),
                    ("why", Arg::from(o.why.clone().unwrap_or_default())),
                ],
            ),
            Tone::Warn,
        ));
    }
    if s.host_mb.is_none() {
        col.add_child(quiet(tr("azctl-local-memory-unknown")));
    }
    // without QEMU the servers run as processes only: VMs say why, in plain words
    let vm_block = s
        .forms
        .local_vms
        .then(|| azctl::api::vms_unavailable(&s.local_cfg))
        .flatten();
    if let Some(why) = &vm_block {
        col.add_child(ui::note(why.clone(), Tone::Warn));
    }
    let mut row = vec![div(look::FIELD)
        .with_child(para(tr("azctl-local-nodes-run-as"), look::FIELD_LABEL))
        .with_child(segmented(
            &LOCAL_MODES,
            usize::from(s.forms.local_vms),
            ids::LOCAL_MODE,
            app,
            Seg::LocalMode,
        ))];
    if picked == local::StartChoice::Custom {
        row.push(field("azctl-local-nodes", Field::LocalNodes, s, app, ids::LOCAL_NODES, "3", 60.0));
        row.push(field("azctl-local-layout", Field::LocalLayout, s, app, ids::LOCAL_LAYOUT, "2+1", 80.0));
        row.push(ui::info("azctl-local-layout-tip"));
    }
    col.add_child(form_row(row));
    if picked == local::StartChoice::Custom {
        if let Some(words) = local::custom_preview(s.forms.get(Field::LocalNodes), s.forms.get(Field::LocalLayout)) {
            col.add_child(quiet(words));
        }
    }
    col
}

/// The tone of a state of the moves: resting is fine, moving is under way.
fn move_tone(state: azctl::api::MoveState) -> Tone {
    match state {
        azctl::api::MoveState::Idle => Tone::Ok,
        azctl::api::MoveState::Rebalancing | azctl::api::MoveState::Evacuating => Tone::Warn,
    }
}

/// A disk's state as a badge.
fn disk_word_badge(word: crate::moves::DiskWord) -> Dom {
    match word {
        crate::moves::DiskWord::Ok => badge(tr("azctl-word-ok"), Tone::Ok),
        crate::moves::DiskWord::Failed => badge(tr("azctl-word-failed"), Tone::Bad),
        crate::moves::DiskWord::Evacuating => badge(tr("azctl-disks-evacuating"), Tone::Warn),
    }
}

/// The storage view while the environment runs: the moves (their state, what moved and what is
/// left, the rate, the time to go, how far the run is), Add node, and each node's disks with
/// their fill, Add disk and Evacuate. The looks come every poll ([`crate::moves`]).
fn local_storage(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCAL_STORAGE));
    let failed = s
        .slots
        .get(crate::moves::REBALANCE_KEY)
        .and_then(|x| x.error.as_ref());
    if let Some(f) = failed.filter(|f| f.kind != azctl::api::kinds::NO_ENVIRONMENT) {
        body.add_child(ui::error_banner(s, app, "azctl-local-storage-slot", "azctl-local-storage-slot", f));
    }
    let adding = s.jobs.iter().any(|j| local::is_add(&j.label));
    if let Some(q) = s.quick() {
        let node_add = match local::node_add_blocked(q, adding, s.host_mb) {
            None => button("azctl-local-add-node", ids::LOCAL_ADD_NODE, app, Act::LocalNodeAdd),
            Some(why) => unable("azctl-local-add-node", &why, ids::LOCAL_ADD_NODE),
        };
        let mut head = Vec::new();
        if q.mode == "vms" {
            head.push(field(
                "azctl-local-disk-size",
                Field::LocalDiskSize,
                s,
                app,
                ids::LOCAL_DISK_SIZE,
                "4GiB",
                80.0,
            ));
        }
        head.push(node_add);
        body.add_child(form_row(head));
    }
    let Some(v) = &s.moves_view else {
        body.add_child(quiet(tr("azctl-local-no-moves-yet")));
        return ui::card_help("azctl-local-storage-card", "azctl-local-storage-card-tip", Vec::new(), body);
    };
    let mut moves = vcol("min-width: 0px; padding-bottom: 6px;", Vec::new()).with_id(ids::id(ids::LOCAL_MOVES));
    moves.add_child(hrow(
        "gap: 8px;",
        vec![
            badge(tr(crate::moves::state_word(v.doc.state)), move_tone(v.doc.state)),
            text(crate::moves::moves_line(v)),
        ],
    ));
    if let Some(done) = crate::moves::done_fraction(v) {
        moves.add_child(ui::meter(done, &[], Tone::Ok, "azctl-local-moves-progress"));
    }
    if let Some(e) = v.doc.map_epoch {
        moves.add_child(quiet(t_args("azctl-local-map-epoch", &[("epoch", Arg::from(e))])));
    }
    body.add_child(moves);
    let disk_blocked = s.quick().and_then(|q| local::disk_add_blocked(q, adding));
    for n in &v.doc.nodes {
        body.add_child(node_storage(n, disk_blocked, app));
    }
    ui::card_help("azctl-local-storage-card", "azctl-local-storage-card-tip", Vec::new(), body)
}

/// One node of the storage view: how full it is, its state, Add disk, and its disks' rows.
fn node_storage(n: &azctl::api::NodeFill, disk_blocked: Option<&'static str>, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px; padding-top: 8px;", Vec::new());
    let add_id = format!("local-add-disk-{}", slug(&n.name));
    let add = if n.error.is_some() {
        unable("azctl-local-add-disk", "azctl-local-node-down", &add_id)
    } else if let Some(why) = disk_blocked {
        unable("azctl-local-add-disk", why, &add_id)
    } else {
        ui::button_with_tip(
            "azctl-local-add-disk",
            &add_id,
            app,
            Act::LocalDiskAdd(n.name.clone()),
            t_args("azctl-local-add-disk-tip", &[("node", Arg::from(&n.name))]),
        )
    };
    col.add_child(hrow(
        "gap: 8px;",
        vec![
            para(crate::moves::node_line(n), "font-weight: 600;"),
            badge(tr(crate::moves::state_word(n.state)), move_tone(n.state)),
            add,
        ],
    ));
    if n.error.is_some() {
        return col;
    }
    col.add_child(ui::meter(
        crate::moves::node_fraction(n),
        &[],
        Tone::Ok,
        &crate::moves::node_line(n),
    ));
    let rows = crate::moves::disk_lines(n)
        .into_iter()
        .map(|d| {
            let evacuate_id = format!("local-evacuate-{}-{}", slug(&d.node), slug(&d.label));
            let evacuate = if d.can_evacuate {
                button(
                    "azctl-local-evacuate",
                    &evacuate_id,
                    app,
                    Act::PlanDevEvacuate {
                        node: d.node.clone(),
                        disk: d.label.clone(),
                    },
                )
            } else {
                unable("azctl-local-evacuate", "azctl-local-evacuate-not-now", &evacuate_id)
            };
            let tone = match d.state {
                crate::moves::DiskWord::Ok => Tone::Ok,
                crate::moves::DiskWord::Failed => Tone::Bad,
                crate::moves::DiskWord::Evacuating => Tone::Warn,
            };
            Row {
                label: format!("{} {}", d.label, d.used),
                cells: vec![
                    text(d.label.clone()),
                    ui::meter(d.fill, &[], tone, &d.label),
                    text(d.used.clone()),
                    disk_word_badge(d.state),
                    evacuate,
                ],
                pick: None,
                picked: false,
                values: vec![
                    d.label.clone(),
                    format::percent(d.fill),
                    d.used.clone(),
                    String::new(),
                    String::new(),
                ],
                menu: Vec::new(),
            }
        })
        .collect();
    col.add_child(table(
        &format!("local-disks-{}", slug(&n.name)),
        &[
            ("azctl-overview-col-disk", 18.0),
            ("azctl-local-col-fill", 30.0),
            ("azctl-disks-col-used", 22.0),
            ("azctl-overview-col-state", 14.0),
            ("", 16.0),
        ],
        rows,
        app,
    ));
    col
}

/// The access keys (every endpoint with a copy button) and the test drives.
fn local_keys(s: &AzCtl, app: &RefAny, light: &local::Light) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCAL_KEYS));
    let failed = s.slots.get("dev-keys").and_then(|x| x.error.as_ref());
    if let Some(f) = failed.filter(|f| f.kind != azctl::api::kinds::NO_ENVIRONMENT) {
        body.add_child(ui::error_banner(s, app, "azctl-local-keys-slot", "azctl-local-keys-slot", f));
    }
    let keys = match s.doc("dev-keys").map(|d| &d.body) {
        Some(Body::DevKeys(k)) if light.state.runs() => k,
        _ => {
            body.add_child(quiet(tr(if light.state.runs() {
                "azctl-local-fetching-keys"
            } else {
                "azctl-local-start-to-see"
            })));
            return card("azctl-local-access-keys", body);
        }
    };
    body.add_child(endpoints_table(keys, app));
    body.add_child(quiet(t_args(
        "azctl-local-admin-token",
        &[("path", Arg::from(&keys.control_token_file))],
    )));
    let shown = s.filters.dev_secrets;
    let reveal = toggle(
        if shown { "azctl-local-hide-secrets" } else { "azctl-local-reveal-secrets" },
        shown,
        ids::LOCAL_REVEAL,
        app,
        Toggle::DevSecrets,
    );
    let mut drives = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCAL_DRIVES));
    if keys.drives.is_empty() {
        drives.add_child(quiet(tr("azctl-local-no-drive")));
    }
    for d in &keys.drives {
        drives.add_child(drive_card(d, app));
    }
    let create = if keys.token_url.is_some() {
        primary("azctl-local-create-drive", ids::DRIVE_CREATE, app, Act::CreateDrive)
    } else {
        unable("azctl-local-create-drive", "azctl-local-no-token-server", ids::DRIVE_CREATE)
    };
    drives.add_child(form_row(vec![
        field("azctl-local-tier", Field::DriveTier, s, app, ids::DRIVE_TIER, "100GB", 90.0),
        field("azctl-local-name", Field::DriveName, s, app, ids::DRIVE_NAME, "azctl-local-name-hint", 160.0),
        create,
    ]));
    vcol(
        "min-width: 0px;",
        vec![
            ui::card_help("azctl-local-access-keys", "azctl-local-access-keys-tip", Vec::new(), body),
            ui::card_help("azctl-local-test-drives", "azctl-local-test-drives-tip", vec![reveal], drives),
        ],
    )
}

/// Every endpoint of the environment with a copy button. The copy button's id and the notice
/// name the endpoint in English (`what`); the row's label is the window's word for it.
fn endpoints_table(k: &DevKeysDoc, app: &RefAny) -> Dom {
    let mut items: Vec<(String, String, String)> = Vec::new();
    if let Some(url) = &k.token_url {
        items.push(("Token server".to_string(), t("azctl-local-token-server"), url.clone()));
    }
    items.push(("S3 endpoint".to_string(), t("azctl-local-s3-endpoint"), k.s3_endpoint.clone()));
    items.push(("Region".to_string(), t("azctl-local-region"), k.region.clone()));
    for n in &k.nodes {
        let what = t_args("azctl-local-directly", &[("node", Arg::from(&n.name))]);
        items.push((format!("{} directly", n.name), what, n.s3_url.clone()));
    }
    if let Some(r) = &k.relay {
        items.push(("Relay".to_string(), t("azctl-local-relay"), r.clone()));
    }
    items.push(("Control (libsql)".to_string(), t("azctl-local-control"), k.control_url.clone()));
    for v in &k.variables {
        items.push((v.name.clone(), v.name.clone(), v.value.clone()));
    }
    let rows = items
        .iter()
        .map(|(what, label, value)| Row {
            label: format!("{label}: {value}"),
            cells: vec![text(label.clone()), copyable(what, value, app)],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    table(
        ids::LOCAL_ENDPOINTS,
        &[("azctl-local-col-what", 30.0), ("azctl-network-col-address", 70.0)],
        rows,
        app,
    )
}

/// One test drive: where it is and its keys, the secrets masked until revealed.
fn drive_card(d: &TestDrive, app: &RefAny) -> Dom {
    let plain = |what: &str, label: &str, value: &str| -> Row {
        Row {
            label: format!("{label}: {value}"),
            cells: vec![text(tr(label)), copyable(&format!("{} {what}", d.id), value, app)],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        }
    };
    let secret = |what: &str, label: &str, value: &str| -> Row {
        let cell = if value == model::MASK || value.is_empty() {
            hrow(
                "gap: 6px;",
                vec![para(model::MASK.to_string(), look::MONO), quiet(tr("azctl-local-reveal-to-copy"))],
            )
        } else {
            copyable(&format!("{} {what}", d.id), value, app)
        };
        Row {
            label: t_args("azctl-local-hidden-name", &[("what", Arg::from(t(label)))]),
            cells: vec![text(tr(label)), cell],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        }
    };
    let rows = vec![
        plain("Endpoint", "azctl-overview-endpoint", &d.endpoint),
        plain("Region", "azctl-local-region", &d.region),
        plain("Bucket", "azctl-customers-bucket", &d.bucket),
        plain("Access key", "azctl-local-access-key", &d.access_key_id),
        secret("Secret key", "azctl-local-secret-key", d.secret_access_key.expose()),
        secret("Drive token", "azctl-local-drive-token", d.drive_token.expose()),
    ];
    let delete = button(
        "azctl-local-delete",
        &format!("{}-{}", ids::DRIVE_DELETE, d.id),
        app,
        Act::PlanDeleteDrive(d.id.clone()),
    );
    card_with(
        &format!("{} - {} ({})", d.name, d.id, d.tier),
        vec![delete],
        table(
            &format!("drive-{}", slug(&d.id)),
            &[("azctl-local-col-what", 30.0), ("azctl-local-col-value", 70.0)],
            rows,
            app,
        ),
    )
}

/// What the apps on this computer use; "Use in my apps", "Back to default", "Open AzDrive".
fn local_apps(s: &AzCtl, app: &RefAny, light: &local::Light) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::LOCAL_APPS));
    let apps = s.quick().and_then(|q| q.apps_config.as_ref());
    if let Some(a) = apps {
        let uses = t(match (a.names_local, a.uses_local) {
            (true, _) => "azctl-local-uses-named",
            (false, true) => "azctl-local-uses-profile",
            (false, false) => "azctl-word-no",
        });
        body.add_child(facts(vec![
            ("azctl-local-shared-config", or_dash(a.path.as_deref())),
            ("azctl-local-its-profile", or_dash(a.profile.as_deref())),
            ("azctl-local-apps-token-server", a.token.clone()),
            ("azctl-local-they-use", uses),
            ("azctl-local-copy-before", or_dash(a.backup.as_deref())),
            ("azctl-local-azctl-works-on", s.env_or_dev().to_string()),
        ]));
        if let Some(p) = &a.problem {
            body.add_child(quiet(t_args("azctl-local-config-unreadable", &[("problem", Arg::from(p))])));
        }
    }
    let mut buttons = Vec::new();
    if light.state.runs() {
        buttons.push(if s.local_everywhere() {
            button("azctl-light-default", ids::LOCAL_PAGE_DEFAULT, app, Act::PlanUseDefault)
        } else {
            primary("azctl-local-use-in-apps", ids::LOCAL_PAGE_EVERYWHERE, app, Act::PlanUseLocal)
        });
        buttons.push(button("azctl-local-open-azdrive", ids::OPEN_AZDRIVE, app, Act::OpenAzDrive));
    } else {
        buttons.push(unable("azctl-local-use-in-apps", "azctl-local-start-first", ids::LOCAL_PAGE_EVERYWHERE));
        if apps.is_some_and(|a| a.names_local || a.backup.is_some()) {
            buttons.push(button("azctl-light-default", ids::LOCAL_PAGE_DEFAULT, app, Act::PlanUseDefault));
        }
        buttons.push(unable("azctl-local-open-azdrive", "azctl-local-start-first", ids::OPEN_AZDRIVE));
    }
    body.add_child(form_row(buttons));
    ui::card_help("azctl-local-apps-card", "azctl-local-apps-tip", Vec::new(), body)
}

// ==== Settings ====

/// The Settings page: azctl (its configuration), Environment (the one AzCtl works
/// on, the dev environment), DNS (the failover domain's DNS provider), Node config (the runtime knobs) or
/// Appearance (the language, the kit's settings page).
fn settings(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    match s.filters.section(Page::Settings) {
        place::SETTINGS_ENVIRONMENT => settings_environment(&mut col, s, app),
        place::SETTINGS_DNS => crate::netops::settings_card(&mut col, s, app),
        place::SETTINGS_KNOBS => crate::cover::knobs(&mut col, s, app),
        place::SETTINGS_APPEARANCE => settings_appearance(&mut col, s, app),
        place::SETTINGS_LOCAL => crate::localtest::page(&mut col, s, app),
        crate::pages::SETTINGS_SETUP => crate::setup::settings_page(&mut col, s, app),
        _ => settings_azctl(&mut col, s, app),
    }
    col
}

/// azctl's configuration (`config show`): what the commands work with.
fn settings_azctl(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut cfg = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::CONFIG));
    if let Some(Body::Config(c)) = slot(s, app, "config", "azctl-settings-config-slot", &mut cfg).map(|d| &d.body) {
        cfg.add_child(facts(vec![
            ("azctl-settings-turso-url", or_dash(c.effective.turso_url.as_deref())),
            ("azctl-settings-for-env", c.effective.env.clone()),
            ("azctl-settings-domain", c.effective.domain.clone()),
            ("azctl-settings-default-env", c.default_env.clone()),
            ("azctl-settings-config-file", c.config_path.clone()),
            ("azctl-settings-keychain", c.keychain.clone()),
            ("azctl-settings-secrets-repo", or_dash(c.secrets.repo.as_deref())),
        ]));
        let rows = c
            .envs
            .iter()
            .map(|(name, e)| {
                Row::texts(vec![
                    name.clone(),
                    or_dash(e.turso_url.as_deref()),
                    or_dash(e.domain.as_deref()),
                    e.admin_port.map_or_else(|| "9100".to_string(), |p| p.to_string()),
                ])
            })
            .collect();
        cfg.add_child(table(
            "config-envs",
            &[
                ("azctl-settings-col-env", 12.0),
                ("azctl-settings-col-turso-url", 48.0),
                ("azctl-settings-col-domain", 28.0),
                ("azctl-settings-col-admin-port", 12.0),
            ],
            rows,
            app,
        ));
    }
    col.add_child(ui::card_help("azctl-settings-config", "azctl-settings-config-tip", Vec::new(), cfg));
}

/// The environment AzCtl works on, and the dev environment's status.
fn settings_environment(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let choices = s.env_choices();
    let names: Vec<&str> = choices.iter().map(String::as_str).collect();
    let env_index = s.env_index(&choices);
    col.add_child(ui::card_help(
        "azctl-settings-environment",
        "azctl-settings-environment-tip",
        Vec::new(),
        vcol(
            "",
            vec![
                segmented(&names, env_index, ids::ENV, app, Seg::Env),
                quiet(t_args(
                    "azctl-settings-runs-against",
                    &[
                        ("env", Arg::from(s.env_or_dev())),
                        ("source", Arg::from(t(s.env_source.key()))),
                    ],
                )),
            ],
        ),
    ));
    let mut dev = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::DEV_STATUS));
    dev.add_child(form_row(vec![
        button("azctl-settings-check-dev", "dev-status-run", app, Act::DevStatus),
        button("azctl-page-local", "dev-status-local", app, Act::Page(Page::Local)),
    ]));
    let stopped = s
        .slots
        .get("dev-status")
        .and_then(|x| x.error.as_ref())
        .is_some_and(|e| e.kind == azctl::api::kinds::NO_ENVIRONMENT);
    let doc = if stopped {
        dev.add_child(quiet(tr("azctl-settings-dev-stopped")));
        None
    } else {
        slot(s, app, "dev-status", "azctl-settings-dev-slot", &mut dev).map(|d| &d.body)
    };
    if let Some(Body::DevStatus(d)) = doc {
        dev.add_child(facts(vec![
            (
                "azctl-settings-mode",
                t_args(
                    "azctl-settings-mode-value",
                    &[
                        ("mode", Arg::from(t(if d.mode == "vms" { "azctl-local-vms" } else { "azctl-local-processes" }))),
                        ("layout", Arg::from(&d.layout)),
                        ("block", Arg::from(&d.block)),
                    ],
                ),
            ),
            ("azctl-overview-endpoint", d.endpoint.clone()),
            ("azctl-settings-control", d.control_url.clone()),
            ("azctl-local-token-server", d.token_url.clone()),
        ]));
        let nodes = d
            .nodes
            .iter()
            .map(|n| Row {
                label: format!("{} {}", n.name, if n.alive { "up" } else { "down" }),
                cells: vec![
                    text(n.name.clone()),
                    text(n.pid.map_or_else(|| "-".to_string(), |p| p.to_string())),
                    if n.alive {
                        badge(tr("azctl-word-up"), Tone::Ok)
                    } else {
                        badge(tr("azctl-local-down"), Tone::Bad)
                    },
                    text(match &n.admin {
                        Some(a) => t_args(
                            "azctl-settings-admin-status",
                            &[
                                ("role", Arg::from(or_dash(a.role.as_deref()))),
                                ("ready", Arg::from(t(if a.ready { "azctl-settings-ready" } else { "azctl-settings-not-ready" }))),
                                ("applied", Arg::from(a.applied_index.map_or_else(|| "-".to_string(), |x| x.to_string()))),
                                ("objects", Arg::from(a.objects.map_or_else(|| "-".to_string(), |x| x.to_string()))),
                            ],
                        ),
                        None => or_dash(n.error.as_deref()),
                    }),
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            })
            .collect();
        dev.add_child(table(
            "dev-nodes",
            &[
                ("azctl-overview-col-node", 12.0),
                ("azctl-local-col-pid", 12.0),
                ("azctl-overview-col-state", 14.0),
                ("azctl-settings-col-admin-status", 62.0),
            ],
            nodes,
            app,
        ));
        let services = d
            .services
            .iter()
            .map(|x| {
                Row::texts(vec![
                    local::service_title(&x.name),
                    x.pid.map_or_else(|| "-".to_string(), |p| p.to_string()),
                    t(if x.alive { "azctl-word-up" } else { "azctl-local-down" }),
                ])
            })
            .collect();
        dev.add_child(table(
            "dev-services",
            &[
                ("azctl-settings-col-service", 40.0),
                ("azctl-local-col-pid", 30.0),
                ("azctl-overview-col-state", 30.0),
            ],
            services,
            app,
        ));
    }
    col.add_child(card("azctl-settings-dev", dev));
}

/// The language of the app's words, and the kit's settings page (mode, shortcuts, About).
fn settings_appearance(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let languages: Vec<&str> = azul_appkit::args::LanguagePref::ALL.iter().map(|l| l.key()).collect();
    let mut kit_ref = s.kit.clone();
    let language = kit_ref
        .downcast_ref::<kit::Kit>()
        .map_or(0, |k| k.language().index());
    col.add_child(ui::card_help(
        "azctl-settings-appearance",
        "azctl-settings-appearance-tip",
        Vec::new(),
        vcol(
            "",
            vec![
                div(look::FIELD)
                    .with_child(para(tr("kit-general-language"), look::FIELD_LABEL))
                    .with_child(segmented(&languages, language, ids::LANGUAGE, app, Seg::Language)),
                form_row(vec![button(
                    "azctl-settings-open-kit",
                    ids::KIT_SETTINGS,
                    app,
                    Act::OpenKitSettings,
                )]),
            ],
        ),
    ));
}

#[cfg(test)]
#[path = "tests/view_tests.rs"]
mod tests;

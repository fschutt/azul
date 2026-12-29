//! The coverage views (iso/docs/REVIEW-AZCTL-2026-10.md "Coverage"): every table of the control
//! database an operator needs, shown where its decision is made - the placement per datacenter on
//! the Overview, the operator's actions and a node's own log on Logs, vouchers, bans and the cash
//! checkouts waiting on Customers, the certificates, their renewal job and the nodes' Turso tokens
//! on Keys & secrets, the failover domain on Network, the runtime knobs on Settings, the buckets
//! and the cold archive on Capacity, the drive pool on Connections. Sealed and secret values never
//! show: only that they are there, their size, their dates.

use azul::prelude::*;

use crate::{
    format,
    forms::{Field, Toggle},
    ids,
    l10n::{t, t_args, tr, Arg},
    model::{
        placement_warnings, Body, CapacityDoc, CertState, ConnectionsDoc, IncidentDriveDoc,
        SecretsStatusDoc,
    },
    ui::{
        badge, button, card, card_help, facts, form_row, hrow, para, primary, quiet, table,
        toggle, vcol, Row, Tone,
    },
    view::{pending, slot},
    Act, AzCtl,
};

/// `-` for nothing, else the time in UTC.
fn at(t: Option<i64>) -> String {
    t.map_or_else(|| "-".to_string(), format::utc)
}

// ==== Overview: where every block stands ====

/// The Placement card: each block's nodes by datacenter, and a warning for every block that
/// would not survive the loss of one datacenter (more than `m` of its pieces in one, or a node
/// whose datacenter is not known).
pub fn placement(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let Some(Body::Status(st)) = s.doc("status").map(|d| &d.body) else {
        return;
    };
    let failed = s.slots.get("placement").and_then(|x| x.error.as_ref());
    let placed = match s.doc("placement").map(|d| &d.body) {
        Some(Body::Placement(p)) => Some(p),
        _ => None,
    };
    let mut body = vcol("min-width: 0px;", Vec::new());
    let Some(p) = placed else {
        let why = match failed {
            Some(f) if f.kind == azctl::api::kinds::USAGE => t("azctl-overview-placement-old"),
            Some(f) => t_args(
                "azctl-overview-placement-failed",
                &[("message", Arg::from(&f.message))],
            ),
            None => t("azctl-frame-fetching"),
        };
        body.add_child(quiet(why));
        col.add_child(
            card_help(
                "azctl-overview-placement",
                "azctl-overview-placement-tip",
                Vec::new(),
                body,
            )
            .with_id(ids::id(ids::PLACEMENT)),
        );
        return;
    };
    // the local environment's servers all stand on this computer: there is no datacenter to
    // spread over, so its placement is no warning
    let local = s.env_kind().is_dev();
    let warnings = if local { Vec::new() } else { placement_warnings(st, p) };
    let mut head = Vec::new();
    if local {
        head.push(badge(tr("azctl-overview-placement-local"), Tone::Ok));
    } else if warnings.is_empty() {
        head.push(badge(tr("azctl-overview-placement-ok"), Tone::Ok));
    } else {
        head.push(badge(
            t_args(
                "azctl-overview-placement-warnings",
                &[("count", Arg::from(warnings.len()))],
            ),
            Tone::Bad,
        ));
        let mut w = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::PLACEMENT_WARNING));
        for line in &warnings {
            w.add_child(para(
                format!("\u{26a0} {line}"),
                "font-weight: 600; overflow-wrap: anywhere;",
            ));
        }
        body.add_child(w);
    }
    let rows = p
        .blocks
        .iter()
        .flat_map(|b| {
            b.slots.iter().map(move |n| {
                let row = Row::texts(vec![
                    b.block.clone(),
                    n.node.clone().unwrap_or_else(|| "-".to_string()),
                    match n.datacenter.as_deref() {
                        Some(dc) if !dc.trim().is_empty() => dc.to_string(),
                        _ => t("azctl-overview-not-known"),
                    },
                    n.site.clone().unwrap_or_else(|| "-".to_string()),
                ]);
                match &n.node {
                    Some(node) => row.with_menu(crate::ui::node_menu(node)),
                    None => row,
                }
            })
        })
        .collect();
    body.add_child(table(
        "placement-table",
        &[
            ("azctl-overview-col-block", 16.0),
            ("azctl-overview-col-node", 18.0),
            ("azctl-overview-col-datacenter", 36.0),
            ("azctl-overview-col-site", 30.0),
        ],
        rows,
        app,
    ));
    col.add_child(
        card_help(
            "azctl-overview-placement",
            "azctl-overview-placement-tip",
            head,
            body,
        )
        .with_id(ids::id(ids::PLACEMENT)),
    );
}

// ==== Logs: the operator's actions, a node's own log ====

/// The Operator actions card (`audit`): every operator action of the last 30 days.
pub fn audit(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "audit", "azctl-logs-audit-slot", &mut body).map(|d| &d.body) {
        Some(Body::Audit(a)) => {
            // the signed chain of the window: intact, or where it breaks
            if a.chain_broken() {
                body.add_child(crate::ui::note(
                    t_args("azctl-logs-audit-chain-broken", &[("where", Arg::from(&a.chain))]),
                    Tone::Bad,
                ));
            } else if a.chain == "ok" {
                body.add_child(badge(tr("azctl-logs-audit-chain-ok"), Tone::Ok));
            }
            let rows = a
                .entries
                .iter()
                .map(|e| {
                    Row::texts(vec![
                        format::utc(e.at),
                        e.actor.clone(),
                        e.key_id.clone().unwrap_or_else(|| "-".to_string()),
                        e.action.clone(),
                        e.detail.clone().unwrap_or_default(),
                    ])
                })
                .collect();
            body.add_child(table(
                "audit-table",
                &[
                    ("azctl-logs-col-when", 20.0),
                    ("azctl-logs-col-actor", 10.0),
                    ("azctl-logs-col-key", 14.0),
                    ("azctl-logs-col-action", 20.0),
                    ("azctl-logs-col-detail", 36.0),
                ],
                rows,
                app,
            ));
            if a.truncated {
                body.add_child(quiet(tr("azctl-logs-audit-capped")));
            }
        }
        _ => body.add_child(pending(s, "audit", "azctl-logs-audit-slot")),
    }
    col.add_child(
        card_help("azctl-logs-audit", "azctl-logs-audit-tip", Vec::new(), body)
            .with_id(ids::id(ids::AUDIT)),
    );
}

/// The Node log card: one node's own log ring (kernel, init, s3d) and its boots, RINIT17's
/// `node logs`; Follow fetches it again on every poll.
pub fn node_log(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let node = s.filters.logs_node.trim().to_string();
    let mut body = vcol("min-width: 0px;", Vec::new());
    // the buttons are there before a node is typed: typing does not redraw the page, so a
    // button that appeared only with a node would show up only after some other redraw
    let controls = vec![
        button("azctl-logs-show", ids::NODE_LOG_SHOW, app, Act::Refresh),
        toggle(
            "azctl-logs-follow",
            s.forms.node_log_follow,
            ids::NODE_LOG_FOLLOW,
            app,
            Toggle::NodeLogFollow,
        ),
    ];
    if node.is_empty() {
        let mut row = form_row(controls);
        row.add_child(quiet(tr("azctl-logs-type-node")));
        body.add_child(row);
        col.add_child(
            card_help("azctl-logs-node-log", "azctl-logs-node-log-tip", Vec::new(), body)
                .with_id(ids::id(ids::NODE_LOG)),
        );
        return;
    }
    body.add_child(form_row(controls));
    match slot(s, app, "node-logs", "azctl-logs-node-slot", &mut body).map(|d| &d.body) {
        Some(Body::NodeLogs(n)) => {
            body.add_child(quiet(t_args(
                "azctl-logs-lines-of-boot",
                &[
                    ("n", Arg::from(n.lines.len())),
                    ("boot", Arg::from(n.boot_id.as_deref().unwrap_or("-"))),
                ],
            )));
            let rows = n
                .lines
                .iter()
                .map(|l| {
                    Row::texts(vec![
                        format::utc(l.at_ms.div_euclid(1000)),
                        l.src.clone(),
                        l.level.clone(),
                        l.message.clone(),
                    ])
                })
                .collect();
            body.add_child(table(
                "node-log-table",
                &[
                    ("azctl-logs-col-time", 22.0),
                    ("azctl-logs-col-source", 10.0),
                    ("azctl-logs-col-level", 8.0),
                    ("azctl-logs-col-message", 60.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(pending(s, "node-logs", "azctl-logs-node-slot")),
    }
    let mut boots = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::NODE_BOOTS));
    if let Some(Body::NodeLogs(n)) = slot(s, app, "node-boots", "azctl-logs-boots-slot", &mut boots).map(|d| &d.body) {
        let rows = n
            .boots
            .iter()
            .map(|b| {
                let mut lines = t_args("azctl-logs-boot-lines", &[("n", Arg::from(b.lines))]);
                if b.dropped > 0 {
                    lines.push_str(&t_args("azctl-logs-boot-dropped", &[("n", Arg::from(b.dropped))]));
                }
                if !b.clock_ok {
                    lines.push_str(&t("azctl-logs-boot-no-clock"));
                }
                Row::texts(vec![
                    b.boot_id.clone(),
                    format::utc(b.started_at),
                    b.phase.clone(),
                    format!("{} {}", b.release, b.slot.as_deref().unwrap_or("")),
                    b.upgrade.clone().unwrap_or_else(|| "-".to_string()),
                    b.last_error.clone().unwrap_or_else(|| "-".to_string()),
                    lines,
                ])
            })
            .collect();
        boots.add_child(table(
            "node-boots-table",
            &[
                ("azctl-logs-col-boot", 12.0),
                ("azctl-logs-col-started", 18.0),
                ("azctl-logs-col-phase", 10.0),
                ("azctl-logs-col-release", 12.0),
                ("azctl-logs-col-upgrade", 14.0),
                ("azctl-logs-col-last-error", 18.0),
                ("azctl-logs-col-lines", 16.0),
            ],
            rows,
            app,
        ));
    }
    body.add_child(boots);
    col.add_child(
        card_help(
            &t_args("azctl-logs-node-log-of", &[("node", Arg::from(node))]),
            "azctl-logs-node-log-tip",
            Vec::new(),
            body,
        )
        .with_id(ids::id(ids::NODE_LOG)),
    );
}

// ==== Customers: vouchers, bans, the cash checkouts waiting, a drive's claims ====

pub fn vouchers(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "vouchers", "azctl-customers-vouchers-slot", &mut body).map(|d| &d.body) {
        Some(Body::Vouchers(v)) => {
            body.add_child(crate::ui::hrow(
                "gap: 18px; flex-wrap: wrap; padding-bottom: 6px;",
                vec![
                    crate::ui::facts_dom(vec![("azctl-customers-issued", crate::ui::text(v.summary.issued.to_string()))]),
                    crate::ui::facts_dom(vec![("azctl-customers-redeemed-count", crate::ui::text(v.summary.redeemed.to_string()))]),
                    crate::ui::facts_dom(vec![("azctl-customers-voided-count", crate::ui::count_badge(v.summary.voided, Tone::Muted))]),
                ],
            ));
            let rows = v
                .vouchers
                .iter()
                .map(|x| {
                    let worth = match (x.months, x.value_cents) {
                        (Some(m), _) if m > 0 => t_args("azctl-customers-months", &[("n", Arg::from(m))]),
                        (_, Some(c)) if c > 0 => format::eur(c),
                        _ => "-".to_string(),
                    };
                    let state = if x.voided {
                        "azctl-customers-voided"
                    } else if x.redeemed {
                        "azctl-customers-redeemed"
                    } else {
                        "azctl-customers-open"
                    };
                    Row::texts(vec![
                        x.code_hash.chars().take(12).collect(),
                        x.tier.clone().unwrap_or_else(|| t("azctl-customers-any-tier")),
                        worth,
                        x.channel.clone(),
                        t(state),
                    ])
                })
                .collect();
            body.add_child(table(
                "vouchers-table",
                &[
                    ("azctl-customers-col-hash", 22.0),
                    ("azctl-customers-col-tier", 14.0),
                    ("azctl-customers-col-worth", 18.0),
                    ("azctl-customers-col-channel", 26.0),
                    ("azctl-customers-col-state", 20.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(pending(s, "vouchers", "azctl-customers-vouchers-slot")),
    }
    col.add_child(
        card_help("azctl-customers-vouchers-card", "azctl-customers-vouchers-tip", Vec::new(), body)
            .with_id(ids::id(ids::VOUCHERS)),
    );
}

pub fn bans(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "bans", "azctl-customers-bans-slot", &mut body).map(|d| &d.body) {
        Some(Body::Bans(b)) => {
            let rows = b
                .bans
                .iter()
                .map(|x| {
                    let state = if x.locked {
                        t("azctl-customers-locked")
                    } else {
                        t_args("azctl-customers-grace-left", &[("hours", Arg::from(x.hours_left.unwrap_or(0)))])
                    };
                    Row::texts(vec![
                        x.drive.clone(),
                        x.bucket.clone(),
                        x.reason.clone().unwrap_or_else(|| "-".to_string()),
                        format::utc(x.ban_until),
                        state,
                        t(if x.bucket_ban_until.is_some() { "azctl-word-yes" } else { "azctl-customers-not-yet" }),
                    ])
                    .picks(Act::ShowDrive(x.drive.clone()), false)
                })
                .collect();
            body.add_child(table(
                "bans-table",
                &[
                    ("azctl-customers-col-drive", 14.0),
                    ("azctl-customers-col-bucket", 14.0),
                    ("azctl-customers-col-reason", 26.0),
                    ("azctl-customers-col-grace-ends", 20.0),
                    ("azctl-customers-col-state", 14.0),
                    ("azctl-customers-col-nodes-know", 12.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(pending(s, "bans", "azctl-customers-bans-slot")),
    }
    col.add_child(
        card_help("azctl-customers-banned-drives", "azctl-customers-banned-drives-tip", Vec::new(), body)
            .with_id(ids::id(ids::BANS)),
    );
}

/// The cash checkouts waiting for their money (above the code check of the Cash by post page).
pub fn cash_waiting(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "cash-list", "azctl-customers-cash-list-slot", &mut body).map(|d| &d.body) {
        Some(Body::CashList(c)) => {
            body.add_child(crate::ui::hrow(
                "gap: 18px; flex-wrap: wrap; padding-bottom: 6px;",
                vec![
                    crate::ui::facts_dom(vec![("azctl-customers-waiting-count", crate::ui::text(c.waiting.len().to_string()))]),
                    crate::ui::facts_dom(vec![("azctl-customers-waiting-amount", crate::ui::text(format::eur(c.waiting_cents)))]),
                    crate::ui::facts_dom(vec![(
                        "azctl-customers-expired-count",
                        crate::ui::count_badge(i64::try_from(c.expired.len()).unwrap_or(i64::MAX), Tone::Warn),
                    )]),
                ],
            ));
            let rows = c
                .waiting
                .iter()
                .chain(c.expired.iter())
                .map(|w| {
                    Row::texts(vec![
                        w.checkout_id.clone(),
                        t_args(
                            "azctl-customers-tier-x-months",
                            &[("tier", Arg::from(&w.tier)), ("months", Arg::from(w.months))],
                        ),
                        format::eur(w.amount_cents),
                        format::utc_date(w.created_at),
                        format::utc_date(w.expires_at),
                        w.status.replace('_', " "),
                    ])
                })
                .collect();
            body.add_child(table(
                "cash-list-table",
                &[
                    ("azctl-customers-col-checkout", 22.0),
                    ("azctl-customers-col-tier", 22.0),
                    ("azctl-customers-col-amount", 12.0),
                    ("azctl-customers-col-made", 14.0),
                    ("azctl-customers-col-expires", 14.0),
                    ("azctl-customers-col-status", 16.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(pending(s, "cash-list", "azctl-customers-cash-list-slot")),
    }
    col.add_child(
        card_help("azctl-customers-waiting", "azctl-customers-waiting-tip", Vec::new(), body)
            .with_id(ids::id(ids::CASH_LIST)),
    );
}

/// A drive's pick-ups and recovery keys (never a key or a hash).
pub fn drive_claims(col: &mut Dom, d: &IncidentDriveDoc) {
    let claims = match &d.claims {
        Some(c) => {
            let mut words = t_args(
                "azctl-customers-pick-ups-value",
                &[("used", Arg::from(c.used)), ("max", Arg::from(c.max))],
            );
            if let Some(u) = c.until {
                words.push_str(&t_args("azctl-customers-until", &[("date", Arg::from(format::utc_date(u)))]));
            }
            words
        }
        None => t("azctl-customers-no-claim"),
    };
    let r = &d.recovery_keys;
    let mut keys = t_args("azctl-customers-keys-count", &[("n", Arg::from(r.count))]);
    if r.legacy {
        keys.push_str(&t("azctl-customers-legacy-key"));
    }
    if let Some(t) = r.newest_created_at {
        keys.push_str(&t_args("azctl-customers-newest-key", &[("date", Arg::from(format::utc_date(t)))]));
    }
    col.add_child(
        card(
            "azctl-customers-claims",
            facts(vec![("azctl-customers-pick-ups", claims), ("azctl-customers-recovery-keys", keys)]),
        )
        .with_id(ids::id(ids::DRIVE_CLAIMS)),
    );
}

// ==== Keys & secrets: certificates, the renewal job, the nodes' Turso tokens ====

fn cert_rows(prefix: &str, blocks: &[CertState]) -> Vec<Row> {
    blocks
        .iter()
        .map(|b| {
            Row::texts(vec![
                prefix.to_string(),
                b.block.clone(),
                at(b.not_after),
                b.days_left.map_or_else(|| t("azctl-word-none"), |d| t_args("azctl-finance-days", &[("n", Arg::from(d))])),
                t(if b.due { "azctl-keys-renewal-due" } else { "azctl-word-ok" }),
            ])
        })
        .collect()
}

pub fn certs(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "cert-status", "azctl-keys-certs-slot", &mut body).map(|d| &d.body) {
        Some(Body::CertStatus(c)) => {
            let mut rows = cert_rows(&c.domain, &c.blocks);
            if let Some(f) = &c.failover {
                rows.extend(cert_rows(
                    &t_args("azctl-keys-failover-domain", &[("domain", Arg::from(&f.domain))]),
                    &f.blocks,
                ));
            }
            body.add_child(table(
                "certs-table",
                &[
                    ("azctl-keys-col-domain", 30.0),
                    ("azctl-overview-col-block", 12.0),
                    ("azctl-keys-col-valid-until", 26.0),
                    ("azctl-keys-col-left", 14.0),
                    ("", 18.0),
                ],
                rows,
                app,
            ));
            let mut job = Vec::new();
            match &c.schedule {
                Some(sch) if sch.installed => {
                    job.push(badge(tr("azctl-keys-renewal-installed"), Tone::Ok));
                    job.push(quiet(sch.file.clone()));
                }
                Some(_) => {
                    job.push(badge(tr("azctl-keys-no-renewal"), Tone::Warn));
                    job.push(primary("azctl-keys-schedule", ids::CERT_SCHEDULE, app, Act::PlanCertSchedule));
                }
                None => job.push(quiet(tr("azctl-keys-renewal-unknown"))),
            }
            body.add_child(form_row(job));
        }
        _ => body.add_child(pending(s, "cert-status", "azctl-keys-certs-slot")),
    }
    col.add_child(
        card_help("azctl-keys-certs", "azctl-keys-certs-tip", Vec::new(), body).with_id(ids::id(ids::CERTS)),
    );
}

pub fn node_tokens(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let Some(Body::SecretsStatus(st)) = s.doc("secrets-status").map(|d| &d.body) else {
        col.add_child(pending(s, "secrets-status", "azctl-keys-status-slot"));
        return;
    };
    node_tokens_of(col, st, app);
}

fn node_tokens_of(col: &mut Dom, st: &SecretsStatusDoc, app: &RefAny) {
    if let Some(why) = &st.rows_error {
        // no server could be checked: the reason stands where the badge and the list would be
        col.add_child(
            card_help(
                "azctl-keys-node-tokens",
                "azctl-keys-node-tokens-tip",
                Vec::new(),
                crate::ui::note(why.clone(), Tone::Warn),
            )
            .with_id(ids::id(ids::NODE_TOKENS)),
        );
        return;
    }
    let rows = st
        .node_tokens
        .iter()
        .map(|n| {
            let mut row = Row::texts(vec![
                n.node.clone(),
                at(n.in_use_until),
                at(n.next_until),
                n.days_left.map_or_else(|| t("azctl-keys-not-reported"), |d| t_args("azctl-finance-days", &[("n", Arg::from(d))])),
            ]);
            // a server whose token the database refuses (it was made again): a fresh one now
            row.cells.push(button(
                "azctl-keys-token-give",
                &format!("{}-{}", ids::TOKEN_GIVE, n.node),
                app,
                Act::PlanTokenGive(n.node.clone()),
            ));
            row
        })
        .collect();
    let soon = st.node_tokens.iter().filter(|n| n.days_left.is_some_and(|d| d < 7)).count();
    let head = if soon > 0 {
        vec![badge(t_args("azctl-keys-ending-soon", &[("n", Arg::from(soon))]), Tone::Bad)]
    } else {
        vec![badge(tr("azctl-keys-none-ending"), Tone::Ok)]
    };
    col.add_child(
        card_help(
            "azctl-keys-node-tokens",
            "azctl-keys-node-tokens-tip",
            head,
            table(
                "node-tokens-table",
                &[
                    ("azctl-overview-col-node", 14.0),
                    ("azctl-keys-col-in-use-until", 26.0),
                    ("azctl-keys-col-renewal-until", 26.0),
                    ("azctl-keys-col-left", 16.0),
                    ("", 18.0),
                ],
                rows,
                app,
            ),
        )
        .with_id(ids::id(ids::NODE_TOKENS)),
    );
}

// ==== Network: the failover domain (D36) ====

pub fn failover(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "failover", "azctl-network-failover-slot", &mut body).map(|d| &d.body) {
        Some(Body::Failover(f)) => {
            let configured = f.zone_id.is_some() && f.dns_token;
            let certs_ok = !f.certs.is_empty() && f.certs.iter().all(|c| !c.due && c.not_after.is_some());
            let wanted = ("wanted", Arg::from(f.records_wanted));
            let records = match f.records_present {
                Some(p) if p >= f.records_wanted => t_args("azctl-network-records-in-sync", &[("present", Arg::from(p)), wanted]),
                Some(p) => t_args("azctl-network-records-run-sync", &[("present", Arg::from(p)), wanted]),
                None => t_args("azctl-network-records-not-read", &[wanted]),
            };
            body.add_child(facts(vec![
                ("azctl-keys-col-domain", f.domain.clone()),
                ("azctl-network-switch", t(if f.on { "azctl-network-switch-on" } else { "azctl-word-off" })),
                (
                    "azctl-network-configured",
                    t(if configured { "azctl-network-configured-yes" } else { "azctl-network-configured-no" }),
                ),
                ("azctl-network-node-records", records),
                (
                    "azctl-keys-certs",
                    t(if certs_ok { "azctl-network-certs-ok" } else { "azctl-network-certs-missing" }),
                ),
            ]));
            let switch = if f.on {
                crate::ui::button_with_tip(
                    "azctl-network-switch-off-button",
                    ids::FAILOVER_DISABLE,
                    app,
                    Act::PlanFailover(false),
                    t("azctl-network-failover-switch-tip"),
                )
            } else if configured {
                crate::ui::primary_with_tip(
                    "azctl-network-switch-on-button",
                    ids::FAILOVER_ENABLE,
                    app,
                    Act::PlanFailover(true),
                    t("azctl-network-failover-switch-tip"),
                )
            } else {
                crate::ui::unable(
                    "azctl-network-switch-on-button",
                    "azctl-network-configure-first",
                    ids::FAILOVER_ENABLE,
                )
            };
            body.add_child(form_row(vec![switch]));
        }
        _ => body.add_child(pending(s, "failover", "azctl-network-failover-slot")),
    }
    col.add_child(
        card_help("azctl-network-failover", "azctl-network-failover-tip", Vec::new(), body)
            .with_id(ids::id(ids::FAILOVER)),
    );
}

// ==== Settings: the runtime knobs ====

pub fn knobs(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "node-config", "azctl-settings-knobs-slot", &mut body).map(|d| &d.body) {
        Some(Body::NodeConfig(k)) => {
            let rows = k
                .knobs
                .iter()
                .map(|x| {
                    let value = match (&x.value, x.sealed_bytes) {
                        (Some(v), _) if v.is_empty() => t("azctl-settings-empty"),
                        (Some(v), _) => v.clone(),
                        (None, Some(n)) => t_args("azctl-settings-sealed", &[("n", Arg::from(n))]),
                        (None, None) => "-".to_string(),
                    };
                    Row::texts(vec![
                        x.key.clone(),
                        value,
                        t(if x.signed { "azctl-settings-signed" } else { "azctl-settings-unsigned" }),
                    ])
                })
                .collect();
            body.add_child(table(
                "knobs-table",
                &[
                    ("azctl-settings-col-key", 36.0),
                    ("azctl-settings-col-value", 34.0),
                    ("", 30.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(pending(s, "node-config", "azctl-settings-knobs-slot")),
    }
    col.add_child(
        card_help("azctl-settings-knobs", "azctl-settings-knobs-tip", Vec::new(), body)
            .with_id(ids::id(ids::KNOBS)),
    );
}

// ==== Capacity: buckets and the cold archive ====

pub fn buckets(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, app, "buckets", "azctl-capacity-buckets-slot", &mut body).map(|d| &d.body) {
        Some(Body::Buckets(b)) => {
            let rows = b
                .buckets
                .iter()
                .map(|x| {
                    let mut flags = Vec::new();
                    if x.read_only {
                        flags.push(t("azctl-capacity-read-only"));
                    }
                    if x.canary {
                        flags.push(t("azctl-capacity-canary"));
                    }
                    if let Some(t) = x.lockdown_until {
                        flags.push(t_args(
                            "azctl-capacity-lockdown-until",
                            &[("date", Arg::from(format::utc_date(t)))],
                        ));
                    }
                    if let Some(t) = x.ban_until {
                        flags.push(t_args(
                            "azctl-capacity-banned-until",
                            &[("date", Arg::from(format::utc_date(t)))],
                        ));
                    }
                    if x.deleted_at.is_some() {
                        flags.push(t("azctl-capacity-deleted"));
                    }
                    if b.sweep_pending(&x.name) {
                        flags.push(t("azctl-capacity-sweep-pending"));
                    }
                    Row::texts(vec![
                        x.name.clone(),
                        format!("b{}", x.block_id),
                        format::bytes(x.quota_bytes),
                        t_args("azctl-capacity-days", &[("n", Arg::from(x.retention_days))]),
                        if flags.is_empty() { "-".to_string() } else { flags.join(", ") },
                    ])
                })
                .collect();
            body.add_child(table(
                "buckets-table",
                &[
                    ("azctl-capacity-col-bucket", 24.0),
                    ("azctl-overview-col-block", 10.0),
                    ("azctl-capacity-col-quota", 14.0),
                    ("azctl-capacity-col-retention", 12.0),
                    ("", 40.0),
                ],
                rows,
                app,
            ));
            // a move whose sweep is pending: one click finishes it (`bucket sweep`)
            for name in &b.sweeps_pending {
                body.add_child(hrow(
                    "gap: 8px; align-items: center; margin-top: 6px;",
                    vec![
                        quiet(t_args("azctl-capacity-sweep-row", &[("bucket", Arg::from(name))])),
                        button(
                            "azctl-capacity-finish-move",
                            &format!("bucket-sweep-{name}"),
                            app,
                            Act::BucketSweep(name.clone()),
                        ),
                    ],
                ));
            }
        }
        _ => body.add_child(pending(s, "buckets", "azctl-capacity-buckets-slot")),
    }
    col.add_child(
        card_help("azctl-capacity-buckets", "azctl-capacity-buckets-tip", Vec::new(), body)
            .with_id(ids::id(ids::BUCKETS)),
    );
    offsite_repair(col, s, app);
}

/// An object whose chunks are lost ("chunks-lost" paged), repaired from its range in the
/// off-site copy: the node, the bucket, the key, and Repair (`offsite repair`).
fn offsite_repair(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let f = |label: &str, field: Field, stem: &str, ph: &str, w: f32| {
        crate::ui::field(label, field, s, app, stem, ph, w)
    };
    let body = form_row(vec![
        f("azctl-capacity-offsite-node", Field::OffsiteNode, "offsite-node", "n1", 120.0),
        f("azctl-capacity-offsite-bucket", Field::OffsiteBucket, "offsite-bucket", "", 200.0),
        f("azctl-capacity-offsite-key", Field::OffsiteKey, "offsite-key", "", 320.0),
        button("azctl-capacity-offsite-run", ids::OFFSITE_REPAIR, app, Act::PlanOffsiteRepair),
    ]);
    col.add_child(card_help(
        "azctl-capacity-offsite-repair",
        "azctl-capacity-offsite-repair-tip",
        Vec::new(),
        body,
    ));
}

pub fn cold(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if let Some(Body::Capacity(c)) = s.doc("capacity").map(|d| &d.body) {
        cold_of(col, c, app);
    }
}

fn cold_of(col: &mut Dom, c: &CapacityDoc, app: &RefAny) {
    if c.cold.is_empty() {
        return;
    }
    let rows = c
        .cold
        .iter()
        .map(|x| {
            Row::texts(vec![
                x.block.clone(),
                x.bundles.to_string(),
                format::bytes(x.bytes),
                x.pending.to_string(),
                at(x.last_upload_at),
            ])
        })
        .collect();
    col.add_child(
        card_help(
            "azctl-capacity-cold",
            "azctl-capacity-cold-tip",
            Vec::new(),
            table(
                "cold-table",
                &[
                    ("azctl-overview-col-block", 16.0),
                    ("azctl-capacity-col-bundles", 14.0),
                    ("azctl-capacity-col-bytes", 18.0),
                    ("azctl-capacity-col-waiting", 22.0),
                    ("azctl-capacity-col-last-upload", 30.0),
                ],
                rows,
                app,
            ),
        )
        .with_id(ids::id(ids::COLD)),
    );
}

// ==== Connections: the drive pool ====

pub fn pool(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if let Some(Body::Connections(c)) = s.doc("connections").map(|d| &d.body) {
        pool_of(col, c, app);
    }
}

fn pool_of(col: &mut Dom, c: &ConnectionsDoc, app: &RefAny) {
    if c.pool.is_empty() {
        return;
    }
    let rows = c
        .pool
        .iter()
        .map(|p| {
            Row::texts(vec![
                p.tier.clone(),
                p.slots.to_string(),
                p.oldest_at.map_or_else(|| "-".to_string(), format::utc_date),
            ])
        })
        .collect();
    let empty = c.pool.iter().filter(|p| p.slots == 0).count();
    let head = if empty > 0 {
        vec![badge(t_args("azctl-connections-tiers-empty", &[("n", Arg::from(empty))]), Tone::Bad)]
    } else {
        vec![badge(tr("azctl-connections-tiers-ready"), Tone::Ok)]
    };
    col.add_child(
        card_help(
            "azctl-connections-pool",
            "azctl-connections-pool-tip",
            head,
            table(
                "pool-table",
                &[
                    ("azctl-customers-col-tier", 30.0),
                    ("azctl-connections-col-ready", 30.0),
                    ("azctl-connections-col-oldest", 40.0),
                ],
                rows,
                app,
            ),
        )
        .with_id(ids::id(ids::POOL)),
    );
}

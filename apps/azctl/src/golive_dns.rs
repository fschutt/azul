//! Go-live > DNS: the public names of the storage and the servers, kept at the DNS provider as
//! the control database says they should be, and the servers' reverse DNS (the name an address
//! answers to, which mail and some networks check). Each card lists the differences first, read
//! as a plan that changes nothing; its button plans the change again and asks before it runs.

use azul::prelude::*;

use crate::golive::{self, GAct, Plan, StepStatus};
use crate::l10n::{t, tr};
use crate::model::ActionDoc;
use crate::ui::{card_help, form_row, note, quiet, unable, vcol, Tone};
use crate::AzCtl;

/// The DNS status: every record as the control database says, from the sync's plan.
#[must_use]
pub fn status(plan: Option<&ActionDoc>, local: bool) -> StepStatus {
    if local {
        return StepStatus::not_needed(t("azctl-golive-dns-status-local"));
    }
    match plan {
        None => golive::unread(),
        Some(p) if p.steps.is_empty() => StepStatus::done(t("azctl-golive-dns-status-same")),
        Some(p) => StepStatus::to_do(golive::count("azctl-golive-dns-status-differ", p.steps.len())),
    }
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::PlanDnsSync => golive::plan(app, s, info, Plan::DnsSync, &golive::Call::DnsSync { dry_run: true }),
        GAct::PlanDnsRdns => golive::plan(app, s, info, Plan::DnsRdns, &golive::Call::DnsRdns { dry_run: true }),
        _ => {}
    }
}

/// A plan's lines, each one change.
fn plan_lines(body: &mut Dom, plan: &ActionDoc) {
    for line in &plan.steps {
        body.add_child(crate::ui::para(line.clone(), crate::look::MONO));
    }
    for w in &plan.warnings {
        body.add_child(note(w.clone(), Tone::Warn));
    }
}

/// The records card: what differs, and the button that makes them match.
fn records_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("gap: 6px; min-width: 0px;", Vec::new());
    let _ = golive::slot(s, app, golive::DNS_KEY, "azctl-golive-dns-records", &mut body);
    let plan = golive::dns_plan(s, golive::DNS_KEY);
    match plan {
        None => body.add_child(quiet(tr("azctl-golive-dns-not-read"))),
        Some(p) if p.steps.is_empty() => body.add_child(note(tr("azctl-golive-dns-status-same"), Tone::Ok)),
        Some(p) => {
            body.add_child(quiet(golive::count("azctl-golive-dns-status-differ", p.steps.len())));
            plan_lines(&mut body, p);
        }
    }
    let button = if plan.is_some_and(|p| !p.steps.is_empty()) {
        golive::primary("azctl-golive-dns-sync", "golive-dns-sync", app, GAct::PlanDnsSync)
    } else {
        unable("azctl-golive-dns-sync", "azctl-golive-dns-sync-why", "golive-dns-sync")
    };
    body.add_child(form_row(vec![button]));
    card_help("azctl-golive-dns-records", "azctl-golive-dns-records-tip", Vec::new(), body)
}

/// The reverse DNS card: every address and the name it should answer to, and the button.
fn rdns_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("gap: 6px; min-width: 0px;", Vec::new());
    let _ = golive::slot(s, app, golive::RDNS_KEY, "azctl-golive-dns-rdns", &mut body);
    match golive::dns_plan(s, golive::RDNS_KEY) {
        None => body.add_child(quiet(tr("azctl-golive-dns-not-read"))),
        Some(p) if p.steps.is_empty() => body.add_child(quiet(tr("azctl-golive-dns-rdns-none"))),
        Some(p) => plan_lines(&mut body, p),
    }
    body.add_child(form_row(vec![golive::button(
        "azctl-golive-dns-rdns-set",
        "golive-dns-rdns",
        app,
        GAct::PlanDnsRdns,
    )]));
    card_help("azctl-golive-dns-rdns", "azctl-golive-dns-rdns-tip", Vec::new(), body)
}

/// The screen: the records, the reverse DNS.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if s.env_or_dev() == "dev" {
        col.add_child(note(tr("azctl-golive-dns-status-local"), Tone::Muted));
        return;
    }
    col.add_child(records_card(s, app));
    col.add_child(rdns_card(s, app));
}

#[cfg(test)]
#[path = "tests/golive_dns_tests.rs"]
mod tests;

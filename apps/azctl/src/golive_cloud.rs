//! Go-live > Cloud services: the token server (access, payments, the servers' certificates and
//! tokens) and the watcher (the alerts), which run at Cloudflare. This screen deploys them itself
//! through Cloudflare's API: it shows each one's state (deployed or not, which build, which
//! secrets are stored here and which Cloudflare holds), sends it its secrets from the secrets
//! store, and uploads its build with its settings, its schedule and its address. Cloudflare's own
//! token and account are entered here too.

use azctl::api::{Worker, WorkerState, WorkersDoc};
use azul::{dialog::{FileDialog, FileOpenResult}, prelude::*};

use crate::golive::{self, field, secret_field, Call, GAct, GField, Plan, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::ui::{badge, card_help, facts_words, form_row, hrow, info, note, quiet, vcol, Tone};
use crate::AzCtl;

/// The secrets store's keys of Cloudflare's token, account and zone.
pub const CF_TOKEN_KEY: &str = "cloudflare.token";
pub const CF_ACCOUNT_KEY: &str = "cloudflare.account_id";
pub const CF_ZONE_KEY: &str = "cloudflare.zone_id";

/// The file of the store the three keys belong to (the part of a key before its dot).
pub const CF_FILE: &str = "cloudflare";

/// Cloudflare's keys with the fields that hold their text: what one Save stores in one run.
pub const CF_KEYS: [(&str, GField); 3] = [
    (CF_TOKEN_KEY, GField::CfToken),
    (CF_ACCOUNT_KEY, GField::CfAccount),
    (CF_ZONE_KEY, GField::CfZone),
];

/// What a Worker is called in the window.
#[must_use]
pub fn worker_title(w: Worker) -> &'static str {
    match w {
        Worker::TokenServer => "azctl-golive-cloud-token-server",
        Worker::Watcher => "azctl-golive-cloud-watcher",
    }
}

/// The cloud services' status: both deployed, with every secret stored here at Cloudflare too.
#[must_use]
pub fn status(doc: Option<&WorkersDoc>) -> StepStatus {
    let Some(d) = doc else {
        return golive::unread();
    };
    if d.local {
        return StepStatus::not_needed(t("azctl-golive-cloud-status-local"));
    }
    if !d.cloudflare {
        return StepStatus::to_do(t("azctl-golive-cloud-status-no-cloudflare"));
    }
    for w in &d.workers {
        let name = w.worker.map(|x| t(worker_title(x))).unwrap_or_default();
        if w.deployed != Some(true) {
            return StepStatus::to_do(t_args("azctl-golive-cloud-status-not-deployed", &[("what", Arg::from(name))]));
        }
        let unsent = w.secrets.iter().filter(|r| r.stored && r.at_cloudflare == Some(false)).count();
        if unsent > 0 {
            return StepStatus::to_do(t_args(
                "azctl-golive-cloud-status-unsent",
                &[("what", Arg::from(name)), ("n", Arg::from(unsent))],
            ));
        }
    }
    StepStatus::done(t("azctl-golive-cloud-status-done"))
}

/// Whether the build on this computer is newer than the deployed one: they differ.
#[must_use]
pub fn build_words(w: &WorkerState) -> String {
    match (&w.deployed_build, &w.local_build) {
        (_, None) => t("azctl-golive-cloud-build-none-here"),
        (Some(d), Some(l)) if d == l => t_args("azctl-golive-cloud-build-same", &[("build", Arg::from(l.as_str()))]),
        (Some(d), Some(l)) => t_args(
            "azctl-golive-cloud-build-other",
            &[("deployed", Arg::from(d.as_str())), ("here", Arg::from(l.as_str()))],
        ),
        (None, Some(l)) => t_args("azctl-golive-cloud-build-here", &[("build", Arg::from(l.as_str()))]),
    }
}

/// The address a Worker's domain field asks for: a DNS name, or blank for its default.
///
/// # Errors
/// A name that is none.
pub fn domain_input(typed: &str) -> Result<String, String> {
    let d = typed.trim().trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() || azctl::api::cert_zone_ok(&d) {
        Ok(d)
    } else {
        Err(t_args("azctl-golive-cloud-err-domain", &[("domain", Arg::from(typed.trim()))]))
    }
}

/// The app and the Worker a build folder is picked for.
pub struct BundleRef {
    pub app: RefAny,
    pub worker: Worker,
}

/// The folder dialog's answer: the Worker's build is deployed from there.
extern "C" fn on_bundle(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let picked = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|r| r.path.into_option())
        .map(|p| p.inner.as_str().to_string());
    let Some(path) = picked else {
        return Update::DoNothing;
    };
    let Some((mut app, worker)) = data.downcast_ref::<BundleRef>().map(|r| (r.app.clone(), r.worker)) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.golive.bundles.insert(worker, path);
    }
    Update::RefreshDom
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        // one run for the whole Save: three runs read the same encrypted file at once, and the
        // last to replace it kept only its own key (A1-3)
        GAct::CloudflareSave => golive::store_secrets(app, s, info, CF_FILE, &CF_KEYS),
        GAct::PlanWorkerPush(w) => {
            golive::plan(app, s, info, Plan::WorkerPush, &Call::WorkerPush { worker: *w, dry_run: true });
        }
        GAct::PlanWorkerDeploy(w) => {
            let bundle = s.golive.bundles.get(w).cloned();
            golive::plan(
                app,
                s,
                info,
                Plan::WorkerDeploy,
                &Call::WorkerDeploy {
                    worker: *w,
                    bundle,
                    dry_run: true,
                },
            );
        }
        GAct::PickBundle(w) => {
            let data = RefAny::new(BundleRef { app: app.clone(), worker: *w });
            let title = crate::l10n::label("azctl-golive-cloud-pick-build-title");
            let _request = FileDialog::open_directory(title, OptionString::None, data, on_bundle);
        }
        GAct::WorkerDomainSave(w) => match domain_input(s.golive.get(GField::WorkerDomain(*w))) {
            Ok(domain) => {
                let call = Call::WorkerSetting {
                    worker: *w,
                    name: azctl::api::WORKER_DOMAIN_KEY.to_string(),
                    value: domain,
                };
                golive::submit(app, s, info, &call, Vec::new());
            }
            Err(why) => golive::refuse(s, &why),
        },
        _ => {}
    }
}

/// Cloudflare's token, account and zone: stored or not, and the fields to enter them.
fn cloudflare_card(s: &AzCtl, app: &RefAny, doc: Option<&WorkersDoc>) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    if let Some(d) = doc {
        body.add_child(if d.cloudflare {
            badge(t("azctl-golive-cloud-cloudflare-set"), Tone::Ok)
        } else {
            badge(t("azctl-golive-cloud-cloudflare-missing"), Tone::Warn)
        });
    }
    body.add_child(form_row(vec![
        secret_field("azctl-golive-cloud-cf-token", GField::CfToken, s, app, "golive-cf-token", 260.0),
        info("azctl-golive-cloud-cf-token-tip"),
    ]));
    body.add_child(form_row(vec![
        field("azctl-golive-cloud-cf-account", GField::CfAccount, s, app, "golive-cf-account", "", 260.0),
        info("azctl-golive-cloud-cf-account-tip"),
        field("azctl-golive-cloud-cf-zone", GField::CfZone, s, app, "golive-cf-zone", "", 260.0),
        info("azctl-golive-cloud-cf-zone-tip"),
    ]));
    body.add_child(form_row(vec![golive::button(
        "azctl-golive-save-secret",
        "golive-cf-save",
        app,
        GAct::CloudflareSave,
    )]));
    card_help("azctl-golive-cloud-cloudflare", "azctl-golive-cloud-cloudflare-tip", Vec::new(), body)
}

/// A secret's mark: yes, no, or not asked.
fn mark(v: Option<bool>) -> Dom {
    match v {
        Some(true) => badge(t("azctl-golive-yes"), Tone::Ok),
        Some(false) => badge(t("azctl-golive-no"), Tone::Warn),
        None => badge(t("azctl-golive-unknown"), Tone::Muted),
    }
}

/// One Worker: its facts, its secrets, its buttons.
fn worker_card(s: &AzCtl, app: &RefAny, w: &WorkerState) -> Dom {
    let Some(worker) = w.worker else {
        return quiet(String::new());
    };
    let stem = format!("golive-{}", worker.name());
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    if let Some(p) = &w.problem {
        body.add_child(note(p.clone(), Tone::Warn));
    }
    let deployed = match w.deployed {
        Some(true) => t("azctl-golive-yes"),
        Some(false) => t("azctl-golive-no"),
        None => t("azctl-golive-unknown"),
    };
    let picked = s.golive.bundles.get(&worker).cloned();
    body.add_child(facts_words(vec![
        (t("azctl-golive-cloud-script"), w.script.clone()),
        (t("azctl-golive-cloud-deployed"), deployed),
        (
            t("azctl-golive-cloud-changed"),
            w.modified_on.clone().unwrap_or_else(|| "-".to_string()),
        ),
        (t("azctl-golive-cloud-build"), build_words(w)),
        (
            t("azctl-golive-cloud-build-from"),
            picked.or_else(|| w.bundle.clone()).unwrap_or_else(|| t("azctl-golive-cloud-build-none-here")),
        ),
        (
            t("azctl-golive-cloud-domains"),
            if w.domains.is_empty() { "-".to_string() } else { w.domains.join(", ") },
        ),
    ]));
    // the secrets: stored here, held by Cloudflare
    let mut rows = vcol("gap: 2px; min-width: 0px;", Vec::new());
    rows.add_child(hrow(
        "gap: 8px;",
        vec![
            quiet(t("azctl-golive-cloud-secret")),
            quiet(t("azctl-golive-cloud-stored-here")),
            quiet(t("azctl-golive-cloud-at-cloudflare")),
        ],
    ));
    for r in &w.secrets {
        rows.add_child(hrow(
            "gap: 8px; min-width: 0px;",
            vec![
                crate::ui::para(r.var.clone(), crate::look::MONO),
                mark(Some(r.stored)),
                mark(r.at_cloudflare),
            ],
        ));
    }
    body.add_child(rows);
    body.add_child(form_row(vec![
        field(
            "azctl-golive-cloud-domain",
            GField::WorkerDomain(worker),
            s,
            app,
            &format!("{stem}-domain"),
            w.domains.first().map_or("", String::as_str),
            260.0,
        ),
        golive::button("azctl-golive-cloud-domain-save", &format!("{stem}-domain-save"), app, GAct::WorkerDomainSave(worker)),
        info("azctl-golive-cloud-domain-tip"),
    ]));
    body.add_child(form_row(vec![
        golive::button("azctl-golive-cloud-push", &format!("{stem}-push"), app, GAct::PlanWorkerPush(worker)),
        golive::button("azctl-golive-cloud-pick-build", &format!("{stem}-pick"), app, GAct::PickBundle(worker)),
        golive::primary("azctl-golive-cloud-deploy", &format!("{stem}-deploy"), app, GAct::PlanWorkerDeploy(worker)),
    ]));
    card_help(worker_title(worker), worker_tip(worker), Vec::new(), body)
}

fn worker_tip(w: Worker) -> &'static str {
    match w {
        Worker::TokenServer => "azctl-golive-cloud-token-server-tip",
        Worker::Watcher => "azctl-golive-cloud-watcher-tip",
    }
}

/// The screen: Cloudflare, then each Worker.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = golive::slot(s, app, golive::WORKERS_KEY, "azctl-golive-section-cloud", col);
    let doc = golive::workers_doc(s);
    if doc.is_some_and(|d| d.local) {
        col.add_child(note(tr("azctl-golive-cloud-status-local"), Tone::Muted));
        return;
    }
    col.add_child(cloudflare_card(s, app, doc));
    for w in doc.map(|d| d.workers.as_slice()).unwrap_or_default() {
        col.add_child(worker_card(s, app, w));
    }
}

#[cfg(test)]
#[path = "tests/golive_cloud_tests.rs"]
mod tests;

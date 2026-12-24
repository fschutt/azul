//! The scenes of one site (Visitors, Load, Monitor, Versions, Health) and of the advanced part of the databases, with the invented day of the core
//! crate (`SampleSite`). Nothing here reaches a machine, and the screens say so in words.

use std::sync::Arc;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{Act, Effect},
    ws_advdb::AdvAct,
    ws_databases::{DatabaseSheet, DatabasesAct},
    ws_jobs::WsJob,
    ws_changes::ChangesAct,
    ws_nav::{Section, View},
    ws_numbers::{File, NumbersAct},
    ws_outside::{OutAct, OutField},
    ws_site::SiteAct,
    ws_site_backend::SampleSite,
    ws_site_keys::{KeyField, KeysAct, Place},
};

static SCENES: &[&str] = &["site-keys", "site-keys-new", "site-keys-stop", "site-keys-shown", "site-changes", "site-changes-all", "site-changes-file", "site-visitors", "site-visitors-today", "site-visitors-apart", "site-load", "site-load-file", "site-monitor", "site-versions", "site-versions-back", "site-health", "site-health-advanced", "site-health-test-mail", "databases-advanced"];

pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// Does what the button does, with the jobs of these screens run at once: a picture shows the answer and not the waiting.
pub(crate) fn act(ws: &mut Ws, act: SiteAct) {
    for effect in crate::ws_actions::reduce(ws, Act::Site(act)) {
        if let Effect::Job(job) = effect {
            if let WsJob::Site(job) = *job {
                let _next = crate::ws_host_site::apply(ws, crate::ws_site::run(*job));
            }
        }
    }
    (ws.running, ws.busy) = (0, None);
}

fn start(ws: &mut Ws, view: View, failing: bool) {
    crate::ws_e2e_net::scene(ws, "net-pages").unwrap_or_default();
    ws.services.backends.site = Arc::new(SampleSite::new(azul_appkit::update::unix_now(), failing));
    ws.site_ui = crate::ws_site::SiteUi::default();
    ws.open_section(if view == View::Databases { Section::Databases } else { Section::Pages });
    ws.tab = ws.views().iter().position(|one| *one == view).unwrap_or(0);
    // The page of a company with no database is the first step of the guide, and nothing else.
    if view == View::Databases {
        crate::ws_e2e::press(ws, Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Add)));
        ws.databases_ui.drafts.name = "Shop".to_string();
        ws.databases_ui.drafts.set(crate::ws_databases::DatabaseField::Server, "mysql://shop@db1.example.net:3306/shop");
        crate::ws_e2e::press(ws, Act::Databases(DatabasesAct::Add));
        ws.notice = None;
    }
}

pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "site-visitors" | "site-visitors-today" | "site-visitors-apart" => {
            start(ws, View::SiteVisitors, false);
            act(ws, SiteAct::Numbers(if name == "site-visitors-today" { NumbersAct::Range(1) } else { NumbersAct::Look }));
            if name == "site-visitors-apart" {
                act(ws, SiteAct::Numbers(NumbersAct::Apart));
            }
        }
        "site-load" | "site-load-file" => {
            start(ws, View::SiteLoad, false);
            act(ws, SiteAct::Numbers(NumbersAct::Look));
            if name == "site-load-file" {
                act(ws, SiteAct::Numbers(NumbersAct::Export(File::Rows)));
            }
        }
        "site-changes" | "site-changes-all" | "site-changes-file" => {
            start(ws, View::SiteChanges, false);
            act(ws, SiteAct::Changes(if name == "site-changes-all" { ChangesAct::All(true) } else { ChangesAct::Look }));
            if name == "site-changes-file" {
                act(ws, SiteAct::Changes(ChangesAct::Export));
            }
        }
        "site-monitor" => {
            start(ws, View::SiteMonitor, false);
            act(ws, SiteAct::Look);
        }
        "site-versions" | "site-versions-back" => {
            start(ws, View::SiteVersions, name == "site-versions-back");
            act(ws, SiteAct::Look);
            act(ws, SiteAct::Keys(KeysAct::Look));
        }
        "site-keys" | "site-keys-new" | "site-keys-stop" | "site-keys-shown" => {
            start(ws, View::SiteKeys, false);
            act(ws, SiteAct::Keys(KeysAct::Look));
            match name {
                "site-keys-stop" => {
                    let stop = ws.site_ui.shown(&ws.workspace).and_then(|site| ws.site_ui.keys.seen(&site.host)).and_then(|seen| seen.keys.first()).map(|key| KeysAct::Stop { id: key.id.clone(), name: key.name.clone() });
                    ws.sheet = Sheet::Question(Box::new(Act::Site(SiteAct::Keys(stop.ok_or("no key")?))));
                }
                "site-keys-new" | "site-keys-shown" => {
                    act(ws, SiteAct::Keys(KeysAct::New));
                    ws.site_ui.keys.form.set(KeyField::Name, "GitHub");
                    if name == "site-keys-shown" {
                        act(ws, SiteAct::Keys(KeysAct::Place(Place::Show)));
                        act(ws, SiteAct::Keys(KeysAct::Make));
                    }
                }
                _ => {}
            }
        }
        "site-health" | "site-health-advanced" | "site-health-test-mail" => {
            start(ws, View::SiteHealth, false);
            act(ws, SiteAct::Look);
            if name != "site-health" {
                act(ws, SiteAct::Out(OutAct::Toggle));
            }
            if name == "site-health-test-mail" {
                ws.site_ui.out.set(OutField::To, "me@example.org");
                act(ws, SiteAct::Out(OutAct::Test));
            }
        }
        "databases-advanced" => {
            start(ws, View::Databases, false);
            act(ws, SiteAct::Adv(AdvAct::Toggle));
        }
        other => return Err(format!("no scene named {other}")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_site_test.rs"]
mod ws_e2e_site_test;

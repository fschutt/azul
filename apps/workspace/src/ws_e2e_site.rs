//! The scenes of one site (Visitors, Load, Monitor, Versions, Health) and of the advanced part of the databases, with the invented day of the core
//! crate and invented servers (`SampleSite`). Nothing here reaches a machine, and the screens say so in words.

use std::sync::Arc;

use azproxy::relay::topology::config::{even_map, Kind, Node, Role, Topology};
use azworkspace_core::stalwart_plan::Secret;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{Act, Effect},
    ws_advdb::{AdvAct, AdvField},
    ws_databases::{DatabaseSheet, DatabasesAct},
    ws_jobs::WsJob,
    ws_changes::ChangesAct,
    ws_nav::{Section, View},
    ws_numbers::{File, NumbersAct},
    ws_site::SiteAct,
    ws_site_backend::SampleSite,
    ws_site_keys::{KeyField, KeysAct, Place},
};

const SCENES: [&str; 20] = ["site-keys", "site-keys-new", "site-keys-stop", "site-keys-shown", "site-changes", "site-changes-all", "site-changes-file", "site-visitors", "site-visitors-today", "site-visitors-apart", "site-load", "site-load-file", "site-monitor", "site-versions", "site-versions-back", "site-health", "databases-advanced", "databases-replicas", "databases-promote", "databases-shards"];

pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The primary and two replicas of a shop.
pub(crate) fn replicas() -> Topology {
    let node = |at: u8, role: Role| Node { role, ..Node::new(&format!("db{at}"), &format!("mysql://shop@db{at}.example.net:3306/shop"), &format!("DB_DB{at}")) };
    Topology { kind: Kind::Replicas, epoch: 3, nodes: vec![node(1, Role::Primary), node(2, Role::Replica), node(3, Role::Replica)], ..Topology::default() }
}

fn shards() -> Topology {
    let mut topology = replicas();
    topology.kind = Kind::Sharded;
    topology.shard_claim = Some("tenant".to_string());
    for (node, shard) in topology.nodes.iter_mut().zip(["north", "south", "south"]) {
        node.shard = shard.to_string();
        node.role = if node.name == "db3" { Role::Replica } else { Role::Primary };
    }
    topology.shard_map = even_map(&["north".to_string(), "south".to_string()]);
    topology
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

fn start(ws: &mut Ws, view: View, topology: Option<Topology>, failing: bool) {
    crate::ws_e2e_net::scene(ws, "net-pages").unwrap_or_default();
    ws.services.backends.site = Arc::new(SampleSite::new(azul_appkit::update::unix_now(), failing, topology));
    ws.site_ui = crate::ws_site::SiteUi::default();
    ws.open_section(if view == View::Databases { Section::Databases } else { Section::Pages });
    ws.tab = ws.views().iter().position(|one| *one == view).unwrap_or(0);
    // The page of a company with no database is the first step of the guide, and nothing else.
    if view == View::Databases {
        crate::ws_e2e::press(ws, Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Add)));
        (ws.databases_ui.drafts.name, ws.databases_ui.drafts.address) = ("Shop".to_string(), "mysql://db1.example.net:3306/shop".to_string());
        crate::ws_e2e::press(ws, Act::Databases(DatabasesAct::Add));
        ws.notice = None;
    }
}

pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "site-visitors" | "site-visitors-today" | "site-visitors-apart" => {
            start(ws, View::SiteVisitors, None, false);
            act(ws, SiteAct::Numbers(if name == "site-visitors-today" { NumbersAct::Range(1) } else { NumbersAct::Look }));
            if name == "site-visitors-apart" {
                act(ws, SiteAct::Numbers(NumbersAct::Apart));
            }
        }
        "site-load" | "site-load-file" => {
            start(ws, View::SiteLoad, None, false);
            act(ws, SiteAct::Numbers(NumbersAct::Look));
            if name == "site-load-file" {
                act(ws, SiteAct::Numbers(NumbersAct::Export(File::Rows)));
            }
        }
        "site-changes" | "site-changes-all" | "site-changes-file" => {
            start(ws, View::SiteChanges, None, false);
            act(ws, SiteAct::Changes(if name == "site-changes-all" { ChangesAct::All(true) } else { ChangesAct::Look }));
            if name == "site-changes-file" {
                act(ws, SiteAct::Changes(ChangesAct::Export));
            }
        }
        "site-monitor" => {
            start(ws, View::SiteMonitor, None, false);
            act(ws, SiteAct::Look);
        }
        "site-versions" | "site-versions-back" => {
            start(ws, View::SiteVersions, None, name == "site-versions-back");
            act(ws, SiteAct::Look);
            act(ws, SiteAct::Keys(KeysAct::Look));
        }
        "site-keys" | "site-keys-new" | "site-keys-stop" | "site-keys-shown" => {
            start(ws, View::SiteKeys, None, false);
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
        "site-health" => {
            start(ws, View::SiteHealth, None, false);
            act(ws, SiteAct::Look);
        }
        "databases-advanced" | "databases-replicas" | "databases-promote" | "databases-shards" => {
            let topology = match name {
                "databases-advanced" => None,
                "databases-shards" => Some(shards()),
                _ => Some(replicas()),
            };
            start(ws, View::Databases, topology, false);
            act(ws, SiteAct::Adv(AdvAct::Toggle));
            if name == "databases-replicas" {
                ws.site_ui.adv.set(AdvField::Name, "db4");
                ws.site_ui.adv.set(AdvField::Address, "mysql://shop@db4.example.net:3306/shop");
                ws.site_ui.adv.password = Secret::new("made-up-word");
            }
            if name == "databases-promote" {
                act(ws, SiteAct::Adv(AdvAct::Promote("db2".to_string())));
            }
        }
        other => return Err(format!("no scene named {other}")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_site_test.rs"]
mod ws_e2e_site_test;

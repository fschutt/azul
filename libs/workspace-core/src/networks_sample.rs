//! A workspace with networks for the pictures and the tests of the screens: the pages sample with the programs put on its
//! servers, two networks of Pages servers (`main` with two, `edge` with one), the mesh of the runners, a staged version and a
//! rollout on the company site, and the stand-in machines in the state the screens should show: one of the two servers of `main`
//! lags behind and does not agree. Documentation addresses only; the fingerprints are made up and say so.

use crate::{
    admin_model::{Role, Workspace},
    groups::day_of,
    installs::{Installed, Program},
    installs_fake::sample_reach,
    limits::Limits,
    networks::NetworkKind,
    pages::PagesCtx,
    pages_backend::{NetworkRead, PagesBackend},
    pages_backend_fake::FakePages,
    pages_net::Preview,
    pages_sample::sample_with_pages,
};

/// The time of the sample, in seconds since 1970: the same as the pages sample.
pub const SAMPLE_SECONDS: u64 = 1_800_000_000;

/// A made-up fingerprint of a host key.
const SAMPLE_HOST_KEY: &str = "SHA256:SAMPLEhostKEYfingerprintNOTrealAAAAAAAAAAAAA";

/// The pages sample with networks. The servers of the pages and the runners have their programs, and the networks have
/// their members.
#[must_use]
pub fn sample_with_networks() -> Workspace {
    sample_world().0
}

/// The sample and the stand-in machines that match it: what the machines hold, with the second server of `main` behind.
#[must_use]
pub fn sample_world() -> (Workspace, FakePages) {
    let mut ws = sample_with_pages();
    let limits = Limits::default();
    let today = day_of(SAMPLE_SECONDS);
    let actor = ws.people.iter().find(|p| p.role == Role::Owner).map(|p| p.id.clone()).unwrap_or_default();
    let c = PagesCtx { actor: &actor, today, limits: &limits };
    put_programs(&mut ws, &c);
    let pages_net = ws.add_network(&c, "main", NetworkKind::Pages).map(|added| added.id);
    let edge = ws.add_network(&c, "edge", NetworkKind::Pages).map(|a| a.id);
    let vms: Vec<String> = ws.pages_vm_servers().iter().map(|s| s.id.clone()).collect();
    if let (Ok(main), Ok(edge), [first, second, third]) = (&pages_net, &edge, vms.as_slice()) {
        for (net, server) in [(main, first), (main, second), (edge, third)] {
            let _ = ws.set_network_member(&c, net, server, true);
        }
        let pages: Vec<String> = ws.pages.list.iter().filter(|p| p.mode == crate::pages::PageMode::Proxy).map(|p| p.id.clone()).collect();
        if let [company, docs, press] = pages.as_slice() {
            let _ = ws.set_page_network(&c, company, main, true);
            let _ = ws.set_page_network(&c, docs, main, true);
            let _ = ws.set_page_network(&c, press, edge, true);
            stage_and_roll_out(&mut ws, &c, company);
        }
    }
    if let Ok(mesh) = ws.ensure_first_network(&c, NetworkKind::Runners) {
        let runners: Vec<String> = ws.runner_servers().iter().map(|s| s.id.clone()).collect();
        for server in &runners {
            let _ = ws.set_network_member(&c, &mesh, server, true);
        }
    }
    let machines = FakePages::new(SAMPLE_SECONDS).mirror(&ws);
    if let Some(second) = vms.get(1).map(|id| ws.program_name(id, Program::Azproxy)) {
        machines.lag_behind(&second, "www.example.org");
    }
    let reads: Vec<NetworkRead> = ws
        .networks_of_kind(NetworkKind::Pages)
        .iter()
        .filter_map(|n| machines.read_sites(&n.name).ok().map(|sites| NetworkRead { network: n.name.clone(), sites }))
        .collect();
    let _ = ws.note_sites(&reads, SAMPLE_SECONDS, today, &limits);
    (ws, machines)
}

/// The programs are on the servers of the pages and of the runners, with the host key the person confirmed.
fn put_programs(ws: &mut Workspace, c: &PagesCtx<'_>) {
    let ids: Vec<(String, Program)> = ws
        .pages_vm_servers()
        .iter()
        .map(|s| (s.id.clone(), Program::Azproxy))
        .chain(ws.runner_servers().iter().map(|s| (s.id.clone(), Program::Azci)))
        .collect();
    for (id, program) in ids {
        if let Some(server) = ws.server_mut(&id) {
            server.host_key = Some(SAMPLE_HOST_KEY.to_string());
        }
        if let Ok(plan) = ws.plan_install(c, &id, program) {
            let installed = Installed { version: format!("{} 0.1.0 (sample)", program.bin()), changed: true, reached_by: sample_reach(program), next: None, in_the_way: None };
            let _ = ws.note_installed(&plan, &installed, SAMPLE_SECONDS);
        }
    }
}

/// The company site holds new versions back, a fifth version came in, and a quarter of the visitors get it; one preview is in force.
fn stage_and_roll_out(ws: &mut Workspace, c: &PagesCtx<'_>, page: &str) {
    let _ = ws.note_page_mode(page, true);
    let Ok(label) = ws.note_page_version(page, c.today, c.limits) else { return };
    if let Ok(plans) = ws.plan_page_rollout(c, page, &label, 25) {
        if let Some(plan) = plans.first() {
            let _ = ws.note_page_rollout(page, plan, c.today, c.limits);
        }
    }
    let _ = ws.note_page_previews(page, vec![Preview { version: label, until: SAMPLE_SECONDS + 3_000 }], c.limits);
}

#[cfg(test)]
#[path = "networks_sample_test.rs"]
mod networks_sample_test;

//! A workspace with runners for the pictures and the tests of the screens: three runner machines,
//! four secret names, three agents, and some of each given to a runner. Documentation addresses
//! only, and a day that is fixed, so the pictures do not move.

use crate::{
    admin_model::{NewServer, ServerRole, Workspace},
    checks::{Check, Level},
    groups::day_of,
    groups_ops::sample_with_groups,
    limits::Limits,
    runners::{Duty, RunnersCtx},
    words::Words,
};

/// The groups sample with runners: the first owner has set them up.
#[must_use]
pub fn sample_with_runners() -> Workspace {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let today = day_of(1_800_000_000);
    let actor = ws.people.iter().find(|p| p.role == crate::admin_model::Role::Owner).map(crate::admin_model::Person::address).unwrap_or_default();
    let c = RunnersCtx { actor: &actor, today, limits: &limits };
    let mut runners = Vec::new();
    for (name, host) in [("Build runner 1", "198.51.100.21"), ("Build runner 2", "198.51.100.22"), ("Test runner", "198.51.100.23")] {
        let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
        if let Ok(added) = ws.add_server(new, &limits) {
            runners.push(added.id);
        }
    }
    for id in runners.iter().take(2) {
        if let Some(server) = ws.server_mut(id) {
            server.checks = vec![Check::new("system", Level::Ok, Words::new("azworkspace-check-system").arg("os", "Ubuntu 24.04").arg("cpu", "x86-64"))];
            server.checked_at = 1_800_000_000;
        }
    }
    let mut secrets = Vec::new();
    for name in ["Pages deploy key", "Package registry token", "Signing certificate", "Chat webhook"] {
        if let Ok(added) = ws.add_secret(&c, name) {
            secrets.push(added.id);
        }
    }
    let mut agents = Vec::new();
    for name in ["Docs agent", "Release agent", "Nightly agent"] {
        if let Ok(added) = ws.add_agent(&c, name) {
            agents.push(added.id);
        }
    }
    let ([Some(first), Some(second), Some(third)], [Some(s0), Some(s1)], [Some(a0), Some(a1)]) =
        ([runners.first(), runners.get(1), runners.get(2)], [secrets.first(), secrets.get(1)], [agents.first(), agents.get(1)])
    else {
        return ws;
    };
    let _ = ws.confirm_agent(&c, a0);
    let _ = ws.confirm_agent(&c, a1);
    let _ = ws.set_secret_access(&c, first, s0, true);
    let _ = ws.set_secret_access(&c, first, s1, true);
    let _ = ws.set_secret_access(&c, second, s1, true);
    let _ = ws.set_agent_access(&c, first, a0, true);
    let _ = ws.set_agent_access(&c, second, a1, true);
    let _ = ws.set_team_offload(&c, first, true);
    let _ = ws.set_duty(&c, third, Duty::Build, false);
    let _ = ws.set_compute(&c, second, true, true);
    ws
}

#[cfg(test)]
#[path = "runners_sample_test.rs"]
mod runners_sample_test;

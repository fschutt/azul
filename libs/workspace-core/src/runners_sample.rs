//! A workspace with runners for the pictures and the tests of the screens: three runner machines and four secret names. Documentation
//! addresses only, and a day that is fixed, so the pictures do not move.

use crate::{
    admin_model::{NewServer, ServerRole, Workspace},
    checks::{Check, Level},
    groups_ops::sample_with_groups,
    limits::Limits,
    runners::RunnersCtx,
    words::Words,
};

/// The groups sample with runners: the first owner has set them up.
#[must_use]
pub fn sample_with_runners() -> Workspace {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let actor = ws.people.iter().find(|p| p.role == crate::admin_model::Role::Owner).map(crate::admin_model::Person::address).unwrap_or_default();
    let c = RunnersCtx { actor: &actor, limits: &limits };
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
    for name in ["PAGES_DEPLOY_KEY", "REGISTRY_TOKEN", "SIGNING_CERTIFICATE", "CHAT_WEBHOOK"] {
        // drop: a name that the sample has already stays as it is
        let _ = ws.add_secret(&c, name);
    }
    ws
}

#[cfg(test)]
#[path = "runners_sample_test.rs"]
mod runners_sample_test;

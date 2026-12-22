//! What the lights of "Get a server" know from the servers of this workspace: a path that was tried on a server counts more than the word of
//! its company. The ports of a server come from its last check, port 25 to the outside from the look of the Sending tab.

use azworkspace_core::{
    admin_model::Server,
    port25_probe::Port25Verdict,
    vm::{
        lights::Probe,
        model::ProviderId,
        unblock::Channel,
    },
};

use crate::{ws::Ws, ws_vm_delete::order_of};

/// The checks of a server that say that a port answers from outside, and the path each one stands for.
static PORTS: [(&str, Channel); 2] = [("reach-443", Channel::InWeb), ("reach-25", Channel::InSmtp)];

/// The company a server is at: the one it was ordered from here, else the one the person picked for the mail server on the Sending tab.
pub(crate) fn provider_of(ws: &Ws, server: &Server) -> Option<String> {
    if let Some(intent) = order_of(ws, server) {
        return Some(intent.provider.as_str().to_string());
    }
    crate::ws_port25::picked_for(ws, &server.id).map(|entry| entry.id.to_string())
}

/// The company as one the app knows the ways of.
pub(crate) fn known_provider_of(ws: &Ws, server: &Server) -> Option<ProviderId> {
    provider_of(ws, server).and_then(|id| ProviderId::parse(&id))
}

/// What was measured at the company `entry`. Of several servers there the one that was looked at last says it.
pub(crate) fn probe_of(ws: &Ws, entry: &str) -> Probe {
    let mut servers: Vec<&Server> = ws.workspace.servers.iter().filter(|server| provider_of(ws, server).as_deref() == Some(entry)).collect();
    servers.sort_by_key(|server| server.checked_at);
    let mut probe = Probe::new();
    for server in servers {
        let at = i64::try_from(server.checked_at).unwrap_or(0);
        if at > 0 {
            for (id, channel) in PORTS {
                // the check connects from this computer: a port that does not answer may be shut by the network this computer is in
                if server.checks.iter().any(|check| check.id == id && check.level == azworkspace_core::checks::Level::Ok) {
                    probe = probe.with(channel, true, at);
                }
            }
        }
        match crate::ws_port25::looked_for(ws, &server.id) {
            Some((at, Port25Verdict::Open)) => probe = probe.with(Channel::OutSmtp, true, at),
            Some((at, Port25Verdict::Shut)) => probe = probe.with(Channel::OutSmtp, false, at),
            Some((_, Port25Verdict::Unclear)) | None => {}
        }
    }
    probe
}

#[cfg(test)]
#[path = "ws_vm_measured_test.rs"]
mod tests;

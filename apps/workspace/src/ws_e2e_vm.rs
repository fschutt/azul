//! The scenes of "Add server": the list of the vendors, the page with what to choose there and the key to paste, the address, the code
//! of the server to compare, the end, the servers that an earlier version ordered, and the sheets.
//!
//! **No scene reaches a real provider and none opens a browser.** The window of a scene has the simulators of the testbeds at the host
//! names of the companies, a key store and a list in memory (`Services::sample`). The token that belongs to an earlier server is the
//! made-up one of the simulators. The key made for a server is a real key, in the key store of the scene.

use azworkspace_core::{
    admin_model,
    registrar::Money,
    vm::{
        lights::{Direction, Role},
        list::Sort,
        model::ProviderId,
        ordered::{Ending, VmIntent, VmJournalFile, VmState},
        token::entry_name,
    },
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_e2e::{press, reset, scratch},
    ws_flow::Flows,
    ws_nav::Section,
    ws_vm_jobs::PENDING_FILE,
    ws_vm_picker::{KeyState, Place, Step, VmAct, VmField, VmUi},
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "order",
    "order-pages",
    "order-vendor",
    "order-vendor-mails-password",
    "order-own",
    "order-address",
    "order-address-password",
    "order-check",
    "order-done",
    "order-earlier",
    "sheet-order-light",
    "sheet-order-end",
    "sheet-order-end-by-hand",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// What the state op calls the step of the flow.
pub(crate) const fn step_name(vm: &VmUi) -> &'static str {
    match vm.step {
        Step::List(_) => "vendors",
        Step::Make(_) => "make",
        Step::Address(_) => "address",
        Step::Look(_) => "check",
    }
}

/// What the state op calls the place of the server.
const fn place_name(vm: &VmUi) -> &'static str {
    match vm.step {
        Step::List(None) => "none",
        Step::List(Some(Place::Own)) | Step::Make(Place::Own) | Step::Address(Place::Own) | Step::Look(Place::Own) => "own",
        Step::List(Some(Place::At(vendor))) | Step::Make(Place::At(vendor)) | Step::Address(Place::At(vendor)) | Step::Look(Place::At(vendor)) => vendor.id,
    }
}

/// What the state op calls the role of the server that is looked for.
pub(crate) const fn role_name(role: Role) -> &'static str {
    match role {
        Role::Mail => "mail",
        Role::Pages => "pages",
        Role::Runner => "runner",
    }
}

const fn key_name(key: &KeyState) -> &'static str {
    match key {
        KeyState::NotMade => "not-made",
        KeyState::Making => "making",
        KeyState::Ready(_) => "ready",
        KeyState::Failed(_) => "failed",
    }
}

const fn sort_name(sort: Sort) -> &'static str {
    match sort {
        Sort::Price => "price",
        Sort::Name => "name",
        Sort::Network => "network",
    }
}

/// The keys "Add server" adds to the state op.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let vm = &ws.vm;
    let keys = serde_json::json!({
        "order_step": step_name(vm),
        "order_place": place_name(vm),
        "order_role": role_name(vm.role),
        "order_sort": sort_name(crate::ws_vm_picker::sort_of(ws)),
        "order_key": key_name(&vm.key),
        "order_added": vm.added.is_some(),
        "order_made": vm.made.len(),
    });
    if let (Some(into), Some(from)) = (state.as_object_mut(), keys.as_object()) {
        into.extend(from.iter().map(|(name, value)| (name.clone(), value.clone())));
    }
}

/// The window on the sample workspace, on the flow "Add server", for a server that is for `role`.
/// The scene has a folder of its own, and no key is left in it from an earlier look.
pub(crate) fn start(ws: &mut Ws, name: &str, role: Role) {
    reset(ws, admin_model::sample());
    // a folder of the scene and of the thread that shows it: scenes shown at the same time (the tests of one process) pin their
    // servers' keys into known_hosts, and a key of another scene's web would make this server's key a changed one
    ws.dir = scratch().join(format!("vm-{name}-{:?}", std::thread::current().id()));
    // a key left by an earlier look at the same scene would not belong to a new server, nor would the host key it pinned
    let _gone = std::fs::remove_file(ws.dir.join(PENDING_FILE)); // drop: a scene that was never shown has none
    let _gone = std::fs::remove_file(ws.known_hosts()); // drop: a scene that was never shown has none
    ws.open_section(Section::Servers);
    press(ws, Act::Vm(VmAct::Load));
    press(ws, Act::Vm(VmAct::Start));
    press(ws, Act::Vm(VmAct::Role(role)));
}

/// The page of the vendor `id` was opened; `address` was typed, and it is the server.
pub(crate) fn server_at(ws: &mut Ws, id: &'static str, address: &str) {
    press(ws, Act::Vm(VmAct::Open(id)));
    press(ws, Act::Vm(VmAct::Next));
    ws.keep_draft(&Field::Vm(VmField::Address), address);
    press(ws, Act::Vm(VmAct::Add));
}

/// A server that an earlier version ordered at `provider`: in the account of the simulator, in the list, and among the servers of the
/// workspace. `state` is what the list says of it; its number is not known when the answer of the order was lost.
///
/// # Errors
///
/// The price of the scene is none.
pub(crate) fn earlier(ws: &mut Ws, provider: ProviderId, seq: u64, state: VmState) -> Result<VmIntent, String> {
    let price = Money::parse("5.99").ok_or("the price of the scene is none")?;
    let name = format!("azlin-{seq}");
    let sim = ws.services.vm.world.as_ref().and_then(|world| world.sim(provider)).cloned();
    let number = sim.as_ref().map(|sim| sim.place(&name));
    let intent = VmIntent {
        seq,
        provider,
        name: name.clone(),
        region: "nbg1".to_string(),
        size: "cx23".to_string(),
        price,
        currency: "EUR".to_string(),
        at: 1_796_000_000,
        state,
        server_id: number.filter(|_| state != VmState::Unknown),
        key_id: None,
        ipv4: (state != VmState::Unknown).then(|| format!("203.0.113.{}", 40 + seq % 100)),
        delete_lost: false,
    };
    let store = ws.services.vm.journal_in(&ws.dir);
    let mut file = VmJournalFile { intents: ws.vm.made.clone(), ..VmJournalFile::new() };
    file.intents.push(intent.clone());
    let _saved = store.save(&serde_json::to_vec(&file).unwrap_or_default()); // drop: the list of a scene is in memory
    if intent.ending() == Ending::AtProvider {
        let _kept = ws.services.keyring.set(&entry_name(provider), azworkspace_testbeds::vm_sim::TOKEN); // drop: the key store of a scene is in memory
    }
    if let Some(host) = &intent.ipv4 {
        let new = admin_model::NewServer { name, host: host.clone(), port: 22, user: "root".to_string(), roles: vec![admin_model::ServerRole::Pages] };
        if let Ok(added) = ws.workspace.add_server(new, &ws.limits.clone()) {
            if let Some(server) = ws.workspace.server_mut(&added.id) {
                server.order = Some(seq);
            }
        }
    }
    press(ws, Act::Vm(VmAct::Load));
    Ok(intent)
}

/// The simulator of `provider` of the window's web.
#[cfg(test)]
pub(crate) fn sim_of(ws: &Ws, provider: ProviderId) -> Option<azworkspace_testbeds::vm_sim::VmSim> {
    ws.services.vm.world.as_ref().and_then(|world| world.sim(provider)).cloned()
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "order" => start(ws, name, Role::Mail),
        "order-pages" => start(ws, name, Role::Pages),
        "order-vendor" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Open("hetzner")));
        }
        "order-vendor-mails-password" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Open("netcup")));
        }
        "order-own" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Own));
        }
        "order-address" | "order-address-password" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Open(if name == "order-address" { "hetzner" } else { "netcup" })));
            press(ws, Act::Vm(VmAct::Next));
            ws.keep_draft(&Field::Vm(VmField::Address), "203.0.113.20");
        }
        "order-check" | "order-done" => {
            // the code of the server is shown; then the person said yes, and the first look is through
            start(ws, name, Role::Mail);
            server_at(ws, "hetzner", "203.0.113.20");
            if name == "order-done" {
                press(ws, Act::ConfirmHostKey);
            }
        }
        "order-earlier" => {
            // the page of the servers: one that the app can end, on its row, and one that is in no list and that only the person can end
            start(ws, name, Role::Pages);
            earlier(ws, ProviderId::Hetzner, 1, VmState::Ready)?;
            earlier(ws, ProviderId::Linode, 2, VmState::Unknown)?;
            ws.flows = Flows::default();
            ws.server_open = ws.workspace.servers.iter().find(|server| server.order == Some(1)).map(|server| server.id.clone());
        }
        "sheet-order-light" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Light { entry: "hetzner", direction: Direction::Outbound }));
        }
        "sheet-order-end" | "sheet-order-end-by-hand" => {
            start(ws, name, Role::Pages);
            let (provider, state) = if name == "sheet-order-end" { (ProviderId::Hetzner, VmState::Ready) } else { (ProviderId::Linode, VmState::Unknown) };
            let seq = earlier(ws, provider, 1, state)?.seq;
            ws.flows = Flows::default();
            press(ws, Act::Vm(VmAct::AskEnd(seq)));
        }
        other => return Err(format!("no scene named {other} in Add server")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_vm_test.rs"]
mod tests;

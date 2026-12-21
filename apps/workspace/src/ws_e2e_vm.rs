//! The scenes of "Get a server" (the last tab of the Servers section): the providers with their
//! lights, the offers of one provider, the token step, the guided path of BuyVM, an order that waits,
//! an order whose answer was lost, a server that is ready, and the three sheets (a light, the
//! confirmation, the confirmation after the price changed). The scenes of the other sections are in
//! `ws_e2e`.
//!
//! **No scene reaches a real provider.** The window of a scene has the simulators of the testbeds at
//! the host names of the providers, a key store and a journal in memory, and a clock that only counts
//! (`Services::sample`). The text a scene types as a token is the made-up token of the simulators.
//! The key made for a server is a real key file, in a folder of the scene's own under the scratch
//! folder.

use azworkspace_core::{
    admin_model,
    vm::{
        lights::{Direction, Role},
        list,
        model::{Offer, ProviderId, Stock},
        guided,
        order::Order,
        picker::{pick, Badge, Wish},
    },
};

use crate::{
    ws::Ws,
    ws_actions::{self, Act, Effect},
    ws_e2e::{press, reset, scratch},
    ws_jobs::{self, WsJob},
    ws_nav::{Section, View},
    ws_vm_fakes::{Lose, SAMPLE_VM_TOKEN},
    ws_vm_jobs::PENDING_FILE,
    ws_vm_picker::{self, Step, VmAct, VmUi},
};

/// The scenes this file makes.
const SCENES: [&str; 13] = [
    "order",
    "order-pages",
    "order-offers",
    "order-token",
    "order-guided",
    "order-waiting",
    "order-unknown",
    "order-lost-before",
    "order-guided-stock",
    "order-ready",
    "sheet-order-light",
    "sheet-order-confirm",
    "sheet-order-price-changed",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// What the state op calls the step of the page.
pub(crate) fn step_name(vm: &VmUi) -> &'static str {
    match vm.step {
        Step::List => "list",
        Step::Offers(_) => "offers",
        Step::Token(_) => "token",
        Step::Guided => "guided",
    }
}

/// What the state op calls the role of the server that is looked for.
pub(crate) fn role_name(role: Role) -> &'static str {
    match role {
        Role::Mail => "mail",
        Role::Pages => "pages",
        Role::Runner => "runner",
    }
}

/// The keys "Get a server" adds to the state op.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let vm = &ws.vm;
    let keys = serde_json::json!({
        "order_step": step_name(vm),
        "order_role": role_name(vm.role),
        "order_offers": vm.offers.len(),
        "order_made": vm.made.len(),
        "order_sending": vm.sending,
        "order_following": vm.following.is_some(),
        "order_key": vm.key.is_some(),
    });
    if let (Some(into), Some(from)) = (state.as_object_mut(), keys.as_object()) {
        into.extend(from.iter().map(|(name, value)| (name.clone(), value.clone())));
    }
}

/// The window on the sample workspace, on the tab "Get a server", for a server that is for `role`.
/// The scene has a folder of its own, and no key is left in it from an earlier look.
pub(crate) fn start(ws: &mut Ws, name: &str, role: Role) {
    reset(ws, admin_model::sample());
    // a folder of the scene and of the thread that shows it: scenes shown at the same time (the tests of one process) pin their
    // servers' keys into known_hosts, and a key of another scene's web would make this server's key a changed one
    ws.dir = scratch().join(format!("vm-{name}-{:?}", std::thread::current().id()));
    // a key left by an earlier look at the same scene would not belong to a new order, nor would the host key it pinned
    let _gone = std::fs::remove_file(ws.dir.join(PENDING_FILE));
    let _gone = std::fs::remove_file(ws.known_hosts());
    ws.vm.role = role;
    ws.open_section(Section::Servers);
    ws.tab = Section::Servers.views().iter().position(|view| *view == View::Order).unwrap_or(0);
    press(ws, Act::Vm(VmAct::Load));
}

/// The provider is opened; its token is typed as a user types it, and the offers are read.
pub(crate) fn offers_of(ws: &mut Ws, provider: ProviderId) {
    press(ws, Act::Vm(VmAct::Provider(provider)));
    ws.drafts.vm_token = SAMPLE_VM_TOKEN.to_string();
    press(ws, Act::Vm(VmAct::TokenSave));
}

/// The offer of `provider` the page recommends; when it recommends none, the first one with stock.
pub(crate) fn first_offer(ws: &Ws, provider: ProviderId) -> Option<Offer> {
    let wish = Wish { providers: vec![provider], ..Wish::default() };
    let rows: Vec<_> = pick(&ws.vm.offers, &wish).rows.into_iter().filter(|row| row.offer.stock != Stock::OutOfStock).collect();
    let chosen = rows.iter().find(|row| row.badges.contains(&Badge::Recommended)).or_else(|| rows.first());
    chosen.map(|row| row.offer.clone())
}

/// The first offer of `provider` is chosen and its confirmation is open.
pub(crate) fn confirmation_of(ws: &mut Ws, provider: ProviderId) {
    offers_of(ws, provider);
    if let Some(offer) = first_offer(ws, provider) {
        press(ws, Act::Vm(VmAct::Choose(offer.key())));
    }
}

/// The button of the confirmation, as the window handles it, but only the call that makes the
/// server is run: whatever follows it (the waiting, the look by name) is left for the caller. The
/// jobs that were left are returned.
pub(crate) fn order_only(ws: &mut Ws) -> Vec<WsJob> {
    let Some(shown) = ws.vm.confirm.as_ref().map(Order::shown) else { return Vec::new() };
    let jobs: Vec<WsJob> = ws_actions::reduce(ws, Act::Vm(VmAct::Order(shown))).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    let mut left = Vec::new();
    for job in jobs {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        left.extend(ws_jobs::apply(ws, answer).jobs);
    }
    ws.busy = None;
    left
}

/// The simulator of `provider` of the window's web.
pub(crate) fn sim_of(ws: &Ws, provider: ProviderId) -> Option<azworkspace_testbeds::vm_sim::VmSim> {
    ws.services.vm.world.as_ref().and_then(|world| world.sim(provider)).cloned()
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "order" => start(ws, name, Role::Mail),
        "order-pages" => start(ws, name, Role::Pages),
        "order-offers" => {
            start(ws, name, Role::Mail);
            offers_of(ws, ProviderId::Hetzner);
        }
        "order-token" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
        }
        "order-guided" => {
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
        }
        "order-waiting" => {
            // the provider took the order and the server is not up yet: the app only looks
            start(ws, name, Role::Mail);
            confirmation_of(ws, ProviderId::Hetzner);
            let _waiting = order_only(ws);
        }
        "order-unknown" => {
            // the call went through and the answer was lost: nothing is ordered again
            start(ws, name, Role::Mail);
            confirmation_of(ws, ProviderId::Hetzner);
            if let Some(world) = &ws.services.vm.world {
                world.lose_next_create(Lose::After);
            }
            let _look = order_only(ws);
        }
        "order-lost-before" => {
            // the call never reached the provider: no server was made. The user looked at the
            // account, found none, and closed the order. Nothing was sent again.
            start(ws, name, Role::Mail);
            confirmation_of(ws, ProviderId::Hetzner);
            if let Some(world) = &ws.services.vm.world {
                world.lose_next_create(Lose::Before);
            }
            let _look = order_only(ws);
            let open = ws_vm_picker::open_order(ws).map(|intent| intent.seq);
            if let Some(seq) = open {
                press(ws, Act::Vm(VmAct::Dismiss(seq)));
            }
        }
        "order-guided-stock" => {
            // the shop of BuyVM has the plans of the place in stock while the watch is on: the page
            // says which plan is back and nothing is added to a cart
            start(ws, name, Role::Mail);
            press(ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
            let region = ws.vm.region.clone();
            if let Some(world) = &ws.services.vm.world {
                for plan in guided::BUYVM_PLANS.iter().filter(|plan| plan.region == region) {
                    world.shop().set_available(plan.pid, 3);
                }
            }
            press(ws, Act::Vm(VmAct::Watch(true)));
            press(ws, Act::Vm(VmAct::WatchTick));
        }
        "order-ready" => {
            // the whole way: the order, the waiting, and the server among the servers with its key
            start(ws, name, Role::Mail);
            confirmation_of(ws, ProviderId::Hetzner);
            let shown = ws.vm.confirm.as_ref().map(Order::shown);
            if let Some(shown) = shown {
                press(ws, Act::Vm(VmAct::Order(shown)));
            }
        }
        "sheet-order-light" => {
            start(ws, name, Role::Mail);
            let entry = list::lines(Role::Mail, &ws.vm.offers).into_iter().find(|line| line.provider == Some(ProviderId::Hetzner)).map(|line| line.entry.id);
            if let Some(entry) = entry {
                press(ws, Act::Vm(VmAct::Light { entry, direction: Direction::Outbound }));
            }
        }
        "sheet-order-confirm" => {
            start(ws, name, Role::Mail);
            confirmation_of(ws, ProviderId::Hetzner);
        }
        "sheet-order-price-changed" => {
            // the provider raised the price after the list was read: nothing is made, and the
            // confirmation opens again with the new price
            start(ws, name, Role::Mail);
            confirmation_of(ws, ProviderId::Hetzner);
            if let (Some(sim), Some(order)) = (sim_of(ws, ProviderId::Hetzner), ws.vm.confirm.as_ref()) {
                sim.reprice(&order.offer().size.id, "9.99");
            }
            let _again = order_only(ws);
        }
        other => return Err(format!("no scene named {other} in Get a server")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_vm_test.rs"]
mod tests;

#[cfg(test)]
#[path = "ws_e2e_vm_stock_test.rs"]
mod stock_tests;

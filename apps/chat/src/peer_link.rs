//! The iroh endpoint of peer to peer fast mode: it is bound once a conversation is kept up to date, its events are read by a timer, and what
//! `net_peers.rs` decides (who to dial, what to send, what arrived) is done here. The window's thread owns the endpoint; its calls do
//! not block.
//!
//! Without an endpoint (no meeting service, no network) the conversations work through the meeting service alone.

use azul::{
    callbacks::{CallbackInfo, TimerCallbackInfo, TimerCallbackReturn},
    iroh::{IrohConfig, IrohEndpoint, IrohEvent, IrohEventKind, IrohRelayMode},
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::l10n::{t_args, Arg};
use azul_chat_core::limits;

use crate::{
    engine,
    net::{relay_for, Arrived, Relay, ALPN, TYPING_EVERY_MS},
    ui::{wall_ms, ChatApp},
};

/// How often the endpoint's events are read (ms).
pub(crate) const PUMP_MS: u64 = 100;
/// How long after a bind that failed the next one is tried (ms).
const BIND_RETRY_MS: u64 = 30_000;

/// The endpoint and what the choice of relay was.
#[derive(Default)]
pub(crate) struct Peer {
    endpoint: Option<IrohEndpoint>,
    /// The relay setting that counts (none: the default for the meeting service's place).
    relay: Option<String>,
    retry_at: u64,
    /// The person was told that no endpoint could be bound.
    told: bool,
    /// When the battery was asked last (ms).
    battery_at: u64,
}

/// How often the battery is asked (ms): on battery this device asks the service only when no other can.
const BATTERY_EVERY_MS: u64 = 20_000;

impl Peer {
    /// The relay setting of this run.
    pub(crate) fn set_relay(&mut self, relay: Option<String>) {
        self.relay = relay;
    }
}

/// The first eight characters of an id, for the logs.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// The endpoint, bound now when a conversation needs it and the last bind is long enough ago.
fn ensure(s: &mut ChatApp, now: u64) -> Option<IrohEndpoint> {
    if let Some(endpoint) = s.peer.endpoint.clone() {
        return Some(endpoint);
    }
    if !s.net.wants_endpoint() || now < s.peer.retry_at {
        return None;
    }
    let relay = relay_for(s.peer.relay.as_deref(), s.net.server());
    let config = IrohConfig::create(ALPN);
    let config = match &relay {
        Relay::Off => config.with_relay_mode(IrohRelayMode::Disabled),
        Relay::Default => config.with_relay_mode(IrohRelayMode::Default),
        Relay::Custom(url) => config.with_relay_mode(IrohRelayMode::Custom).with_relay_url(url.as_str()),
    };
    // Without relays the devices find each other on the local network (a local test).
    let endpoint = IrohEndpoint::bind(config.with_local_discovery(relay == Relay::Off));
    if !endpoint.is_bound() {
        let why = match endpoint.recv().into_option() {
            Some(event) if event.kind == IrohEventKind::Error => event.text.as_str().to_string(),
            _ => String::from("the endpoint did not bind"),
        };
        eprintln!("[azchat] no iroh endpoint: {why}");
        println!("AZCHAT_PEER_ERROR {why}");
        s.peer.retry_at = now + BIND_RETRY_MS;
        if !s.peer.told {
            s.peer.told = true;
            s.notice = t_args("azchat-no-network", &[("why", Arg::from(why))]);
        }
        return None;
    }
    let node = endpoint.endpoint_id().as_str().to_string();
    eprintln!("[azchat] endpoint {} (relays {relay:?})", short(&node));
    println!("AZCHAT_PEER_ENDPOINT {}", short(&node));
    s.net.peer_bound(&node);
    s.peer.endpoint = Some(endpoint.clone());
    Some(endpoint)
}

/// One event of the endpoint. True when the window changes.
fn apply_event(s: &mut ChatApp, endpoint: &IrohEndpoint, info: &mut CallbackInfo, event: &IrohEvent, now: u64) -> bool {
    match event.kind {
        IrohEventKind::Ready => {
            s.net.peer_ready(event.text.as_str());
            false
        }
        IrohEventKind::PeerConnected => {
            let node = event.text.as_str();
            match s.net.peer_connected(event.peer, node, now) {
                Arrived::Chat(_) => true,
                Arrived::Waiting => false,
                Arrived::Refused => {
                    endpoint.disconnect(event.peer);
                    eprintln!("[azchat] refused {}", short(node));
                    false
                }
            }
        }
        IrohEventKind::PeerDisconnected => {
            if let Some(room) = s.net.peer_disconnected(event.peer) {
                println!("AZCHAT_PEER_DISCONNECTED {room} {}", azul_appkit::said::one_line(event.text.as_str()));
                return true;
            }
            false
        }
        IrohEventKind::Message => {
            if s.net.duty_in(event.peer, event.data.as_slice(), now) {
                return false;
            }
            let Some(me) = s.identity.as_ref() else { return false };
            let incoming = s.net.peer_message(me, event.peer, event.data.as_slice(), now);
            if incoming.took > 0 {
                // The record is taken in; it shows once its key is there, which can be a moment later.
                println!("AZCHAT_PEER_TOOK {}", incoming.took);
            }
            if let Some((room, device)) = incoming.typing {
                return s.sees_typing(room, device, now);
            }
            for out in incoming.out {
                endpoint.send_message(out.handle, out.bytes);
            }
            let changed = match incoming.changed {
                Some((room, changes)) => {
                    println!("AZCHAT_PEER_RECORDS {room} {}", changes.entries.len());
                    let left = engine::settle_unsent(s, &room);
                    engine::apply(s, info, &room, &changes) || left
                }
                None => false,
            };
            // The record is on the disk now, so its author may forget it.
            if incoming.held.is_some_and(|room| s.net.keeps(&room)) {
                for out in incoming.got {
                    endpoint.send_message(out.handle, out.bytes);
                }
            }
            changed
        }
        IrohEventKind::Error => {
            eprintln!("[azchat] iroh: {}", azul_appkit::said::one_line(event.text.as_str()));
            false
        }
        _ => false,
    }
}

/// The dials to make, the connections to end, and what is to be sent. True when the window changes.
fn flush(s: &mut ChatApp, endpoint: &IrohEndpoint) -> bool {
    for (node, room) in s.net.take_arrived() {
        println!("AZCHAT_PEER_CONNECTED {} {room}", short(&node));
    }
    for handle in s.net.take_hangups() {
        endpoint.disconnect(handle);
    }
    for dial in s.net.take_dials() {
        eprintln!("[azchat] dialing {}", short(&dial.node_id));
        let _dialing = endpoint.connect(dial.ticket.as_str());
    }
    if let Some(me) = s.identity.as_ref() {
        for out in s.net.peer_flush(me) {
            endpoint.send_message(out.handle, out.bytes);
        }
    }
    let now = wall_ms();
    if now.saturating_sub(s.peer.battery_at) >= BATTERY_EVERY_MS {
        s.peer.battery_at = now;
        let battery = azul::sensor::BatteryState::query();
        s.net.set_saves(battery.present && !battery.charging);
    }
    for out in s.net.duty_out(now) {
        endpoint.send_message(out.handle, out.bytes);
    }
    if s.net.take_peer_cap() {
        s.notice = t_args(limits::Limit::PeerConnections.key(), &[("limit", Arg::from(limits::MAX_PEER_CONNECTIONS))]);
        return true;
    }
    false
}

/// Tells the others of the open conversation that this person writes, every few seconds while they do.
pub(crate) fn say_typing(s: &mut ChatApp) {
    let now = wall_ms();
    s.net.active(now);
    if now.saturating_sub(s.said_typing) < TYPING_EVERY_MS {
        return;
    }
    let (Some(room), Some(endpoint)) = (s.current.as_deref(), s.peer.endpoint.as_ref()) else { return };
    for out in s.net.typing_out(room) {
        endpoint.send_message(out.handle, out.bytes);
    }
    s.said_typing = now;
}

/// Every [`PUMP_MS`]: the endpoint is bound when it is needed, its events are taken in, and what is to go out goes.
extern "C" fn pump(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let now = wall_ms();
    let endpoint = match data.downcast_mut::<ChatApp>() {
        Some(mut s) => ensure(&mut s, now),
        None => None,
    };
    let Some(endpoint) = endpoint else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let mut refresh = false;
    while let Some(event) = endpoint.recv().into_option() {
        if let Some(mut s) = data.downcast_mut::<ChatApp>() {
            refresh |= apply_event(&mut s, &endpoint, &mut info.callback_info, &event, now);
        }
    }
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        refresh |= flush(&mut s, &endpoint);
    }
    let scrolls = data.downcast_ref::<ChatApp>().is_some_and(|s| s.wants_scroll());
    if scrolls {
        crate::ui::scroll_later(&mut info.callback_info, &data);
    }
    if refresh {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Starts the timer that runs the endpoint (once, with the window).
pub(crate) fn start_pump(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), pump, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(PUMP_MS)));
    info.add_timer(TimerId::unique(), timer);
}

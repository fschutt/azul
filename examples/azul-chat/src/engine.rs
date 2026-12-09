//! What the meeting service's answers do to the app: the conversations the device keeps up to date, the records that land in the logs and
//! the store, the people a room lists, the notifications. `net.rs` decides (no window); `net_http.rs` runs the requests; this file
//! joins them to the app's state.

use azul::{callbacks::CallbackInfo, notification::{Notification, NotificationSound}};
use azul_appkit::{
    azlin_config::{self, Endpoint, EndpointFlags},
    l10n::{t, t_args, t_text, Arg},
};
use azul_chat_core::{
    limits,
    log::Log,
    space::{Space, SpaceState},
};
use azul_room_core::chatroom::Changes;

use crate::{
    net::{self, Net, Tracking},
    ui::{ChatApp, ScrollTo},
};

/// The environment variable that names the meeting service for this run.
pub(crate) const SERVER_VAR: &str = "AZCHAT_SERVER";

/// The environment variable that names the iroh relay for this run.
pub(crate) const RELAY_VAR: &str = "AZCHAT_RELAY";

/// The meeting service: `AZCHAT_SERVER`, else the one the shared Azlin config names (the file's `endpoints.meet`, `AZMEET_WORKER`, the
/// profile's address). The same service AzMeet uses unless the first is set. Empty: none, nothing is sent. And the iroh relay setting
/// (`AZCHAT_RELAY`, else the shared config's), none when nothing names one.
pub(crate) fn meeting_endpoints() -> (String, Option<String>) {
    let flag = std::env::var(SERVER_VAR).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let relay_flag = std::env::var(RELAY_VAR).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let home = azul::file::FilePath::get_home_dir().into_option().map(|dir| std::path::PathBuf::from(dir.inner.as_str()));
    let path = azlin_config::config_path(std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(), home.as_deref());
    let loaded = path.map(|path| {
        let (config, problem) = azlin_config::AzlinConfig::load(&path);
        if let Some(problem) = problem {
            eprintln!("[azchat] {}: {problem}", path.display());
        }
        (path, config)
    });
    let file = loaded.as_ref().map(|(path, config)| (path.as_path(), &config.endpoints));
    let env = |var: &str| std::env::var(var).ok();
    let flags = EndpointFlags { meet: flag, relay: relay_flag, ..EndpointFlags::default() };
    let resolved = azlin_config::resolve_endpoints(file, &env, &flags);
    for (source, raw, why) in &resolved.get(Endpoint::Meet).rejected {
        eprintln!("[azchat] meet from {} passed over: {raw:?} {why}", source.label());
    }
    let relay = resolved.get(Endpoint::Relay);
    let from_profile = matches!(relay.source, azlin_config::Source::Profile(_));
    let relay = net::shared_relay(relay.value.as_deref(), from_profile).map(str::to_string);
    (resolved.get(Endpoint::Meet).value.clone().unwrap_or_default(), relay)
}

/// The device's key is here and the conversations are read: the service is chosen and the conversations are kept up to date, the newest
/// first (at most [`limits::MAX_LIVE_ROOMS`]).
pub(crate) fn start(s: &mut ChatApp) {
    let (server, relay) = meeting_endpoints();
    s.net = Net::new(&server);
    s.peer.set_relay(relay);
    if !s.net.enabled() {
        println!("AZCHAT_SERVER none");
        return;
    }
    println!("AZCHAT_SERVER {}", s.net.server());
    let mut spaces: Vec<Space> = s.index.spaces.iter().filter(|sp| sp.state != SpaceState::Request).cloned().collect();
    spaces.sort_by(|a, b| b.active.cmp(&a.active));
    let now = s.now_ms();
    let name = s.name_for_records();
    for space in spaces.iter().take(limits::MAX_LIVE_ROOMS) {
        s.net.track(space, &name, false, now);
    }
}

/// Keeps conversation `room` up to date (opened, made here, or joined by a link). A `fresh` one is registered with the service first.
pub(crate) fn track(s: &mut ChatApp, room: &str, fresh: bool) {
    let Some(space) = s.index.find(room).cloned() else { return };
    let now = s.now_ms();
    let name = s.name_for_records();
    let (how, evicted) = s.net.track(&space, &name, fresh, now);
    if evicted {
        s.notice = t_args(limits::Limit::LiveRooms.key(), &[("limit", Arg::from(limits::MAX_LIVE_ROOMS))]);
    }
    match how {
        Tracking::NoSecret if !space.link.is_empty() => s.notice = t("azchat-link-no-secret"),
        Tracking::NoServer if fresh => s.notice = t("azchat-no-server"),
        _ => {}
    }
}

/// An answer's changes, applied: the records into the log and the store, the people into the space, the notice, the notifications.
/// Whether the window must be built again.
pub(crate) fn apply(s: &mut ChatApp, info: &mut CallbackInfo, room: &str, changes: &Changes) -> bool {
    let mut shown = changes.shown;
    if let Some(problem) = &changes.problem {
        s.notice = t_text(problem);
        shown = true;
    }
    if s.index.find(room).is_none() {
        return shown;
    }
    let landed = {
        let log = s.logs.entry(room.to_string()).or_insert_with(Log::new);
        net::land(log, changes, &s.me)
    };
    let people = net::merged_people(s.index.find(room).map(|sp| sp.people.as_slice()).unwrap_or_default(), s.net.people(room));
    let people_changed = s.index.find(room).is_some_and(|sp| sp.people != people);
    if people_changed {
        if let Some(sp) = s.index.find_mut(room) {
            sp.people = people;
        }
        shown = true;
    }
    if landed.records.is_empty() {
        if people_changed {
            crate::actions::save_index(s);
        }
        return shown;
    }
    shown = true;
    if let Some(sp) = s.index.find_mut(room) {
        sp.active = sp.active.max(landed.newest);
    }
    s.keep(room, &landed.records);
    let is_open = s.current.as_deref() == Some(room);
    if is_open {
        if !landed.fresh.is_empty() {
            s.scroll = Some(ScrollTo::End);
        }
        s.mark_read();
    }
    notify(s, info, room, &landed.fresh, is_open);
    shown
}

/// A notification for the messages of others that arrived, unless the person is reading that conversation, muted it, or switched
/// the notifications off. A mention comes through a muted conversation. A request is not announced.
fn notify(s: &ChatApp, info: &mut CallbackInfo, room: &str, fresh: &[net::Fresh], is_open: bool) {
    let Some(space) = s.index.find(room) else { return };
    let mentioned = fresh.iter().any(|f| f.mentions_me);
    if !net::should_notify(space, s.notifications, is_open, mentioned) {
        return;
    }
    let Some(last) = fresh.last() else { return };
    let title = space.shown_title(&s.me);
    let body = net::notification_body(&last.name, &last.text, fresh.len());
    info.post_notification(
        Notification::create(format!("azchat-{room}"), title)
            .with_body(body)
            .with_sound(if space.muted { NotificationSound::Silent } else { NotificationSound::Default }),
    );
}

/// The scheme of the link of a meeting: AzMeet registers it and opens the meeting.
const MEETING_LINK: &str = "azlin://meet/";

/// The Call button: a meeting is made here (its id and its invite secret), registered with the service in the background, and a call
/// card with its link is written into the open conversation. The link, for the caller to open too. None: there is no service, or
/// the card could not be written (the notice says why).
pub(crate) fn start_call(s: &mut ChatApp) -> Option<String> {
    if !s.net.enabled() {
        s.notice = t("azchat-call-needs-connection");
        return None;
    }
    let made = azul_room_core::crypto::random_id().ok().and_then(|room| {
        let invite = azul_room_core::crypto::Invite::generate(&room).ok()?;
        Some((room, invite))
    });
    let Some((room, invite)) = made else {
        s.notice = t("azchat-no-random");
        return None;
    };
    let link = format!("{MEETING_LINK}{room}#{}", invite.secret());
    s.net.register_meeting(&room, &invite.invite_key());
    s.write(azul_room_core::entry::Entry::call(&link, 0))?;
    println!("AZCHAT_CALL {link}");
    Some(link)
}

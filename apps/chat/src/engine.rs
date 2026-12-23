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
use azul_room_core::{chatroom::Changes, entry::Kind};

use crate::{
    net::{self, Tracking},
    ui::{self, ChatApp, ScrollTo},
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
    s.net = s.net.moved_to(&server);
    s.peer.set_relay(relay);
    if !s.net.enabled() {
        println!("AZCHAT_SERVER none");
        return;
    }
    println!("AZCHAT_SERVER {}", s.net.server());
    let mut spaces: Vec<Space> = s.index.spaces.iter().filter(|sp| sp.state != SpaceState::Request).cloned().collect();
    spaces.sort_by_key(|sp| std::cmp::Reverse(sp.active));
    let now = s.now_ms();
    let name = s.name_for_records();
    for space in spaces.iter().take(limits::MAX_LIVE_ROOMS) {
        // one that this service does not have yet (made while none was set, or at another) is registered now
        let unknown = space.registered != s.net.server();
        s.net.track(space, &name, unknown, now);
        send_unsent(s, &space.id);
    }
}

/// What this device wrote into `room` and could not send in an earlier run goes on its way.
fn send_unsent(s: &mut ChatApp, room: &str) {
    for record in s.unsent.get(room).map(Vec::as_slice).unwrap_or_default() {
        s.net.requeue(room, record);
    }
}

/// Forgets the records of `room` that left this device. Whether some did (their line "Not sent yet" goes).
pub(crate) fn settle_unsent(s: &mut ChatApp, room: &str) -> bool {
    let Some(records) = s.unsent.get_mut(room) else { return false };
    let before = records.len();
    records.retain(|r| s.net.is_waiting(room, &r.id));
    let left = records.len();
    if left == 0 {
        s.unsent.remove(room);
    }
    if left != before {
        s.keep_unsent();
    }
    left != before
}

/// Keeps conversation `room` up to date (opened, made here, or joined by a link). A `fresh` one, and one the service does not have yet, is registered first.
pub(crate) fn track(s: &mut ChatApp, room: &str, fresh: bool) {
    let Some(space) = s.index.find(room).cloned() else { return };
    let now = s.now_ms();
    let name = s.name_for_records();
    let live_before = s.net.is_live(room);
    let unknown = space.registered != s.net.server();
    let (how, evicted) = s.net.track(&space, &name, fresh || unknown, now);
    if !live_before {
        send_unsent(s, room);
    }
    if evicted && s.notice.is_empty() && s.current.as_deref() == Some(room) {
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
    if s.net.registered(room) && s.index.find(room).is_some_and(|sp| sp.registered != s.net.server()) {
        let server = s.net.server().to_string();
        if let Some(sp) = s.index.find_mut(room) {
            sp.registered = server;
        }
        crate::actions::save_index(s);
    }
    let landed = {
        let log = s.logs.entry(room.to_string()).or_default();
        net::land(log, changes, &s.me)
    };
    let known: Vec<String> = s.index.find(room).map(|sp| sp.people.iter().map(|p| p.device.clone()).collect()).unwrap_or_default();
    let people = net::merged_people(s.index.find(room).map(|sp| sp.people.as_slice()).unwrap_or_default(), s.net.people(room));
    let people_changed = s.index.find(room).is_some_and(|sp| sp.people != people);
    if people_changed {
        if let Some(sp) = s.index.find_mut(room) {
            sp.people = people;
        }
        shown = true;
        welcome(s, room, &known);
    }
    if landed.records.iter().any(|r| r.entry.kind == Kind::Place) {
        take_places(s, room);
    }
    if landed.records.is_empty() {
        if people_changed {
            crate::actions::save_index(s);
        }
        // Nothing to write: what was read so far is on the disk already.
        s.net.stored(room, s.store.is_some());
        return shown;
    }
    shown = true;
    let answered = s.thread.is_some() && landed.records.iter().any(|r| r.entry.kind == Kind::Msg && r.entry.to == s.thread);
    if answered && ui::thread_at_end(info) {
        s.thread_to_end = true;
    }
    if let Some(sp) = s.index.find_mut(room) {
        sp.active = sp.active.max(landed.newest);
    }
    let kept = s.keep(room, &landed.records);
    s.net.stored(room, kept == ui::Kept::Whole);
    let reading = s.is_reading(room, info.get_current_window_flags().has_focus);
    if !landed.fresh.is_empty() {
        follow(s, reading, ui::list_at_end(info));
    }
    let fresh: Vec<net::Fresh> = landed.fresh.into_iter().filter(|f| !s.index.is_blocked(&f.sender)).collect();
    notify(s, info, room, &fresh, reading);
    shown
}

/// Messages of others arrived in a conversation the person is reading (or not: `reading`). A list that stands at its end follows them
/// and they are read; one the person scrolled up in stays where it is, and they count as new.
pub(crate) fn follow(s: &mut ChatApp, reading: bool, at_end: bool) {
    if reading && at_end {
        s.scroll = Some(ScrollTo::End);
        s.end_tries = ui::END_TRIES;
        s.mark_read();
    }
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
            .with_sound(if space.muted || !s.sound_on { NotificationSound::Silent } else { NotificationSound::Default }),
    );
}

/// What conversation `home` says about its team becomes the team and the channels of this device: the new channels are kept up to date.
/// One that somebody took away leaves the team: what was said in it stays with this device as a conversation of its own. One that was
/// read and is empty goes, unless something is being written in it.
pub(crate) fn take_places(s: &mut ChatApp, home: &str) {
    let before: Vec<String> = s.index.spaces.iter().filter(|sp| sp.team == home).map(|sp| sp.id.clone()).collect();
    let made = match s.logs.get(home) {
        Some(log) => s.index.take_places(home, log.places()),
        None => return,
    };
    let server = s.net.server().to_string();
    for room in &made {
        s.logs.entry(room.clone()).or_default();
        // the device that made the channel registers it
        if let Some(sp) = s.index.find_mut(room) {
            sp.registered.clone_from(&server);
        }
        if s.net.live_count() < limits::MAX_LIVE_ROOMS {
            track(s, room, false);
        }
        crate::face::tell(s, room);
    }
    let was_open = s.current.clone();
    for room in &before {
        if s.index.find(room).is_some_and(|sp| sp.team == home) {
            continue;
        }
        let open = s.current.as_ref() == Some(room);
        let begun = s.drafts.contains_key(room) || open && (!s.draft.trim().is_empty() || s.voice.is_recording());
        let read = !s.net.enabled() || s.net.was_read(room);
        if read && !begun && s.logs.get(room).is_none_or(Log::is_empty) {
            crate::actions::let_go(s, room);
            continue;
        }
        let name = s.index.find(room).map(|sp| s.title_of(sp)).unwrap_or_default();
        s.notice = t_args("azchat-channel-out", &[("name", Arg::from(name))]);
        // it goes on where it is now: outside the team
        if open {
            s.team = None;
        }
    }
    if was_open.is_some() && s.current.is_none() {
        s.open(home);
    }
    if s.current.as_deref() == Some(home) && s.team.is_none() && s.index.team(home).is_some() {
        s.team = Some(home.to_string());
    }
    crate::actions::save_index(s);
}

/// Somebody who was not in `room` before (`known`: who was) is there now. A newcomer cannot read what was sealed before they came: this
/// device tells its person's picture again, and one device of those that are here tells what the conversation is.
fn welcome(s: &mut ChatApp, room: &str, known: &[String]) {
    let Some(sp) = s.index.find(room).filter(|sp| sp.state == SpaceState::Active) else { return };
    let newcomers = sp.people.iter().filter(|p| p.device != s.me && !known.contains(&p.device)).count();
    if newcomers == 0 || known.is_empty() {
        return;
    }
    if sp.people.len() <= crate::face::MAX_TOLD {
        crate::face::tell(s, room);
    }
    let speaks = known.iter().filter(|d| s.is_here(d)).min().is_some_and(|first| *first == s.me);
    if !speaks {
        return;
    }
    for entry in s.logs.get(room).map(net::told_again).unwrap_or_default() {
        s.write_in(room, entry);
    }
}

/// The meeting of a voice channel is known to the service (it forgets one that was empty for long).
pub(crate) fn keep_meeting(s: &mut ChatApp, room: &str, link: &str) {
    let invite = link.split_once('#').and_then(|(_, secret)| azul_room_core::crypto::Invite::new(room, secret));
    if let Some(invite) = invite {
        s.net.register_meeting(room, &invite.invite_key());
    }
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

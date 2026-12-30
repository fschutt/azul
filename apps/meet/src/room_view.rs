//! The room view: a room's chat, members and safety codes outside a call, joining its call.

use super::*;

/// A row's button (a room of the list, a member, a knock): the app and the row's key.
pub(crate) struct RowClick {
    pub(crate) app: RefAny,
    pub(crate) key: String,
}

/// The app and the key of a row's click.
pub(crate) fn row_click(mut data: RefAny) -> Option<(RefAny, String)> {
    let click = data.downcast_ref::<RowClick>()?;
    Some((click.app.clone(), click.key.clone()))
}

/// The room view of room `id`: its chat read now (and every 2 seconds while it is open), and with
/// `join` this device joins it when it is not in it.
pub(crate) fn open_room_view(s: &mut MeetState, id: &str, join: bool) {
    let Some(chat) = s.chats.get_mut(id) else {
        return;
    };
    if join {
        chat.join();
    }
    chat.mark_read();
    s.call.leaving = None;
    s.call.to_newest = true;
    s.open_room = Some(id.to_string());
    s.room_copied = false;
    s.notice = Text::default();
    println!("AZMEET_OPEN {id}");
    remember_room(s, id);
    // Between calls the room's chat travels over the members online: the endpoint is bound now, the first time a room's view is opened.
    ensure_endpoint(s, false);
    chat_link::open(s, id);
}

/// The room view left: the start screen, the room's chat no longer kept up.
pub(crate) fn close_room_view(s: &mut MeetState) {
    s.open_room = None;
    s.call.leaving = None;
    s.room_copied = false;
    chat_link::close(s);
    if let Some(room) = s.room.as_mut().filter(|room| room.stage == Stage::Start) {
        room.entry = None;
    }
}

/// The room view's Back: to the start screen.
pub(crate) extern "C" fn on_room_back(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        close_room_view(&mut s);
    }
    Update::RefreshDom
}

/// "Leave room": this device leaves the room (its signed leave goes out next); the others' next
/// message is under a key it has no copy of (CRYPTO.md section 7).
pub(crate) extern "C" fn on_room_leave(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(id) = s.open_room.clone() else {
        return Update::DoNothing;
    };
    s.call.leaving = None;
    // Its announcement goes while the device is still a member to sign the leave.
    chat_link::close(s);
    if let Some(chat) = s.chats.get_mut(&id) {
        chat.leave();
        println!("AZMEET_LEAVING_ROOM {id}");
        s.notice = Text::key("azmeet-leaving-room");
    }
    Update::RefreshDom
}

/// The room view's "Join call": the room's waiting room, then its call.
pub(crate) extern "C" fn on_room_call(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let job = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let Some(id) = s.open_room.clone() else {
            return Update::DoNothing;
        };
        let Some(chat) = s.chats.get(&id) else {
            return Update::DoNothing;
        };
        if chat.state != chatroom::Membership::Member {
            s.notice = Text::key("azmeet-members-only-call");
            return Update::RefreshDom;
        }
        let found = RoomInfo {
            room: id.clone(),
            code: chat.code.clone(),
            link: format!("{}{id}", rooms::APP_LINK_PREFIX),
            kind: chat.kind,
            starts_at: chat.starts_at,
            ends_at: chat.ends_at,
            invite_key: chat.invite().map(crypto::Invite::invite_key),
            invite: chat.invite().cloned(),
        };
        let Some(room) = s.room.as_mut().filter(|room| room.stage == Stage::Start) else {
            return Update::DoNothing;
        };
        room.session = room.session.wrapping_add(1);
        room.created = false;
        room.straight_in = false;
        room.stage = Stage::Waiting;
        room.copied = false;
        room.waiting = Some(found);
        room.close_waiting();
        let job = if s.watch.covers(&room.worker, wall_ms()) { None } else { room.waiting_job() };
        s.open_room = None;
        s.notice = Text::default();
        apply_join_defaults(s, &id);
        job
    };
    if let Some(job) = job {
        spawn_http(&mut info, data.clone(), job);
    }
    Update::RefreshDom
}

/// The room view's "Copy link" ("Share link" on a phone): the room's link with its invite secret.
pub(crate) extern "C" fn on_room_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let (link, share) = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let share = ui_frame::phone_now(s.form, s.window_width);
        let Some(link) = s
            .open_room
            .as_ref()
            .and_then(|id| s.chats.get(id))
            .map(|chat| chat.link(rooms::APP_LINK_PREFIX))
        else {
            return Update::DoNothing;
        };
        (link, share)
    };
    let out = crate::share::hand_out_link(&mut info, &link, share);
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        guard.room_copied = false;
        match out {
            crate::share::LinkOut::Copying => guard.copying.asked(crate::share::CopiedText::Room),
            crate::share::LinkOut::Shared => {}
        }
    }
    Update::RefreshDom
}

/// "Admit" beside a knock (`<room> <device>`): the device is let in, and gets a key at once.
pub(crate) extern "C" fn on_admit(data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, key)) = row_click(data) else {
        return Update::DoNothing;
    };
    let Some((room, device)) = key.split_once(' ') else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    if let Some(chat) = s.chats.get_mut(room) {
        chat.admit(device);
        println!("AZMEET_ADMITTING {room} {device}");
    }
    Update::RefreshDom
}

/// "Verified" beside a member (`<room> <device>`): the user compared its safety code; kept by
/// device in `meet/rooms.json`, so it holds in every room.
pub(crate) extern "C" fn on_verify(data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, key)) = row_click(data) else {
        return Update::DoNothing;
    };
    let Some((room, device)) = key.split_once(' ') else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let name = chat_member_name(s, room, device);
    if s.index.verify(device, &name) {
        s.unsaved.index = true;
        println!("AZMEET_VERIFIED {device}");
    }
    flush_files(s, &mut info, &handle);
    Update::RefreshDom
}

/// What a button of the lines over the message field carries.
pub(crate) struct WayClick {
    pub app: RefAny,
    pub room: String,
    pub way: WayOut,
}

/// "Send again" or "Register again" over the message field: the room does it with its next request.
pub(crate) extern "C" fn on_way_out(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, room, way)) = data.downcast_ref::<WayClick>().map(|c| (c.app.clone(), c.room.clone(), c.way)) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let Some(chat) = guard.chats.get_mut(&room) else {
        return Update::DoNothing;
    };
    chat.take(way);
    Update::RefreshDom
}

/// The meetings service's Retry (Settings > Meetings): it is asked again now.
pub(crate) extern "C" fn on_retry_server(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let job = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let Some(room) = s.room.as_mut().filter(|room| room.stage == Stage::Start) else {
            return Update::DoNothing;
        };
        if room.worker.is_empty() {
            room.server_status = no_server_notice();
            return Update::RefreshDom;
        }
        check_server(room, wall_ms())
    };
    spawn_http(&mut info, data.clone(), job);
    Update::RefreshDom
}

/// The app's life on a phone: the model that writes notes does not stay in memory while the app is not on the screen, nor when the
/// system wants the memory.
extern "C" fn on_lifecycle(mut data: RefAny, info: CallbackInfo) -> Update {
    use azul::dom::LifecycleEvent;
    let Some(s) = data.downcast_ref::<MeetState>() else {
        return Update::DoNothing;
    };
    match info.get_lifecycle_event().into_option() {
        Some(LifecycleEvent::Paused) => s.kept_writer.away(true),
        Some(LifecycleEvent::Resumed) => s.kept_writer.away(false),
        Some(LifecycleEvent::LowMemory) => s.kept_writer.let_go(),
        _ => {}
    }
    Update::DoNothing
}

/// The window is up: the pumps start (the iroh link, the room's polls, the chat rooms), this
/// device's identity is loaded, and what the command line asked for starts once it is.
pub(crate) extern "C" fn startup(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_lifecycle_handler(data.clone(), on_lifecycle);
    // azlin-appkit's `--shot <png>`: the window as a PNG after its settle time, then the process
    // ends (`AzMeet --screen waiting --test-pattern --shot waiting.png`).
    if let Some(kit_ref) = data.downcast_ref::<MeetState>().map(|s| s.kit.clone()) {
        kit::on_window_created(&kit_ref, &mut info);
        azul_appkit::at_login::offer(&kit_ref, &mut info, LOGIN_ITEM);
    }
    if let Some(keeper) = data.downcast_mut::<MeetState>().and_then(|mut s| s.keeper.take()) {
        keeper.watch(&mut info, data.clone());
    }
    // the links the system asks the app to open (one that started the app is delivered now)
    info.set_open_handler(data.clone(), crate::share::on_open);
    // What this machine does with H.264, found now that the window is up: the codecs open from here,
    // not from the library's constructor (`start_rooms`), where Android refuses them.
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        probe_now(&mut s);
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(data.clone(), pump_link, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(pace::BUSY_MS))),
    );
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(data.clone(), room_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(ROOM_POLL_MS))),
    );
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(data.clone(), chat_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(CHAT_TICK_MS))),
    );
    // The meetings service is asked now that the window is up: the window never waits for it.
    let first_check = data.downcast_mut::<MeetState>().and_then(|mut s| server_retry(&mut s));
    if let Some(job) = first_check {
        spawn_http(&mut info, data.clone(), job);
    }
    // The start reads no keychain. A command line that asks for a meeting is the person's command: it reads the key.
    if autostart_asked() {
        load_identity_asked(&mut data, &mut info);
    } else {
        load_identity(&mut data, &mut info);
    }
    autostart(&mut data, &mut info)
}

/// A chunk from the microphone: sent to the peers, and shown on the level meter.
pub(crate) extern "C" fn mic_on_frame(mut data: RefAny, info: CallbackInfo, frame: AudioFrame) -> Update {
    let samples: &[f32] = frame.samples.as_ref();
    let meter = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let now = now_ms(s);
        s.mic_clock.heard(now);
        send_audio(s, frame.sample_rate, frame.channels, samples);
        s.sound_check.feed(frame.sample_rate, frame.channels, samples);
        meter_change(s, samples)
    };
    if let Some((bar, level)) = meter {
        show_level(info, bar, level);
    }
    Update::DoNothing
}

pub(crate) extern "C" fn mic_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.mic_on = !s.mic_on;
        sync_mic(s);
        send_state_to_all(s);
        network_changed(s, false);
    }
    Update::RefreshDom
}

pub(crate) extern "C" fn deafen_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.call.popup = None;
        s.deafened = !s.deafened;
        if s.deafened {
            if let Some(shared) = s.playout.as_ref() {
                for jitter in lock(shared).peers.values_mut() {
                    jitter.clear();
                }
            }
        }
        send_state_to_all(s);
    }
    Update::RefreshDom
}

/// The devices close with the call or the waiting room, and nothing of it goes on in the next one: no screen share, nobody deafened.
/// The test tone and the test pattern keep the state their switches gave them, as in [`apply_join_defaults`].
pub(crate) fn close_devices(s: &mut MeetState) {
    s.screen_on = false;
    s.deafened = false;
    if s.sound_check.records() {
        s.sound_check.cancel();
        stop_check_playback(s);
    }
    if !devices_allowed() {
        return;
    }
    if !setting_on("AZMEET_TEST_TONE") {
        s.mic_on = false;
        sync_mic(s);
    }
    if !setting_on("AZMEET_TEST_PATTERN") {
        s.cam_on = false;
    }
}

/// Leaves the call: disconnects every peer, stops announcing and polling, and returns to the
/// start screen, where the room stays in "Your rooms" (its chat goes on; "Leave room" in its view
/// leaves the room itself). Returns the signed request that takes this endpoint off the room's
/// list at once (without it the meeting server drops the record after its peer TTL).
pub(crate) fn leave_meeting(s: &mut MeetState) -> Option<HttpJob> {
    // while the others can still hear that it is over
    record_run::leave(s);
    if let Some(endpoint) = s.endpoint.as_ref() {
        for r in &s.remotes {
            endpoint.disconnect(r.handle);
        }
        for p in &s.pending {
            endpoint.disconnect(p.handle);
        }
    }
    s.remotes.clear();
    s.pending.clear();
    drop_audio(s, None);
    s.transcription.leave();
    s.packetizer.reset();
    s.opus_framer.reset();
    for out in s.video_out.values_mut() {
        out.stop();
    }
    s.drop_video.clear();
    close_devices(s);
    s.plan = routes::Plan::default();
    s.plan_before = routes::Plan::default();
    s.relay = Relaying::default();
    data_tree::keep_record(s);
    s.speaker = speaker::ActiveSpeaker::new();
    // The room's chat-only viewers connected for the call's room go with the call.
    if let Some(id) = call_room_id(s) {
        chat_link::forget_room(s, &id);
    }
    s.call.leave();
    s.share_display = None;
    s.panel = SidePanel::Closed;
    s.link_status = String::from("not in a meeting");
    s.notice = Text::key("azmeet-left-meeting");
    let ts = call_signer_ts(s).unwrap_or_else(wall_ms);
    let room = s.room.as_mut()?;
    // An ended meeting is gone from the server already.
    let job = match s.identity.as_ref() {
        Some(me) if room.stage == Stage::InRoom && !room.node_id.is_empty() && !room.direct => {
            Some(HttpJob::leave(room, me, ts))
        }
        _ => None,
    };
    let left = room.room_id.clone();
    s.watch.forget(&left);
    s.direct.end_call();
    eprintln!("[azmeet] {}: left meeting {}", s.name, room.code);
    room.leave();
    job
}

pub(crate) extern "C" fn on_leave(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let job = match data.downcast_mut::<MeetState>() {
        Some(mut guard) => {
            // The chat as it stands goes into the meeting's folder before it is cleared.
            flush_files(&mut guard, &mut info, &app);
            call_ui::leave_fullscreen(&mut guard, &mut info);
            leave_meeting(&mut guard)
        }
        None => return Update::DoNothing,
    };
    if let Some(job) = job {
        spawn_http(&mut info, data.clone(), job);
    }
    Update::RefreshDom
}

/// The camera on or off: the encoders of its renditions close with it (`stop_culled`), and the
/// others hear it in the next report.
pub(crate) extern "C" fn cam_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.cam_on = !s.cam_on;
        network_changed(s, false);
    }
    Update::RefreshDom
}
pub(crate) extern "C" fn screen_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.screen_on = !s.screen_on;
        network_changed(s, false);
    }
    Update::RefreshDom
}

/// Grid or speaker view: the tiles change size, so what this side asks for changes.
pub(crate) extern "C" fn view_toggle(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.view = match s.view {
            ViewMode::Grid => ViewMode::Speaker,
            ViewMode::Speaker => ViewMode::Grid,
        };
        s.call.popup = None;
        s.call.pinned = None;
        call_ui::tiles_moved(s);
    }
    Update::RefreshDom
}

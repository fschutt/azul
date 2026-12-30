//! Direct calls wired to the iroh endpoint and the window; the messages, the safety words and the
//! recent calls are `direct.rs`.
//!
//! A connection comes up three ways. The one this side dialed for its call says hello at once.
//! One of a person whom somebody in the call brings in joins when the people on both sides said
//! yes, and waits until then. Any other, while this side is in no meetings-service meeting,
//! waits for its hello and then prompts. While this side
//! is in such a meeting, a hello is answered "busy". Once a call is taken the connection is a
//! peer like a meeting's (`accept_peer`), and the call screen, the routing and the media run as
//! they do in a meeting; nothing is announced to a meetings service.
//!
//! Lines for scripts: `AZMEET_DIRECT_ADDRESS <ticket>` when the endpoint is up,
//! `AZMEET_DIRECT_DIALING`, `AZMEET_DIRECT_RELAY_ASKS <relay>`, `AZMEET_DIRECT_RINGING <words>`, `AZMEET_DIRECT_INCOMING <words>
//! <name>`, `AZMEET_DIRECT_CALL <words> <name>`, `AZMEET_DIRECT_DECLINED <busy|no>`,
//! `AZMEET_DIRECT_BUSY <name>`, `AZMEET_DIRECT_JOINED <name>`, `AZMEET_DIRECT_LEFT <name>`.

use super::*;
use crate::direct::{
    self, AddressForm, Answer, DirectMsg, Held, Incoming, Introduction, Knock, Mark, Named, Outgoing, Person, Question, Recent, RelayWord, RosterPeer, Way,
};
use crate::reachable::{Claim, Reachable};
use crate::relays::{self, Dial, Leave, UnknownRelay};

/// This endpoint's id, empty while it is not bound.
fn own_id(s: &MeetState) -> String {
    s.endpoint
        .as_ref()
        .map(|endpoint| endpoint.endpoint_id().as_str().to_string())
        .unwrap_or_default()
}

/// This endpoint's full ticket: the one announced last, else the endpoint's now.
fn own_ticket(s: &MeetState) -> String {
    let announced = s
        .room
        .as_ref()
        .map(|room| room.ticket.clone())
        .filter(|ticket| !ticket.is_empty());
    announced.unwrap_or_else(|| {
        s.endpoint
            .as_ref()
            .map(|endpoint| endpoint.ticket().as_str().to_string())
            .unwrap_or_default()
    })
}

/// This endpoint's ticket without its IP addresses, empty while it has no relay.
fn own_relay_ticket(s: &MeetState) -> String {
    s.endpoint
        .as_ref()
        .map(|endpoint| endpoint.relay_ticket().as_str().to_string())
        .unwrap_or_default()
}

/// Whether this session has no relay at all (`--relay off`, a meeting server on this computer).
fn without_relay(s: &MeetState) -> bool {
    s.room.as_ref().is_some_and(|room| room.relay == Relay::Off)
}

/// This computer's address in the form the direct-call screen shows.
pub(crate) fn own_address(s: &MeetState) -> direct::OwnAddress {
    if s.direct.form == AddressForm::WithoutAddresses && without_relay(s) {
        return direct::OwnAddress { text: String::new(), reach: direct::Reach::NoRelay };
    }
    direct::address(s.direct.form, &own_ticket(s), &own_relay_ticket(s), &own_id(s))
}

/// The room tick looked at this endpoint's ticket. A computer knows its relay only some time after it is on the network: the
/// direct-call screen shows the new address then, which nobody has copied yet. True when the window changes.
pub(crate) fn on_own_ticket(s: &mut MeetState, ticket: OwnTicket) -> bool {
    match ticket {
        OwnTicket::AsBefore => false,
        OwnTicket::Changed => {
            s.direct.copied = false;
            s.direct.open
        }
    }
}

/// Whether this side is in a meeting of a meetings service, and in no direct call.
fn in_a_meeting(s: &MeetState) -> bool {
    accepts_peers(s) && !s.direct.in_call
}

/// Sends `msg` on connection `handle`.
fn send(s: &MeetState, handle: u64, msg: &DirectMsg) {
    if let Some(endpoint) = s.endpoint.as_ref() {
        endpoint.send_message(handle, direct::encode(msg));
    }
}

fn disconnect(s: &MeetState, handle: u64) {
    if let Some(endpoint) = s.endpoint.as_ref() {
        endpoint.disconnect(handle);
    }
}

/// Seconds since 1970, for a recent call.
fn now_secs() -> i64 {
    i64::try_from(wall_ms() / 1000).unwrap_or(i64::MAX)
}

/// Keeps the call with `person` among the recent calls, in the settings. The list has them below each other, each with "Call again": if
/// somebody else with this name is in it, both stand with their id from now on.
fn remember_call(s: &mut MeetState, person: &Person, outgoing: bool) {
    let mut call = Recent {
        name: person.name.clone(),
        mark: mark_of(s, person.who.id(), &person.name),
        address: person.who.address().to_string(),
        at: now_secs(),
        outgoing,
    };
    let shown = ui::person_name(&call.name);
    for older in &mut s.direct.recents {
        if older.address == call.address || !direct::same_name(&shown, &ui::person_name(&older.name)) {
            continue;
        }
        let who = s.endpoint.as_ref().and_then(|endpoint| Reachable::in_address(endpoint, &older.address));
        // the same person, who had another address then
        if who.as_ref().is_some_and(|who| who.is(person.who.id())) {
            continue;
        }
        call.mark = Mark::Id(person.who.id().to_string());
        if let Some(who) = who {
            older.mark = Mark::Id(who.id().to_string());
        }
    }
    direct::remember(&mut s.direct.recents, call);
    keep_recents(s);
}

/// Puts `person` into the call and among the recent calls, for a scenario (`e2e_ops.rs`): nobody is connected on `handle`.
pub(crate) fn show_person(s: &mut MeetState, handle: u64, person: Person) {
    remember_call(s, &person, false);
    s.direct.people.push((handle, person));
    mark_recents(s);
}

/// Somebody came into the call: whom it shows with an id from now on stands with it among the recent calls too.
fn mark_recents(s: &mut MeetState) {
    let marks: Vec<(String, Mark)> = s
        .direct
        .people
        .iter()
        .map(|(_, person)| (person.who.address().to_string(), mark_of(s, person.who.id(), &person.name)))
        .filter(|(_, mark)| *mark != Mark::Nothing)
        .collect();
    let mut changed = false;
    for (address, mark) in marks {
        if let Some(call) = s.direct.recents.iter_mut().find(|call| call.address == address && call.mark == Mark::Nothing) {
            call.mark = mark;
            changed = true;
        }
    }
    if changed {
        keep_recents(s);
    }
}

/// Has the settings keep the recent calls.
fn keep_recents(s: &mut MeetState) {
    let text = direct::recents_to_text(&s.direct.recents);
    remember(s, |prefs| prefs.direct_calls = Some(text));
}

/// A connection came up (`node_id` on connection `handle`). `Some(changed)` when it belongs to
/// a direct call (made, expected or perhaps coming in); `None` for a meeting's peers.
pub(crate) fn on_connected(s: &mut MeetState, handle: u64, node_id: &str) -> Option<bool> {
    let now = now_ms(s);
    // A newcomer whom somebody in the call brings in: in when the person here said so.
    if s.direct.in_call {
        if let Some(answer) = s.direct.newcomer_mut(node_id).map(|newcomer| newcomer.answer) {
            return Some(match answer {
                Answer::LetIn => {
                    hold(s, handle, node_id);
                    greet(s, handle, node_id);
                    true
                }
                Answer::Open => {
                    hold(s, handle, node_id);
                    false
                }
                Answer::TurnedDown => {
                    disconnect(s, handle);
                    false
                }
            });
        }
    }
    // The call this side dials came up: say hello, and the safety words while it rings.
    let me = own_id(s);
    let (name, ticket) = (s.name.clone(), own_ticket(s));
    if let Some(out) = s.direct.outgoing.as_mut() {
        let ours = out.handle.is_none() && out.who.is(node_id);
        if ours && out.crosses(node_id) {
            // They called too and are in the call already: nothing rings over there.
            s.direct.outgoing = None;
            disconnect(s, handle);
            return Some(true);
        }
        if ours {
            out.handle = Some(handle);
            out.words = direct::safety_words(&me, node_id);
            println!("AZMEET_DIRECT_RINGING {}", out.words);
            send(s, handle, &DirectMsg::Hello { name, ticket });
            return Some(true);
        }
    }
    // In a meetings-service meeting: the meeting's peers (a caller hears "busy" on its hello).
    if in_a_meeting(s) {
        return None;
    }
    // A device that may connect for a room's chat (`chat_link`). If it calls, it says hello on its connection (`on_hello`).
    let for_a_chat = s.chat_known.contains_key(node_id);
    if for_a_chat && !s.direct.in_call {
        return None;
    }
    // Someone calling, perhaps: a caller once it says hello. In a call, perhaps also a newcomer whose connection was faster than the word
    // about them (`on_expect`), and they can be somebody of the room, too.
    s.direct.knocks.push(Knock {
        handle,
        id: node_id.to_string(),
        since_ms: now,
        joins_as: None,
    });
    // Or a member of the room on the screen that this side has not heard of yet: the chat asks the service who it is.
    if for_a_chat || (s.chat_link.is_some() && !accepts_peers(s)) {
        return None;
    }
    Some(false)
}

/// The connection `handle` of a newcomer: it is kept, and what it says about itself with it, until
/// they are in the call ([`join`]). It hears nothing before the person here lets them in.
fn hold(s: &mut MeetState, handle: u64, node_id: &str) {
    let Some(newcomer) = s.direct.newcomer_mut(node_id) else {
        return;
    };
    let before = newcomer.connection.replace(handle).filter(|older| *older != handle);
    if let Some(older) = before {
        s.pending.retain(|p| p.handle != older);
        disconnect(s, older);
    }
    if !s.pending.iter().any(|p| p.handle == handle) {
        s.pending.push(Pending { handle, node_id: node_id.to_string(), polls: 0, held: Vec::new() });
    }
}

/// The person at this computer lets the newcomer `node_id` in, whose connection `handle` stands: they
/// hear this side's name. They are in the call once theirs is here.
fn greet(s: &mut MeetState, handle: u64, node_id: &str) {
    send(s, handle, &DirectMsg::Joins { name: s.name.clone(), ticket: own_ticket(s) });
    join(s, node_id);
}

/// Whether the ticket that the endpoint `id` says for itself leads to it. Without an endpoint nothing reads it.
fn own_claim(reader: Option<&IrohEndpoint>, id: &str, ticket: &str) -> Claim {
    reader.map_or(Claim::NamesNobody, |reader| Reachable::claimed(reader, id, ticket))
}

/// The person at the other end of connection `handle` lets this side in and says their name and their ticket.
fn on_joins(s: &mut MeetState, handle: u64, said: Introduction) -> bool {
    let said = Introduction { name: chatroom::clean_name(&said.name), ..said };
    // Faster than the word of the one who brings them.
    if let Some(knock) = s.direct.knocks.iter_mut().find(|k| k.handle == handle) {
        knock.joins_as = Some(said);
        return false;
    }
    let Some(newcomer) = s.direct.newcomers.iter_mut().find(|n| n.connection == Some(handle)) else {
        return false;
    };
    let id = newcomer.who.id().to_string();
    newcomer.says(said.name, own_claim(s.endpoint.as_ref(), &id, &said.ticket));
    // (not in yet: the question about them has their own name in it now, also when the yes was for another one)
    join(s, &id);
    true
}

/// The newcomer `node_id` is in the call, if the people on both sides said yes ([`direct::Newcomer::comes_in`]).
/// True when they are.
fn join(s: &mut MeetState, node_id: &str) -> bool {
    let Some(pos) = s.direct.newcomers.iter().position(|n| n.who.is(node_id)) else {
        return false;
    };
    let Some((handle, person)) = s.direct.newcomers[pos].comes_in() else {
        return false;
    };
    if s.direct.is_full() {
        turn_down(s, node_id);
        return false;
    }
    s.direct.newcomers.remove(pos);
    println!("AZMEET_DIRECT_JOINED {}", person.name);
    eprintln!("[azmeet] {}: {} joined the direct call", s.name, person.name);
    s.direct.people.push((handle, person));
    mark_recents(s);
    say_words(s, node_id);
    let waited = s.pending.iter().position(|p| p.handle == handle).map(|pos| s.pending.remove(pos));
    accept_peer(s, handle, node_id.to_string());
    for bytes in waited.map(|p| p.held).unwrap_or_default() {
        replay_held(s, handle, &bytes);
    }
    true
}

/// The person at this computer lets the newcomer `node_id` in: this side dials them, or takes the
/// connection that waits, or the one that will come.
fn let_in(s: &mut MeetState, node_id: &str) {
    let Some(newcomer) = s.direct.newcomer_mut(node_id) else {
        return;
    };
    newcomer.answer = Answer::LetIn;
    let (connection, way, who) = (newcomer.connection, newcomer.way, newcomer.who.clone());
    if let Some(handle) = connection {
        greet(s, handle, node_id);
        return;
    }
    match way {
        Way::TheyDial => {}
        Way::WeDial => dial_newcomer(s, &who, &Leave::KnownOnly),
    }
}

/// Dials the newcomer `who`, whom the person at this computer let in, through relays that are known here or named in `leave`. For
/// another one the dialog asks: whoever brings somebody in writes the address, and can put a relay of their own in it.
fn dial_newcomer(s: &mut MeetState, who: &Reachable, leave: &Leave) {
    match relays::dial(s, who.address(), leave) {
        // An address that cannot be dialed is nobody: the newcomer never connects.
        Dial::Started | Dial::Impossible => {}
        Dial::Unknown(relay) => {
            println!("AZMEET_DIRECT_RELAY_ASKS {}", relay.host());
            if let Some(newcomer) = s.direct.newcomer_mut(who.id()) {
                newcomer.relay = RelayWord::Asks(relay);
            }
        }
    }
}

/// "Admit" under the question that shows `name` for the newcomer `node_id`.
fn admit(s: &mut MeetState, node_id: &str, name: &str) {
    // Their own name can come while the person is about to click. The dialog asks with that one now, and the click was not for it.
    if s.direct.newcomer_mut(node_id).is_some_and(|newcomer| newcomer.name.name() == name) {
        let_in(s, node_id);
    }
}

/// The person at this computer does not let the newcomer `node_id` in.
fn turn_down(s: &mut MeetState, node_id: &str) {
    let Some(newcomer) = s.direct.newcomer_mut(node_id) else {
        return;
    };
    newcomer.answer = Answer::TurnedDown;
    if let Some(handle) = newcomer.connection.take() {
        s.pending.retain(|p| p.handle != handle);
        disconnect(s, handle);
    }
}

/// Connection `handle` is gone: a knock, the prompt it made, the call being made on it or its
/// person in the call. True when the window changes.
pub(crate) fn on_disconnected(s: &mut MeetState, handle: u64) -> bool {
    let mut changed = false;
    s.direct.knocks.retain(|k| k.handle != handle);
    if s.direct.incoming.as_ref().is_some_and(|c| c.handle == handle) {
        s.direct.incoming = None;
        s.direct.note = Text::key("azmeet-direct-caller-gone");
        changed = true;
    }
    if let Some(out) = s.direct.outgoing.take_if(|o| o.handle == Some(handle)) {
        // (who called too, and was accepted here, has not refused this one)
        if !out.crosses(out.who.id()) {
            s.direct.note = Text::key("azmeet-direct-no-answer");
        }
        changed = true;
    }
    // A newcomer who hung up before both sides said yes: nothing to ask any more, and not a second time.
    if let Some(gone) = s.direct.newcomers.iter_mut().find(|n| n.connection == Some(handle)) {
        gone.connection = None;
        gone.answer = Answer::TurnedDown;
        changed = true;
    }
    if let Some(pos) = s.direct.people.iter().position(|(h, _)| *h == handle) {
        let (_, person) = s.direct.people.remove(pos);
        println!("AZMEET_DIRECT_LEFT {}", person.name);
        changed = true;
    }
    changed
}

/// After a connection went: a direct call nobody else is in any more ends.
pub(crate) fn end_if_alone(s: &mut MeetState) -> bool {
    if !s.direct.in_call || !s.direct.people.is_empty() || !s.remotes.is_empty() {
        return false;
    }
    let _ = leave_meeting(s);
    s.notice = Text::key("azmeet-direct-ended");
    true
}

/// A direct-call message on connection `handle`. True when the window changes.
pub(crate) fn on_message(s: &mut MeetState, handle: u64, msg: DirectMsg) -> bool {
    match msg {
        DirectMsg::Hello { name, ticket } => on_hello(s, handle, &name, &ticket),
        DirectMsg::Accept { name, ticket } => on_accepted(s, handle, &name, &ticket),
        DirectMsg::Decline { busy } => on_declined(s, handle, busy),
        DirectMsg::Roster { peers } => on_roster(s, handle, peers),
        DirectMsg::Expect { peer } => on_expect(s, handle, peer),
        DirectMsg::Joins { name, ticket } => on_joins(s, handle, Introduction { name, ticket }),
    }
}

/// A direct-call message on connection `handle` that this AzMeet does not understand: it has another version, or does not read.
/// Nobody guesses what it says. The connection ends and the window says why, whoever it is: somebody who calls or is called, one
/// who is brought in, one who is in the call. True when the window changes.
pub(crate) fn on_not_understood(s: &mut MeetState, handle: u64) -> bool {
    let newcomer = s.direct.newcomers.iter().find(|n| n.connection == Some(handle)).map(|n| n.who.id().to_string());
    let knocked = s.direct.knocks.iter().any(|k| k.handle == handle);
    let calls = s.direct.incoming.as_ref().is_some_and(|call| call.handle == handle);
    let called = s.direct.outgoing.as_ref().is_some_and(|out| out.handle == Some(handle));
    let inside = s.direct.in_call_with(handle);
    if newcomer.is_none() && !knocked && !calls && !called && !inside {
        return false;
    }
    if let Some(id) = newcomer {
        turn_down(s, &id);
    }
    let in_call = s.direct.in_call;
    on_disconnected(s, handle);
    chat_link::on_disconnected(s, handle);
    disconnect(s, handle);
    if inside {
        forget_peer(s, handle);
        network_changed(s, false);
        end_if_alone(s);
    }
    let why = Text::key("azmeet-direct-other-version");
    if in_call {
        s.notice = why;
    } else {
        s.direct.note = why;
    }
    true
}

/// A caller said hello: the prompt, unless this side is busy.
fn on_hello(s: &mut MeetState, handle: u64, name: &str, ticket: &str) -> bool {
    // Whoever is in the call on this connection calls nobody: a yes would put them in it twice.
    if s.direct.in_call_with(handle) {
        return false;
    }
    let name = chatroom::clean_name(name);
    let id = match s.direct.knocks.iter().position(|k| k.handle == handle) {
        Some(pos) => s.direct.knocks.remove(pos).id,
        None => s
            .endpoint
            .as_ref()
            .map(|endpoint| endpoint.peer_endpoint_id(handle).as_str().to_string())
            .unwrap_or_default(),
    };
    // It is a call and no chat of a room.
    chat_link::on_disconnected(s, handle);
    // Their address is the one they say when it leads to them. Else it is their id: the connection proved that one.
    let who = s.endpoint.as_ref().and_then(|endpoint| {
        let known = Reachable::in_address(endpoint, &id)?;
        Some(Reachable::claimed(endpoint, &id, ticket).or(known))
    });
    let in_meeting = in_a_meeting(s);
    let taken = if in_meeting || s.direct.incoming.is_some() || s.direct.is_full() { None } else { who };
    let Some(who) = taken else {
        println!("AZMEET_DIRECT_BUSY {name}");
        send(s, handle, &DirectMsg::Decline { busy: true });
        // A meeting took it as a peer waiting for its announcement: it never comes.
        s.pending.retain(|p| p.handle != handle);
        disconnect(s, handle);
        return false;
    };
    let words = direct::safety_words(&own_id(s), who.id());
    println!("AZMEET_DIRECT_INCOMING {words} {name}");
    eprintln!("[azmeet] {}: {name} calls directly ({})", s.name, short_id(who.id()));
    s.direct.incoming = Some(Incoming { handle, who, name, words });
    true
}

/// The call this side made was taken.
fn on_accepted(s: &mut MeetState, handle: u64, name: &str, ticket: &str) -> bool {
    if s.direct.outgoing.as_ref().map(|o| o.handle) != Some(Some(handle)) {
        return false;
    }
    if in_a_meeting(s) {
        // The person entered it while this rang. The people of the meeting would go on hearing them in the call.
        return stop_ringing(s);
    }
    let Some(out) = s.direct.outgoing.take() else {
        return false;
    };
    let name = chatroom::clean_name(name);
    let words = out.words.clone();
    // Their address is the one they say when it leads to them, else the one that was dialed.
    let who = match s.endpoint.as_ref() {
        Some(endpoint) => Reachable::claimed(endpoint, out.who.id(), ticket).or(out.who.clone()),
        None => out.who.clone(),
    };
    let person = Person { who, name };
    remember_call(s, &person, true);
    let crossed = out.crosses(person.who.id()) && s.direct.people.iter().any(|(_, p)| p.who.is(person.who.id()));
    if crossed {
        // Two who called each other are in the call on both connections: both sides keep the same one.
        match direct::Stays::of(&own_id(s), person.who.id()) {
            direct::Stays::Mine => {}
            direct::Stays::Theirs => {
                disconnect(s, handle);
                return true;
            }
        }
    }
    start_call(s, handle, person, words)
}

/// The call this side made was declined.
fn on_declined(s: &mut MeetState, handle: u64, busy: bool) -> bool {
    if s.direct.outgoing.as_ref().map(|o| o.handle) != Some(Some(handle)) {
        return false;
    }
    s.direct.outgoing = None;
    s.direct.note = Text::key(if busy { "azmeet-direct-busy" } else { "azmeet-direct-declined" });
    println!("AZMEET_DIRECT_DECLINED {}", if busy { "busy" } else { "no" });
    disconnect(s, handle);
    true
}

/// From someone in the call: the others in it. The person here is asked about each, and this side
/// dials those who may come.
fn on_roster(s: &mut MeetState, handle: u64, peers: Vec<RosterPeer>) -> bool {
    let mut asks = false;
    // (more people are in no call: the rest is not even read)
    for peer in peers.into_iter().take(direct::MOST_PEOPLE) {
        asks |= bring(s, handle, &peer, Way::WeDial).is_some();
    }
    asks
}

/// From someone in the call: a newcomer who will dial this side.
fn on_expect(s: &mut MeetState, handle: u64, peer: RosterPeer) -> bool {
    let Some(who) = bring(s, handle, &peer, Way::TheyDial) else {
        return false;
    };
    // Their connection was faster than the word about them.
    if let Some(pos) = s.direct.knocks.iter().position(|k| who.is(&k.id)) {
        let knock = s.direct.knocks.remove(pos);
        // It is a call and no chat of a room.
        chat_link::on_disconnected(s, knock.handle);
        hold(s, knock.handle, &knock.id);
        if let Some((newcomer, said)) = s.direct.newcomer_mut(who.id()).zip(knock.joins_as) {
            newcomer.says(said.name, own_claim(s.endpoint.as_ref(), who.id(), &said.ticket));
        }
    }
    true
}

/// The person on connection `handle` wants `peer` in the call too. Whom the dialog has to ask about now; `None` for nobody new.
fn bring(s: &mut MeetState, handle: u64, peer: &RosterPeer, way: Way) -> Option<Reachable> {
    if !s.direct.in_call {
        return None;
    }
    let by = s.direct.people.iter().find(|(h, _)| *h == handle).map(|(_, person)| person.clone())?;
    let who = match Reachable::claimed(s.endpoint.as_ref()?, &peer.id, &peer.ticket) {
        Claim::Fits(who) => who,
        // Carl's id with Dora's address: a yes to Carl would dial Dora.
        Claim::NamesAnother | Claim::NamesNobody => {
            eprintln!("[azmeet] {}: connection {handle} brings in somebody with an address that is not theirs: nobody is asked", s.name);
            return None;
        }
    };
    if who.is(&own_id(s)) {
        return None;
    }
    match s.direct.brings(&by, who.clone(), chatroom::clean_name(&peer.name), way) {
        Named::Asked => Some(who),
        Named::Known | Named::TooMany | Named::NoAddress => None,
    }
}

/// Into the call with `person` on connection `handle` (`words`: their safety words): the call
/// screen, without a meetings service.
fn start_call(s: &mut MeetState, handle: u64, person: Person, words: String) -> bool {
    if !s.direct.in_call {
        closing::call_begins(s);
        s.direct.in_call = true;
        s.direct.open = false;
        kit::close_settings(&s.kit);
        if let Some(room) = s.room.as_mut() {
            room.enter_direct();
        }
        // The microphone starts as the settings say. The camera waits for its switch: a direct call has no waiting room to see
        // the picture in first.
        apply_join_defaults(s, "");
        if devices_allowed() && !setting_on("AZMEET_TEST_PATTERN") {
            s.cam_on = false;
        }
        s.link_status = String::from("in a direct call");
    }
    // They called too, and nobody answered that here: they are in the call now, so nothing asks any more.
    if let Some(asked) = s.direct.incoming.take_if(|call| person.who.is(call.who.id())) {
        // (it can have asked on the connection of this very call: `DirectState::accepted_here`)
        if asked.handle != handle {
            disconnect(s, asked.handle);
        }
    }
    // Somebody in the call brought them in too: the person here is not asked about them again.
    if let Some(pos) = s.direct.newcomers.iter().position(|n| person.who.is(n.who.id())) {
        if let Some(waiting) = s.direct.newcomers.remove(pos).connection {
            s.pending.retain(|p| p.handle != waiting);
            if waiting != handle {
                disconnect(s, waiting);
            }
        }
    }
    println!("AZMEET_DIRECT_CALL {words} {}", person.name);
    eprintln!("[azmeet] {}: in a direct call with {}", s.name, person.name);
    let id = person.who.id().to_string();
    s.direct.people.push((handle, person));
    mark_recents(s);
    say_words(s, &id);
    accept_peer(s, handle, id)
}

/// The line that says who came into the call, with the safety words between them and this side.
fn say_words(s: &mut MeetState, id: &str) {
    let Some(name) = name_in_call(s, id) else {
        return;
    };
    let words = code_blocks::words_text(&direct::safety_words(&own_id(s), id));
    s.notice = say(
        "azmeet-direct-in-call",
        &[("name", Arg::from(ui::person_name(&name).as_str())), ("words", Arg::from(words.as_str()))],
    );
}

/// Every room tick: a connection that said no hello in time goes, and so does a call nobody
/// took. True when the window changes.
pub(crate) fn tick(s: &mut MeetState) -> bool {
    let now = now_ms(s);
    if accepts_peers(s) {
        // In a meeting or a call since: the question about the relay of a call from before does not come back after it.
        s.direct.held = None;
    }
    if in_a_meeting(s) && stop_ringing(s) {
        return true;
    }
    let stale: Vec<u64> = s
        .direct
        .knocks
        .iter()
        .filter(|k| now.saturating_sub(k.since_ms) >= direct::HELLO_MS)
        .map(|k| k.handle)
        .collect();
    for handle in stale {
        s.direct.knocks.retain(|k| k.handle != handle);
        // The service said meanwhile that it is a member: it carries the chat of its room.
        if s.chat_conns.iter().any(|c| c.handle == handle) {
            continue;
        }
        s.chat_pending.retain(|(h, _)| *h != handle);
        disconnect(s, handle);
    }
    let rang_out = s
        .direct
        .outgoing
        .as_ref()
        .is_some_and(|o| now.saturating_sub(o.since_ms) >= direct::RING_MS);
    if rang_out {
        if let Some(handle) = s.direct.outgoing.take().and_then(|o| o.handle) {
            disconnect(s, handle);
        }
        s.direct.note = Text::key("azmeet-direct-no-answer");
        return true;
    }
    false
}

// ==== What the window shows ====

/// What stands behind the name `name` of the person with endpoint id `id` in a direct call. Everybody chooses their own, so two
/// people can have the same one, or this side's: then it is the beginning of their id. So it is for a name that looks
/// as if it had one already ([`direct::needs_id`]): an id at the end of a name is always the real one.
fn mark_of(s: &MeetState, id: &str, name: &str) -> Mark {
    let shown = ui::person_name(name);
    let marked = direct::needs_id(&shown)
        || direct::same_name(&shown, &ui::person_name(&s.name))
        || s.direct.names_beside(id).any(|other| direct::same_name(&shown, &ui::person_name(other)));
    if marked {
        Mark::Id(id.to_string())
    } else {
        Mark::Nothing
    }
}

/// The name `name` of the person with endpoint id `id`, as the window shows it in a direct call ([`mark_of`]).
fn told_apart(s: &MeetState, id: &str, name: &str) -> String {
    match mark_of(s, id, name) {
        // (the word for somebody without a name gets into the window's language where it shows)
        Mark::Nothing => name.to_string(),
        mark @ Mark::Id(_) => mark.behind(&ui::person_name(name)),
    }
}

/// The name of the person with endpoint id `id` in the call, or of one who is brought into it, told apart from the others.
pub(crate) fn name_in_call(s: &MeetState, id: &str) -> Option<String> {
    s.direct.name_of(id).map(|name| told_apart(s, id, name))
}

/// The safety words between this side and the person with endpoint id `id` in the call, in blocks. Each two people in a call have
/// their own.
pub(crate) fn words_with(s: &MeetState, id: &str) -> Option<String> {
    s.direct
        .people
        .iter()
        .any(|(_, person)| person.who.is(id))
        .then(|| code_blocks::words_text(&direct::safety_words(&own_id(s), id)))
}

/// The names of the newcomers whom this side let in and who did not say yes themselves yet: they are connected, nothing more.
pub(crate) fn awaited(s: &MeetState) -> Vec<String> {
    s.direct
        .newcomers
        .iter()
        .filter(|n| n.answer == Answer::LetIn && n.connection.is_some())
        .map(|n| told_apart(s, n.who.id(), n.name.name()))
        .collect()
}

/// The direct-call screen's facts.
pub(crate) fn view(s: &MeetState) -> ui::DirectView {
    let status = match (&s.direct.outgoing, s.direct.note.is_empty()) {
        (Some(out), _) if out.handle.is_some() => ringing_text(out),
        (Some(_), _) => t("azmeet-direct-dialing"),
        (None, false) => t_text(&s.direct.note),
        (None, true) => String::new(),
    };
    let recents = s
        .direct
        .recents
        .iter()
        .map(|r| ui::RecentRow {
            name: r.mark.behind(&ui::person_name(&r.name)),
            address: r.address.clone(),
            when: times::at_text(r.at, local_offset_at(u64::try_from(r.at).unwrap_or(0))),
            outgoing: r.outgoing,
        })
        .collect();
    ui::DirectView {
        address: own_address(s),
        form_fixed: form_fixed(s),
        copied: s.direct.copied,
        call_text: s.direct.call_text.clone(),
        calling: s.direct.outgoing.is_some(),
        status,
        recents,
        recordings: s.shelf.of_direct_calls(),
        notes: write_notes::view(s, store::DIRECT_CALLS_ROOM),
    }
}

/// What the screen says while a call rings: the safety words.
fn ringing_text(out: &Outgoing) -> String {
    let words = code_blocks::words_text(&out.words);
    t_args("azmeet-direct-ringing", &[("words", Arg::from(words.as_str()))])
}

/// The call that waits for a word about its relay; none while this side is in a meeting or a call.
fn held(s: &MeetState) -> Option<&Held> {
    s.direct.held.as_ref().filter(|_| !accepts_peers(s))
}

/// The question about `relay`, which is not known here and in the address of the person with endpoint id `id`. `name`: as the window
/// shows them; `None` for an address that nobody was called at before.
fn relay_question(id: &str, name: Option<String>, relay: &UnknownRelay) -> ui::IncomingView {
    let host = relay.host();
    ui::IncomingView {
        comes: if name.is_some() { ui::Comes::UsesRelay(host) } else { ui::Comes::AddressUsesRelay(host) },
        name: name.unwrap_or_default(),
        words: String::new(),
        question: Question::Relay { id: id.to_string(), relay: relay.clone() },
    }
}

/// The prompt: a call coming in, else the next person whom somebody in the call brings in, else a relay that is not known here.
pub(crate) fn incoming_view(s: &MeetState) -> Option<ui::IncomingView> {
    if let Some(call) = s.direct.incoming.as_ref() {
        return Some(ui::IncomingView {
            name: ui::person_name(&told_apart(s, call.who.id(), &call.name)),
            words: code_blocks::words_text(&call.words),
            comes: ui::Comes::Calls,
            question: Question::Call(call.handle),
        });
    }
    if let Some(newcomer) = s.direct.asks_about() {
        return Some(ui::IncomingView {
            name: ui::person_name(&told_apart(s, newcomer.who.id(), newcomer.name.name())),
            words: code_blocks::words_text(&direct::safety_words(&own_id(s), newcomer.who.id())),
            comes: ui::Comes::BroughtBy(ui::person_name(&told_apart(s, newcomer.by.who.id(), &newcomer.by.name))),
            question: Question::Newcomer { id: newcomer.who.id().to_string(), name: newcomer.name.name().to_string() },
        });
    }
    if let Some((newcomer, relay)) = s.direct.asks_about_relay() {
        let id = newcomer.who.id();
        return Some(relay_question(id, Some(ui::person_name(&told_apart(s, id, newcomer.name.name()))), relay));
    }
    held(s).map(|call| {
        let recent = s.direct.recents.iter().find(|recent| recent.address == call.who.address());
        relay_question(call.who.id(), recent.map(|recent| recent.mark.behind(&ui::person_name(&recent.name))), &call.relay)
    })
}

/// What a button of the prompt carries: the app and the question it stands under.
struct AnswerTo {
    app: RefAny,
    question: Question,
}

/// The data of the prompt's buttons and of its close box.
pub(crate) fn answer_data(app: &RefAny, question: &Question) -> RefAny {
    RefAny::new(AnswerTo { app: app.clone(), question: question.clone() })
}

/// The app and the question a click on the prompt answers.
fn answered(mut data: RefAny) -> Option<(RefAny, Question)> {
    let answer = data.downcast_ref::<AnswerTo>()?;
    Some((answer.app.clone(), answer.question.clone()))
}

// ==== The buttons ====

/// Settings > Meetings' "Direct call...": the direct-call screen.
pub(crate) extern "C" fn on_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    kit::close_settings(&s.kit);
    s.direct.open = true;
    s.direct.copied = false;
    // This computer's address is shown here, and a caller by id finds it on the local network: the endpoint is bound now, with that.
    ensure_endpoint(s, true);
    Update::RefreshDom
}

/// The direct-call screen's Back: the start screen.
pub(crate) extern "C" fn on_back(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    guard.direct.open = false;
    Update::RefreshDom
}

/// Why the form of the address cannot be changed now (a key of the texts); `None` when it can.
fn form_fixed(s: &MeetState) -> Option<&'static str> {
    if s.direct.form == AddressForm::WithAddresses && without_relay(s) {
        Some("azmeet-direct-needs-relay")
    } else if endpoint_in_use(s) || s.direct.incoming.is_some() {
        Some("azmeet-direct-form-in-use")
    } else {
        None
    }
}

/// The form of the address is chosen, and with it how this computer is connected to everybody (`through_relays_only`): the endpoint is
/// made anew. That gives it another id and ends its connections, so nothing changes while it has one ([`form_fixed`]). The choice
/// stands also when no endpoint can be bound for it: there is none then, and not the one from before with its IP addresses.
pub(crate) fn choose_form(s: &mut MeetState, form: AddressForm) {
    if form == s.direct.form || form_fixed(s).is_some() {
        return;
    }
    s.direct.form = form;
    s.direct.copied = false;
    remember(s, |prefs| prefs.relays_only = form == AddressForm::WithoutAddresses);
    s.endpoint = None;
    s.direct.knocks.clear();
    s.direct.held = None;
    if let Some(room) = s.room.as_mut() {
        // (this ticket names the endpoint that is gone)
        room.ticket.clear();
    }
    ensure_endpoint(s, true);
}

/// "With direct addresses" / "Without IP addresses".
pub(crate) extern "C" fn on_form(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let form = if state.selected_index == 1 { AddressForm::WithoutAddresses } else { AddressForm::WithAddresses };
    choose_form(&mut guard, form);
    save_prefs(&mut guard, &mut info);
    Update::RefreshDom
}

/// "Copy": this computer's address to the clipboard.
pub(crate) extern "C" fn on_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let address = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let address = own_address(&guard).text;
        // (there is none yet while the relay is not reached)
        if address.is_empty() {
            return Update::DoNothing;
        }
        guard.direct.copied = false;
        guard.copying.asked(crate::share::CopiedText::Address);
        address
    };
    copy_text(&mut info, &address);
    Update::RefreshDom
}

/// The Call field as typed.
pub(crate) extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        guard.direct.call_text = state.get_text().as_str().to_string();
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// "Call": dials the address typed.
pub(crate) extern "C" fn on_call(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    dial(&mut guard)
}

/// A recent call's "Call": its address in the field, dialed.
pub(crate) extern "C" fn on_recent(data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, address)) = row_click(data) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    guard.direct.call_text = address;
    dial(&mut guard)
}

/// Dials the Call field's address.
fn dial(s: &mut MeetState) -> Update {
    if s.direct.outgoing.is_some() || s.direct.in_call {
        return Update::DoNothing;
    }
    let address = s.direct.call_text.trim().to_string();
    if address.is_empty() {
        s.direct.note = Text::key("azmeet-direct-no-address");
        return Update::RefreshDom;
    }
    if address == own_ticket(s) || address.eq_ignore_ascii_case(&own_id(s)) {
        s.direct.note = Text::key("azmeet-direct-yourself");
        return Update::RefreshDom;
    }
    // A bare id is found on the local network: the endpoint looks there when nothing else is connected.
    ensure_endpoint(s, true);
    let Some(endpoint) = s.endpoint.as_ref() else {
        s.direct.note = Text::key("azmeet-direct-no-network");
        return Update::RefreshDom;
    };
    let who = Reachable::in_address(endpoint, &address);
    if who.as_ref().is_some_and(|who| who.is(&own_id(s))) {
        s.direct.note = Text::key("azmeet-direct-yourself");
        return Update::RefreshDom;
    }
    // A bare id is found on the local network, where an endpoint without IP addresses is not.
    if through_relays_only(s) && who.as_ref().is_some_and(|who| who.is(who.address())) {
        s.direct.note = Text::key("azmeet-direct-address-needs-relay");
        return Update::RefreshDom;
    }
    match who {
        Some(who) => call(s, who, &Leave::KnownOnly),
        None => s.direct.note = Text::key("azmeet-direct-cannot-dial"),
    }
    Update::RefreshDom
}

/// Calls `who` through relays that are known here or named in `leave`. For another one the dialog asks first.
fn call(s: &mut MeetState, who: Reachable, leave: &Leave) {
    s.direct.note = Text::default();
    s.direct.held = None;
    match relays::dial(s, who.address(), leave) {
        Dial::Started => {
            println!("AZMEET_DIRECT_DIALING");
            s.direct.outgoing = Some(Outgoing {
                who,
                handle: None,
                words: String::new(),
                since_ms: now_ms(s),
                accepted_meanwhile: Vec::new(),
            });
        }
        Dial::Unknown(relay) => {
            println!("AZMEET_DIRECT_RELAY_ASKS {}", relay.host());
            s.direct.held = Some(Held { who, relay });
        }
        Dial::Impossible => s.direct.note = Text::key("azmeet-direct-cannot-dial"),
    }
}

/// Whom the question about `relay` in the address of `id` is about, if it still stands.
enum AsksAbout {
    /// A person whom this side let into the call.
    Newcomer(Reachable),
    /// A call that this side makes.
    Call(Reachable),
    /// Nobody any more: they connected themselves meanwhile, or the call is over.
    Nobody,
}

fn asks_about_relay(s: &MeetState, id: &str, relay: &UnknownRelay) -> AsksAbout {
    if let Some((newcomer, asked)) = s.direct.asks_about_relay() {
        if newcomer.who.is(id) && asked == relay {
            return AsksAbout::Newcomer(newcomer.who.clone());
        }
    }
    match held(s) {
        Some(call) if call.who.is(id) && call.relay == *relay => AsksAbout::Call(call.who.clone()),
        Some(_) | None => AsksAbout::Nobody,
    }
}

/// "Connect once": this side dials whom the question is about, through `relay` too. The next time the dialog asks again.
fn connect_once(s: &mut MeetState, id: &str, relay: &UnknownRelay) {
    let leave = Leave::Once(relay.clone());
    match asks_about_relay(s, id, relay) {
        AsksAbout::Newcomer(who) => {
            if let Some(newcomer) = s.direct.newcomer_mut(id) {
                newcomer.relay = RelayWord::NoQuestion;
            }
            dial_newcomer(s, &who, &leave);
        }
        AsksAbout::Call(who) => call(s, who, &leave),
        AsksAbout::Nobody => {}
    }
}

/// "Cancel" under that question: nobody is dialed.
fn stay_away(s: &mut MeetState, id: &str, relay: &UnknownRelay) {
    match asks_about_relay(s, id, relay) {
        AsksAbout::Newcomer(_) => turn_down(s, id),
        AsksAbout::Call(_) => {
            s.direct.held = None;
            s.direct.note = Text::key("azmeet-direct-cancelled");
        }
        AsksAbout::Nobody => {}
    }
}

/// The call that this side makes rings no more. False when there was none.
fn stop_ringing(s: &mut MeetState) -> bool {
    let Some(out) = s.direct.outgoing.take() else {
        return false;
    };
    if let Some(handle) = out.handle {
        disconnect(s, handle);
    }
    s.direct.note = Text::key("azmeet-direct-cancelled");
    true
}

/// "Cancel" while it rings.
pub(crate) extern "C" fn on_cancel(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if stop_ringing(&mut guard) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The prompt's "Accept", "Let in" or "Connect once".
pub(crate) extern "C" fn on_accept(data: RefAny, info: CallbackInfo) -> Update {
    let Some((mut app, question)) = answered(data) else {
        return Update::DoNothing;
    };
    match question {
        Question::Call(handle) => take_call(app, info, handle),
        Question::Newcomer { id, name } => {
            let Some(mut guard) = app.downcast_mut::<MeetState>() else {
                return Update::DoNothing;
            };
            admit(&mut guard, &id, &name);
            Update::RefreshDom
        }
        Question::Relay { id, relay } => {
            let Some(mut guard) = app.downcast_mut::<MeetState>() else {
                return Update::DoNothing;
            };
            connect_once(&mut guard, &id, &relay);
            Update::RefreshDom
        }
    }
}

/// Into the call with the caller on connection `handle`. Someone else in it already: the newcomer
/// gets the roster, the others expect the newcomer.
fn take_call(mut data: RefAny, mut info: CallbackInfo, handle: u64) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(call) = s.direct.incoming.take_if(|call| call.handle == handle) else {
        return Update::DoNothing;
    };
    s.direct.accepted_here(call.handle, call.who.id());
    // A meeting entered while it rang is left first: this side is in one call.
    let left = if in_a_meeting(s) { leave_meeting(s) } else { None };
    send(
        s,
        call.handle,
        &DirectMsg::Accept {
            name: s.name.clone(),
            ticket: own_ticket(s),
        },
    );
    let newcomer = Person { who: call.who, name: call.name };
    let others: Vec<RosterPeer> = s.direct.people.iter().map(|(_, p)| p.into()).collect();
    if !others.is_empty() {
        send(s, call.handle, &DirectMsg::Roster { peers: others });
        let handles: Vec<u64> = s.direct.people.iter().map(|(h, _)| *h).collect();
        for handle in handles {
            send(s, handle, &DirectMsg::Expect { peer: (&newcomer).into() });
        }
    }
    remember_call(s, &newcomer, false);
    start_call(s, call.handle, newcomer, call.words);
    save_prefs(s, &mut info);
    drop(guard);
    if let Some(job) = left {
        spawn_http(&mut info, data.clone(), job);
    }
    Update::RefreshDom
}

/// The prompt's "Decline" or "Cancel", and its close box.
pub(crate) extern "C" fn on_decline(data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, question)) = answered(data) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match question {
        Question::Call(handle) => {
            let Some(call) = s.direct.incoming.take_if(|call| call.handle == handle) else {
                return Update::DoNothing;
            };
            send(s, call.handle, &DirectMsg::Decline { busy: false });
            disconnect(s, call.handle);
            println!("AZMEET_DIRECT_DECLINED_HERE {}", call.name);
        }
        Question::Newcomer { id, name: _ } => turn_down(s, &id),
        Question::Relay { id, relay } => stay_away(s, &id, &relay),
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "direct_call_test.rs"]
mod direct_call_test;

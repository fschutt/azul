//! Several devices of one group with a stepped clock: their real [`Duty`] and [`Watch`], a service in memory, and connections that can
//! end. What is counted are the requests of all of them together.

use super::*;
use crate::watch::{Ask, Node, Request, Seen, Watch};
use serde_json::{json, Value};

const TICK: u64 = 1_000;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const START: u64 = 1_800_000_000_000;

#[derive(Default)]
struct Shelf {
    rev: u64,
    messages: Vec<String>,
    /// Who is in the call.
    list: BTreeSet<String>,
}

fn joined(list: &BTreeSet<String>) -> String {
    list.iter().cloned().collect::<Vec<_>>().join(" ")
}

#[derive(Default)]
struct Service {
    rooms: Vec<Shelf>,
    /// Device, request, when it is looked at next, when it ends, when it was sent.
    held: Vec<(usize, u64, Value, u64, u64)>,
}

struct Device {
    id: String,
    duty: Duty,
    watch: Watch,
    on: bool,
    /// Its connection to the service is down.
    cut: bool,
    /// An app from before the rule: no word.
    old: bool,
    /// It says that it asks, and keeps what it hears to itself.
    silent: bool,
    seen: Vec<(u64, usize)>,
    /// Who it knows to be in the call of each room.
    list: Vec<String>,
    front: bool,
    have: BTreeSet<String>,
    sent: u32,
}

struct Group {
    now: u64,
    service: Service,
    devices: Vec<Device>,
    /// The half of the room a device is in: only devices of the same half are connected.
    half: Vec<u8>,
    /// Members that are not among the devices: they are away.
    away: Vec<String>,
    in_call: bool,
    connects: bool,
    /// The most requests that were held at the same time.
    most_held: usize,
}

impl Group {
    fn new(devices: usize, rooms: usize) -> Group {
        let device = |i: usize| Device {
            id: format!("d{i:02}"),
            duty: Duty::default(),
            watch: Watch::default(),
            on: true,
            cut: false,
            old: false,
            silent: false,
            seen: vec![(0, 0); rooms],
            list: vec![String::new(); rooms],
            front: true,
            have: BTreeSet::new(),
            sent: 0,
        };
        let shelf = || Shelf { rev: 1, ..Shelf::default() };
        Group {
            now: START,
            service: Service { rooms: (0..rooms).map(|_| shelf()).collect(), held: Vec::new() },
            devices: (0..devices).map(device).collect(),
            half: vec![0; devices],
            away: Vec::new(),
            in_call: false,
            connects: true,
            most_held: 0,
        }
    }

    fn linked(&self, i: usize) -> BTreeSet<String> {
        if !self.connects {
            return BTreeSet::new();
        }
        (0..self.devices.len()).filter(|j| *j != i && self.devices[*j].on && self.half[*j] == self.half[i]).map(|j| self.devices[j].id.clone()).collect()
    }

    fn total(&self) -> u32 {
        self.devices.iter().map(|d| d.sent).sum()
    }

    fn sent(&self) -> Vec<u32> {
        self.devices.iter().map(|d| d.sent).collect()
    }

    fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.now += TICK;
            self.answers();
            for i in 0..self.devices.len() {
                if self.devices[i].on {
                    self.step(i);
                }
            }
        }
    }

    fn step(&mut self, i: usize) {
        let now = self.now;
        let linked = self.linked(i);
        let members: Vec<String> = self.devices.iter().map(|d| d.id.clone()).chain(self.away.iter().cloned()).collect();
        let (in_call, connects) = (self.in_call, self.connects);
        let mut out = Vec::new();
        let d = &mut self.devices[i];
        let others: Vec<&str> = members.iter().map(String::as_str).filter(|m| *m != d.id).collect();
        let recent = BTreeSet::new();
        let facts = Facts { member: true, reads_again: false, in_call, connects, others: &others, linked: &linked, recent: &recent };
        let answers = d.watch.covers(now) && !d.watch.failing();
        let mut asks = Vec::new();
        for (r, (rev, after)) in d.seen.iter().enumerate() {
            let room = format!("r{r}");
            let have = &d.have;
            let plan = d.duty.plan(&Me { device: &d.id, host: "meet.test", answers, front: d.front }, &room, &facts, |id| have.contains(id), now);
            if plan.ask {
                d.watch.ask_now();
            }
            let seen = Seen { after: *after as u64, keys_after: 0, members_rev: Some(*rev) };
            asks.push(Ask { room: room.clone(), seen, stored: 0, announce: true, chat_only: !in_call, alias: String::new(), need: plan.need });
            if !d.old {
                let mut word = d.duty.word(&room, now).unwrap();
                if d.silent {
                    (word.covers, word.age, word.read, word.rev, word.news) = (4, 0, 0, 1, Vec::new());
                }
                for to in d.duty.listeners(&word, &linked, now) {
                    out.push((to, word.clone()));
                }
            }
        }
        let node = Node { id: d.id.clone(), ticket: "t".to_string(), host: "meet.test".to_string() };
        if let Some(r) = d.watch.next(now, d.front, Some(&d.id), Some(&node), &asks, |_| "sig".to_string()) {
            d.sent += 1;
            self.take(i, &r);
        }
        let from = self.devices[i].id.clone();
        for (to, word) in out {
            let to = self.devices.iter_mut().find(|d| d.id == to).unwrap();
            let back = decode(&encode(&[word])).unwrap();
            to.duty.heard(&from, back[0].clone(), now);
        }
    }

    fn take(&mut self, i: usize, r: &Request) {
        let body: Value = serde_json::from_slice(&r.body).unwrap();
        let end = self.now + body["wait"].as_u64().unwrap() * 1000;
        self.service.held.push((i, r.id, body, self.now, end));
    }

    fn answers(&mut self) {
        let now = self.now;
        self.most_held = self.most_held.max(self.service.held.len());
        for (i, id, body, look_at, end) in std::mem::take(&mut self.service.held) {
            if !self.devices[i].on || self.devices[i].cut {
                if self.devices[i].on {
                    self.devices[i].watch.on_answer(id, None, "", now);
                }
                continue;
            }
            let mut rooms = Vec::new();
            for r in body["rooms"].as_array().unwrap() {
                let room: usize = r["room"].as_str().unwrap()[1..].parse().unwrap();
                let shelf = &self.service.rooms[room];
                let known = (r["members_rev"].as_u64().unwrap(), r["after"].as_u64().unwrap() as usize);
                if known != (shelf.rev, shelf.messages.len()) || r["peers"].as_str().unwrap_or_default() != joined(&shelf.list) {
                    rooms.push(json!({ "room": r["room"], "status": 200, "sync": {}, "peers": [], "peers_tag": joined(&shelf.list) }));
                }
            }
            if rooms.is_empty() && now < end {
                self.service.held.push((i, id, body, look_at.max(now) + 2_000, end));
                continue;
            }
            let text = json!({ "now": now, "rooms": rooms, "refused": {}, "more": false }).to_string();
            let d = &mut self.devices[i];
            let answer = d.watch.on_answer(id, Some(200), &text, now);
            for room in &answer.rooms {
                let r: usize = room[1..].parse().unwrap();
                let shelf = &self.service.rooms[r];
                let brought = shelf.messages[d.seen[r].1..].to_vec();
                if brought.iter().any(|m| !d.have.contains(m)) {
                    d.watch.heard(now);
                }
                d.have.extend(brought.iter().cloned());
                d.seen[r] = (shelf.rev, shelf.messages.len());
                d.list[r] = joined(&shelf.list);
                d.duty.answered(room, &Read { sent_at: answer.sent_at, whole: !answer.more, rev: Some(shelf.rev), here: &d.list[r] }, now);
                d.duty.brought(room, &brought, now);
            }
        }
    }

    /// How long until every device that is on (but `except`) knows the newest count of changes of room 0 (ms).
    fn until_all_know(&mut self, except: Option<usize>, most: u64) -> u64 {
        let (start, rev) = (self.now, self.service.rooms[0].rev);
        while self.devices.iter().enumerate().any(|(i, d)| d.on && Some(i) != except && d.seen[0].0 != rev) {
            assert!(self.now - start <= most, "not after {} s: {:?}", most / 1000, self.devices.iter().map(|d| d.seen[0].0).collect::<Vec<_>>());
            self.run(TICK);
        }
        self.now - start
    }
}

impl Group {
    /// How long until every device that is on knows who is in the call of room 0 (ms).
    fn until_all_see(&mut self, most: u64) -> u64 {
        let (start, list) = (self.now, joined(&self.service.rooms[0].list));
        while self.devices.iter().any(|d| d.on && d.list[0] != list) {
            assert!(self.now - start <= most, "not after {} s: {:?}", most / 1000, self.devices.iter().map(|d| d.list[0].clone()).collect::<Vec<_>>());
            self.run(TICK);
        }
        self.now - start
    }

    fn struck(&self) -> usize {
        self.devices.iter().map(|d| d.duty.strikes.len()).sum()
    }
}

/// The devices whose requests grew between two counts.
fn who(before: &[u32], after: &[u32]) -> Vec<usize> {
    before.iter().zip(after).enumerate().filter(|(_, (a, b))| b > a).map(|(i, _)| i).collect()
}

#[test]
fn of_connected_devices_the_first_asks_and_the_next_one_when_it_goes() {
    let mut g = Group::new(4, 2);
    g.in_call = true;
    g.run(5 * MINUTE);
    let before = g.sent();
    g.run(9 * MINUTE);
    let asked = g.sent();
    assert!(asked[0] - before[0] >= 2, "{before:?} {asked:?}");
    assert!((1..4).all(|i| asked[i] - before[i] <= 1), "the others at most look once: {before:?} {asked:?}");
    // It dies without a word: the connections still look alive for a while.
    g.devices[0].on = false;
    g.service.rooms[0].rev += 1;
    let took = g.until_all_know(None, MINUTE);
    assert!(took <= 10_000, "its connections ended: {took} ms");
    let before = g.sent();
    g.run(9 * MINUTE);
    assert!(g.sent()[1] - before[1] >= 2, "{before:?} {:?}", g.sent());
}

#[test]
fn a_device_that_only_falls_silent_is_replaced_within_a_minute() {
    let mut g = Group::new(3, 1);
    g.in_call = true;
    g.run(5 * MINUTE);
    // Asleep: its connections look alive, it says nothing and asks nothing.
    g.devices[0].old = true;
    g.devices[0].cut = true;
    g.service.rooms[0].rev += 1;
    g.until_all_know(Some(0), MINUTE);
}

#[test]
fn two_halves_that_do_not_see_each_other_both_ask() {
    let mut g = Group::new(4, 1);
    g.in_call = true;
    g.half = vec![0, 0, 1, 1];
    g.run(5 * MINUTE);
    let before = g.sent();
    g.run(9 * MINUTE);
    let after = g.sent();
    assert!(after[0] - before[0] >= 2 && after[2] - before[2] >= 2, "{before:?} {after:?}");
    g.service.rooms[0].rev += 1;
    assert!(g.until_all_know(None, MINUTE) <= 5_000);
}

#[test]
fn a_device_that_cannot_reach_the_service_does_not_ask_for_the_others() {
    let mut g = Group::new(3, 1);
    g.in_call = true;
    g.devices[0].cut = true;
    g.run(5 * MINUTE);
    let before = g.sent();
    g.run(9 * MINUTE);
    assert!(g.sent()[1] - before[1] >= 2, "{before:?} {:?}", g.sent());
    g.service.rooms[0].rev += 1;
    assert!(g.until_all_know(Some(0), MINUTE) <= 5_000);
}

#[test]
fn an_older_app_asks_by_itself_and_nobody_relies_on_it() {
    let mut g = Group::new(3, 1);
    g.in_call = true;
    g.devices[0].old = true;
    g.run(5 * MINUTE);
    let before = g.sent();
    g.run(9 * MINUTE);
    assert!(who(&before, &g.sent()).contains(&1), "{before:?} {:?}", g.sent());
    g.service.rooms[0].rev += 1;
    assert!(g.until_all_know(None, MINUTE) <= 5_000);
}

#[test]
fn a_device_on_battery_asks_last() {
    let mut g = Group::new(3, 1);
    g.in_call = true;
    g.devices[0].duty.set_saves(true);
    g.run(5 * MINUTE);
    let before = g.sent();
    g.run(9 * MINUTE);
    let after = g.sent();
    assert!(after[1] - before[1] >= 2 && after[0] - before[0] <= 1, "{before:?} {after:?}");
}

#[test]
fn what_the_one_that_asks_hears_all_hear_within_seconds() {
    let mut g = Group::new(10, 1);
    g.in_call = true;
    g.run(7 * MINUTE);
    g.service.rooms[0].rev += 1;
    let took = g.until_all_know(None, MINUTE);
    assert!(took <= 5_000, "a guest knocks: {took} ms");
    let before = g.total();
    g.service.rooms[0].messages.push("m1".to_string());
    g.run(6_000);
    assert!(g.devices.iter().all(|d| d.have.contains("m1")));
    assert!(g.total() - before <= 21, "{} requests for it", g.total() - before);
    // One that every device had over its connections already sends nobody but the one that asks.
    let before = g.total();
    g.devices.iter_mut().for_each(|d| d.have.extend(["m2".to_string()]));
    g.service.rooms[0].messages.push("m2".to_string());
    g.run(6_000);
    assert!(g.total() - before <= 3, "{} requests for it", g.total() - before);
}

#[test]
fn a_member_who_claims_to_ask_and_is_silent_is_found_out() {
    let mut g = Group::new(10, 1);
    g.in_call = true;
    g.devices[0].silent = true;
    g.run(7 * MINUTE);
    g.service.rooms[0].rev += 1;
    let took = g.until_all_know(Some(0), CALL_LOOK_MS + MINUTE);
    println!("DUTY a silent member of ten holds a knock back for {} s", took / 1000);
    // Caught: somebody else asks from now on.
    g.run(2 * MINUTE);
    g.service.rooms[0].rev += 1;
    let took = g.until_all_know(Some(0), 2 * MINUTE);
    assert!(took <= 10_000, "{took} ms");
}

/// Somebody leaves the room and leaves his app open. The others dial him, and his app takes each connection for some seconds.
#[test]
fn who_leaves_the_room_is_missed_though_his_app_still_takes_connections() {
    let mut g = Group::new(3, 1);
    g.run(5 * MINUTE);
    g.half[2] = 1;
    g.service.rooms[0].rev += 1;
    let start = g.now;
    let mut took = None;
    for i in 0..60 {
        g.half[2] = u8::from(i % 16 < 6);
        g.run(TICK);
        if took.is_none() && g.devices[..2].iter().all(|d| d.seen[0].0 == 2) {
            took = Some(g.now - start);
        }
    }
    assert!(took.is_some_and(|ms| ms <= 6_000), "{took:?}");
    assert!(g.sent()[..2].iter().sum::<u32>() <= 24, "{:?}", g.sent());
}

/// The same when the first look came too early to see it: the short connections do not count as his being there.
#[test]
fn a_connection_that_comes_and_goes_does_not_keep_the_room_quiet() {
    let none = BTreeSet::new();
    let ben = BTreeSet::from(["ben".to_string()]);
    let facts = Facts { member: true, reads_again: false, in_call: false, connects: true, others: &["ben"], linked: &none, recent: &none };
    let mut room = Room::default();
    let mut asked = None;
    for s in 0..60 {
        let linked = if s % 16 < 6 { &none } else { &ben };
        if room.need(&Facts { linked, ..facts }, START + s * 1_000) != Need::None && asked.is_none() {
            asked = Some(s);
        }
    }
    assert!(asked.is_some_and(|s| s <= 32), "{asked:?}");
}

#[test]
fn hints_that_lead_to_nothing_are_no_longer_followed() {
    let mut g = Group::new(2, 1);
    g.run(MINUTE);
    let before = g.devices[1].sent;
    for i in 0..600 {
        let word = Word { room: "r0".to_string(), host: "meet.test".to_string(), rev: 100 + i, news: vec![format!("lie{i}")], read: 0, ..Word::default() };
        let now = g.now;
        g.devices[1].duty.heard("d00", word, now);
        g.run(TICK);
    }
    let more = g.devices[1].sent - before;
    assert!(more <= 12, "ten minutes of lies: {more} requests");
}

/// The one that asks has a held request on its way, and a member tells it something false every second.
#[test]
fn false_hints_do_not_pile_up_held_requests() {
    let mut g = Group::new(2, 1);
    g.in_call = true;
    g.run(MINUTE);
    for i in 0..600 {
        let word = Word { room: "r0".to_string(), host: "meet.test".to_string(), rev: 100 + i, ..Word::default() };
        let now = g.now;
        g.devices[0].duty.heard("d01", word, now);
        g.run(TICK);
    }
    assert!(g.most_held <= 4, "{} at the same time", g.most_held);
}

/// The same people are in the call as before: the same list, and all hear of it again.
#[test]
fn who_leaves_a_call_and_comes_back_is_seen_by_all_each_time() {
    let mut g = Group::new(4, 1);
    g.in_call = true;
    let all = BTreeSet::from(["a", "b", "c"].map(String::from));
    g.service.rooms[0].list = all.clone();
    g.run(5 * MINUTE);
    for round in 0..4 {
        for list in [BTreeSet::from(["a", "b"].map(String::from)), all.clone()] {
            g.service.rooms[0].list = list;
            let took = g.until_all_see(MINUTE);
            assert!(took <= 25_000, "round {round}: {took} ms");
            g.run(MINUTE);
        }
    }
    assert_eq!(g.struck(), 0, "nobody was wrong");
}

/// A changed app names the next counts before they are true. The true hint of the others is followed all the same.
#[test]
fn a_lie_told_in_advance_does_not_switch_off_the_truth() {
    let mut g = Group::new(4, 1);
    g.in_call = true;
    g.run(5 * MINUTE);
    for rev in [2, 3] {
        let now = g.now;
        for i in 1..3 {
            let word = Word { room: "r0".to_string(), host: "meet.test".to_string(), rev, ..Word::default() };
            g.devices[i].duty.heard("d03", word, now);
        }
        g.run(5_000);
    }
    g.service.rooms[0].rev = 2;
    assert!(g.until_all_know(None, MINUTE) <= 6_000);
}

#[test]
fn a_device_with_its_window_in_front_does_not_rely_on_one_behind() {
    let mut g = Group::new(3, 1);
    g.away = vec!["z".to_string()];
    g.devices.iter_mut().for_each(|d| d.front = false);
    g.run(HOUR);
    let before = g.sent();
    g.run(2 * HOUR);
    let behind = g.sent();
    assert!(behind[1] - before[1] <= 3 && behind[2] - before[2] <= 3, "{before:?} {behind:?}");
    g.devices[2].front = true;
    g.run(2 * HOUR);
    let after = g.sent();
    assert!(after[2] - behind[2] >= 20 && after[1] - behind[1] <= 3, "it asks at its own pace: {behind:?} {after:?}");
}

#[test]
fn a_member_who_left_is_not_heard_though_its_connection_is_there() {
    let mut duty = Duty::default();
    let linked = BTreeSet::from(["a".to_string()]);
    let none = BTreeSet::new();
    let facts = Facts { member: true, reads_again: false, in_call: true, connects: true, others: &["a"], linked: &linked, recent: &none };
    let me = Me { device: "b", host: "meet.test", answers: true, front: true };
    duty.plan(&me, "r0", &facts, |_| true, START);
    duty.answered("r0", &Read { sent_at: START, whole: true, rev: Some(1), here: "" }, START);
    duty.heard("a", Word { room: "r0".to_string(), host: "meet.test".to_string(), covers: 4, rev: 1, ..Word::default() }, START);
    assert_eq!(duty.plan(&me, "r0", &facts, |_| true, START).need, Need::None);
    let left = Facts { others: &["c"], ..facts };
    assert_eq!(duty.plan(&me, "r0", &left, |_| true, START).need, Need::Guests);
    let word = duty.word("r0", START).unwrap();
    assert!(duty.listeners(&word, &linked, START).is_empty(), "and is told nothing");
}

#[test]
fn a_word_about_another_service_or_a_room_this_device_is_not_in_changes_nothing() {
    let mut duty = Duty::default();
    let linked = BTreeSet::from(["a".to_string()]);
    let none = BTreeSet::new();
    let facts = Facts { member: true, reads_again: false, in_call: true, connects: true, others: &["a"], linked: &linked, recent: &none };
    let me = Me { device: "b", host: "meet.test", answers: true, front: true };
    let plan = |duty: &mut Duty, now: u64| duty.plan(&me, "r0", &facts, |_| true, now);
    plan(&mut duty, START);
    duty.answered("r0", &Read { sent_at: START, whole: true, rev: Some(4), here: "" }, START);
    let word = |room: &str, host: &str| Word { room: room.to_string(), host: host.to_string(), covers: 4, rev: 9, ..Word::default() };
    duty.heard("a", word("r0", "elsewhere.test"), START + 1);
    duty.heard("a", word("r1", "meet.test"), START + 1);
    assert_eq!(plan(&mut duty, START + 1), Plan { need: Need::Guests, ask: false });
    assert!(duty.word("r1", START).is_none());
    duty.heard("a", Word { read: 60, ..word("r0", "meet.test") }, START + 2);
    assert_eq!(plan(&mut duty, START + 2), Plan { need: Need::None, ask: false }, "it asks, and what it knows is older");
    duty.heard("a", word("r0", "meet.test"), START + 2);
    assert_eq!(plan(&mut duty, START + 2), Plan { need: Need::None, ask: true }, "it knows more");
    assert!(!plan(&mut duty, START + 3).ask, "one look for it at a time");
}

#[test]
fn what_a_room_needs_is_said_in_one_place() {
    let none = BTreeSet::new();
    let ben = BTreeSet::from(["ben".to_string()]);
    let facts = Facts { member: true, reads_again: false, in_call: false, connects: true, others: &["ben"], linked: &none, recent: &none };
    let need = |facts: &Facts, now: u64| {
        let mut room = Room::default();
        room.need(facts, START);
        room.need(facts, now)
    };
    let later = START + UNLINKED_MS;
    assert_eq!(need(&facts, START + 1), Need::None, "most come back at once");
    assert_eq!(need(&facts, later), Need::Quiet);
    assert_eq!(need(&Facts { others: &[], ..facts }, START), Need::Quiet, "alone: who joins and cannot connect is known to the service");
    assert_eq!(need(&Facts { recent: &ben, ..facts }, later), Need::Live, "online and not to be reached");
    assert_eq!(need(&Facts { linked: &ben, ..facts }, later), Need::None);
    assert_eq!(need(&Facts { connects: false, recent: &ben, ..facts }, START), Need::Quiet, "a room the app does not connect for");
    assert_eq!(need(&Facts { in_call: true, member: false, ..facts }, START), Need::Guests, "the waiting room");
    assert_eq!(need(&Facts { member: false, ..facts }, START), Need::Live, "waits to be let in");
    assert_eq!(need(&Facts { reads_again: true, linked: &ben, ..facts }, START), Need::Soon);
}

#[test]
fn a_message_of_words_is_read_back_and_nothing_else_is() {
    let word = Word { room: "r".to_string(), host: "h".to_string(), covers: 2, age: 3, read: 5, rev: 4, news: vec!["n".to_string()], here: "x".to_string(), saves: true };
    assert_eq!(decode(&encode(&[word.clone()])), Some(vec![word.clone()]));
    assert_eq!(decode(&encode(&vec![word.clone(); 100])).unwrap().len(), MAX_WORDS);
    let many = Word { news: vec!["n".to_string(); MAX_NEWS + 1], ..word.clone() };
    let long = Word { news: vec!["n".repeat(MAX_NAME + 1)], ..word.clone() };
    let wide = Word { room: "r".repeat(MAX_PLACE + 1), ..word };
    for bytes in [encode(&[many]), encode(&[long]), encode(&[wide]), vec![KIND_DUTY, 2, b'[', b']'], vec![13, 1, b'[', b']'], vec![KIND_DUTY], Vec::new()] {
        assert_eq!(decode(&bytes), None);
    }
}

/// Five devices for a day, ten rooms with somebody away in each. AzChat connects for every conversation, AzMeet only for the room on the
/// screen: its other rooms are asked for by every device.
#[test]
fn a_day_of_five_devices_costs_little_more_than_the_signs_of_life() {
    for (app, connects, most) in [("AzChat", true, 400), ("AzMeet, no room open", false, 1_200)] {
        let mut g = Group::new(5, 10);
        g.away = vec!["z".to_string()];
        g.connects = connects;
        // Eight hours at the desk, the windows behind for the rest of the day.
        for front in [false, true, false] {
            g.devices.iter_mut().for_each(|d| d.front = front);
            g.run(8 * HOUR);
        }
        println!("DUTY a day of five devices, somebody away in ten rooms, {app}: {} requests, by device {:?}", g.total(), g.sent());
        assert!(g.total() <= most, "{}", g.total());
        assert!(g.devices.iter().all(|d| d.sent >= 20), "each one looks by itself too: {:?}", g.sent());
    }
}

#[test]
fn an_hour_of_a_call_of_ten_costs_little_more_than_one_device() {
    let hour = |devices: usize| {
        let mut g = Group::new(devices, 1);
        g.in_call = true;
        g.run(MINUTE);
        let before = g.total();
        g.run(HOUR);
        println!("DUTY an hour of a call of {devices}: {} requests, by device {:?}", g.total() - before, g.sent());
        g.total() - before
    };
    let (one, two, ten) = (hour(1), hour(2), hour(10));
    assert!(one <= 20 && two <= one + 8 && ten <= 40, "{one} {two} {ten}");
}

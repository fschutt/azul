//! The one request against a small stand-in of the service with a stepped clock: what it asks, when it is sent again, and how many
//! requests a whole day takes.

use super::*;

const DEVICE: &str = "aa";

fn ask(room: &str) -> Ask {
    Ask { room: room.to_string(), seen: Seen::default(), stored: 0, announce: false, chat_only: true, alias: String::new(), need: Need::Live }
}

fn node(ticket: &str) -> Node {
    Node { id: "n1".to_string(), ticket: ticket.to_string(), host: "meet.test".to_string() }
}

fn no_sign(_: &str) -> String {
    unreachable!("nothing is to be signed")
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn quiet(now: u64) -> String {
    json!({ "now": now, "rooms": [], "refused": {}, "more": false }).to_string()
}

#[test]
fn one_request_names_every_room_and_is_sent_again_when_it_was_answered() {
    let mut w = Watch::default();
    let asks = [Ask { seen: Seen { after: 7, keys_after: 2, members_rev: Some(3) }, ..ask("r1") }, ask("r2")];
    let first = w.next(1_000, true, Some(DEVICE), None, &asks, no_sign).unwrap();
    assert_eq!(
        body(&first),
        json!({ "device": DEVICE, "wait": FRONT_WAIT_SECS, "front": true, "rooms": [
            { "room": "r1", "after": 7, "keys_after": 2, "members_rev": 3 },
            { "room": "r2", "after": 0, "keys_after": 0, "members_rev": null },
        ] })
    );
    assert!(!first.signed);
    assert_eq!(first.timeout_secs, FRONT_WAIT_SECS + LATE_SECS);
    assert_eq!(w.next(30_000, true, Some(DEVICE), None, &asks, no_sign), None, "one at a time");
    assert_eq!(w.on_answer(first.id, Some(200), &quiet(61_000), 61_000), Answer { rooms: vec!["r1".to_string(), "r2".to_string()], sent_at: 1_000, ..Answer::default() });
    assert!(w.next(61_000, true, Some(DEVICE), None, &asks, no_sign).is_some());
    assert_eq!(Watch::default().next(1_000, true, Some(DEVICE), None, &[], no_sign), None, "no room, no request");
}

/// A phone that wakes the app for some seconds: what it asks is answered at once, and not asked again before it sleeps.
#[test]
fn an_app_that_is_woken_for_a_moment_waits_for_no_news() {
    let mut w = Watch::default();
    let asks = [ask("r1")];
    let held = w.next(1_000, false, Some(DEVICE), None, &asks, no_sign).unwrap();
    assert_eq!(body(&held)["wait"], json!(BACK_WAIT_SECS));
    w.set_brief(true);
    let woken = 16 * 60_000;
    let look = w.next(woken, false, Some(DEVICE), None, &asks, no_sign).expect("the request that was held is long dead");
    assert_eq!((body(&look)["wait"].clone(), look.timeout_secs), (json!(0), LATE_SECS));
    assert!(w.on_answer(look.id, Some(200), &quiet(woken), woken).rooms.contains(&"r1".to_string()));
    for later in [2_000, 5_000, 10_000] {
        assert_eq!(w.next(woken + later, false, Some(DEVICE), None, &asks, no_sign), None, "{later} ms later");
    }
    w.ask_now();
    assert!(w.next(woken + 11_000, false, Some(DEVICE), None, &asks, no_sign).is_some(), "the next look");
    w.set_brief(false);
    assert_eq!(body(&w.next(woken + 60_000, true, Some(DEVICE), None, &asks, no_sign).unwrap())["wait"], json!(FRONT_WAIT_SECS), "on the screen again");
}

#[test]
fn an_answer_gives_the_news_of_a_room_and_its_participants() {
    let mut w = Watch::default();
    let asks = [ask("r1"), ask("r2")];
    let r = w.next(1_000, true, Some(DEVICE), None, &asks, no_sign).unwrap();
    let peers = json!([{ "node_id": "n9", "ticket": "t9" }]);
    let text = json!({ "now": 5_000, "more": true, "rooms": [
        { "room": "r2", "status": 200, "sync": { "next": 4 }, "peers": peers, "peers_tag": "abc" },
        { "room": "r1", "status": 404 },
        { "room": "strange", "status": 200, "sync": {} },
    ] });
    // The service writes spaces while it holds the request.
    let answer = w.on_answer(r.id, Some(200), &format!("   {text}"), 1_200);
    assert_eq!(answer.news, [
        News { room: "r2".to_string(), status: 200, sync: Some(json!({ "next": 4 })) },
        News { room: "r1".to_string(), status: 404, sync: None },
    ]);
    assert_eq!(w.peers_of("r2").unwrap(), json!({ "peers": peers }).to_string());
    assert_eq!(w.peers_of("r1"), None);
    assert_eq!(w.server_now(2_200), 6_000);
    // There is more: asked at once, with the word for the list this device has.
    let again = w.next(1_250, true, Some(DEVICE), None, &asks, no_sign).unwrap();
    assert_eq!(body(&again)["rooms"][1]["peers"], "abc");
    w.forget("r2");
    assert_eq!(w.peers_of("r2"), None);
}

#[test]
fn the_endpoint_is_signed_for_once_per_room_and_ticket() {
    let mut w = Watch::default();
    let asks = [Ask { announce: true, stored: 9, ..ask("r1") }, Ask { announce: true, chat_only: false, ..ask("r2") }, ask("r3")];
    let sign = |room: &str| format!("sig-{room}");
    let r = w.next(1_000, false, Some(DEVICE), Some(&node("t1")), &asks, sign).unwrap();
    assert!(r.signed);
    let sent = body(&r);
    assert_eq!(sent["node"], json!({ "node_id": "n1", "ticket": "t1" }));
    assert_eq!((&sent["rooms"][0]["announce"], &sent["rooms"][1]["announce"], &sent["rooms"][2]["announce"]), (&json!("sig-r1"), &json!("sig-r2"), &Value::Null));
    assert_eq!((&sent["rooms"][0]["chat_only"], &sent["rooms"][1]["chat_only"]), (&json!(true), &json!(false)));
    assert_eq!((&sent["rooms"][0]["stored"], &sent["rooms"][1]["stored"]), (&json!(9), &Value::Null));
    // r2 was refused: it waits a minute. r1 only says that the endpoint stays.
    let refused = json!({ "now": 2_000, "rooms": [], "refused": { "r2": "not_a_member" } }).to_string();
    w.on_answer(r.id, Some(200), &refused, 2_000);
    let r = w.next(3_000, false, Some(DEVICE), Some(&node("t1")), &asks, no_sign).unwrap();
    assert_eq!((&body(&r)["rooms"][0]["announce"], &body(&r)["rooms"][1]["announce"]), (&json!(true), &Value::Null));
    // The service forgot it (the device slept): signed again with the very next request.
    let gone = json!({ "now": 9_000, "rooms": [], "refused": { "r1": "not_announced" } }).to_string();
    w.on_answer(r.id, Some(200), &gone, 9_000);
    let r = w.next(9_000, false, Some(DEVICE), Some(&node("t1")), &asks, sign).unwrap();
    assert_eq!(body(&r)["rooms"][0]["announce"], "sig-r1");
    w.on_answer(r.id, Some(200), &quiet(10_000), 10_000);
    // A new ticket replaces the request that is on its way.
    let r = w.next(70_000, false, Some(DEVICE), Some(&node("t1")), &asks, sign).unwrap();
    let moved = w.next(72_000, false, Some(DEVICE), Some(&node("t2")), &asks, sign).unwrap();
    assert_eq!((r.id + 1, &body(&moved)["rooms"][0]["announce"]), (moved.id, &json!("sig-r1")));
}

#[test]
fn a_new_room_the_window_in_front_and_a_device_that_slept_replace_the_request() {
    let start = |w: &mut Watch| w.next(1_000, false, Some(DEVICE), None, &[ask("r1")], no_sign).unwrap();
    let mut w = Watch::default();
    let old = start(&mut w);
    assert_eq!(body(&old)["wait"], BACK_WAIT_SECS);
    assert_eq!(w.next(1_500, false, Some(DEVICE), None, &[ask("r1"), ask("r2")], no_sign), None, "never two in a second");
    let new = w.next(2_000, false, Some(DEVICE), None, &[ask("r1"), ask("r2")], no_sign).unwrap();
    // Both are answered, and both answers count.
    assert_eq!(w.on_answer(old.id, Some(200), &quiet(3_000), 3_000).rooms, ["r1"]);
    assert_eq!(w.on_its_way(), Some(2_000));
    assert_eq!(w.on_answer(old.id, Some(200), &quiet(3_000), 3_000), Answer::default(), "once");
    assert_eq!(w.on_answer(new.id, Some(200), &quiet(4_000), 4_000).rooms, ["r1", "r2"]);

    let mut w = Watch::default();
    start(&mut w);
    let front = w.next(20_000, true, Some(DEVICE), None, &[ask("r1")], no_sign).unwrap();
    assert_eq!(body(&front)["wait"], FRONT_WAIT_SECS);
    assert_eq!(w.next(25_000, false, Some(DEVICE), None, &[ask("r1")], no_sign), None, "behind again: the one in front goes on");
    assert_eq!(w.next(30_000, true, Some(DEVICE), None, &[ask("r1")], no_sign), None);

    let mut w = Watch::default();
    start(&mut w);
    assert!(w.next(100_000, false, Some(DEVICE), None, &[ask("r1")], no_sign).is_some(), "99 seconds without a call: the device slept");
    // A room that is let go replaces nothing.
    let mut w = Watch::default();
    w.next(1_000, false, Some(DEVICE), None, &[ask("r1"), ask("r2")], no_sign).unwrap();
    assert_eq!(w.next(5_000, false, Some(DEVICE), None, &[ask("r1")], no_sign), None);
}

#[test]
fn a_service_that_does_not_know_the_request_is_asked_the_old_way_for_an_hour() {
    let mut w = Watch::default();
    let r = w.next(1_000, true, Some(DEVICE), None, &[ask("r1")], no_sign).unwrap();
    assert!(w.covers(1_000));
    w.on_answer(r.id, Some(404), "{\"error\":\"not_found\",\"message\":\"no such route\"}", 2_000);
    assert!(!w.covers(2_000));
    assert_eq!(w.next(3_000, true, Some(DEVICE), None, &[ask("r1")], no_sign), None);
    assert!(w.covers(2_000 + ABSENT_MS));
    assert!(w.next(2_000 + ABSENT_MS, true, Some(DEVICE), None, &[ask("r1")], no_sign).is_some());
}

#[test]
fn a_service_that_is_down_is_asked_less_and_less_often() {
    let mut w = Watch::default();
    let mut now = 1_000;
    let mut sent = 0;
    while now < 3_600_000 {
        if let Some(r) = w.next(now, false, Some(DEVICE), None, &[ask("r1")], no_sign) {
            sent += 1;
            w.on_answer(r.id, if sent % 2 == 0 { None } else { Some(503) }, "", now + 100);
        }
        now += 250;
    }
    assert!((30..45).contains(&sent), "{sent} requests in an hour");
    assert!(w.covers(now), "a service that is down is not one of before");
    // An answer that is no answer counts as a failure too, and a wrong clock is set right from the refusal.
    let mut w = Watch::default();
    let r = w.next(1_000, true, Some(DEVICE), None, &[ask("r1")], no_sign).unwrap();
    w.on_answer(r.id, Some(401), "{\"error\":\"stale_request\",\"now\":900000}", 2_000);
    assert_eq!(w.server_now(3_000), 901_000);
    let r = w.next(9_000, true, Some(DEVICE), None, &[ask("r1")], no_sign).unwrap();
    w.on_answer(r.id, Some(200), "<html>", 9_100);
    assert_eq!(w.next(9_200, true, Some(DEVICE), None, &[ask("r1")], no_sign), None);
}

#[test]
fn without_a_device_the_request_says_nothing_about_this_one() {
    let mut w = Watch::default();
    let asks = [Ask { announce: true, ..ask("meeting") }];
    let r = w.next(1_000, true, None, Some(&node("t1")), &asks, no_sign).unwrap();
    assert!(!r.signed);
    assert_eq!(body(&r), json!({ "wait": FRONT_WAIT_SECS, "front": true, "rooms": [{ "room": "meeting" }] }));
}

#[test]
fn a_record_that_waits_for_its_key_is_read_again_soon() {
    let mut w = Watch::default();
    let r = w.next(1_000, false, Some(DEVICE), None, &[Ask { need: Need::Soon, ..ask("r1") }, ask("r2")], no_sign).unwrap();
    assert_eq!(body(&r)["wait"], SOON_WAIT_SECS);
}

#[test]
fn nothing_is_asked_while_everybody_is_connected() {
    let mut w = Watch::default();
    let asks = [Ask { need: Need::None, announce: true, ..ask("r1") }];
    let sign = |_: &str| "sig".to_string();
    let first = w.next(1_000, true, Some(DEVICE), Some(&node("t1")), &asks, sign).unwrap();
    assert_eq!((&body(&first)["wait"], &body(&first)["stay"]), (&json!(0), &json!(STAY_SECS)));
    w.on_answer(first.id, Some(200), &quiet(1_100), 1_100);
    let mut now = 1_250;
    let mut sent = Vec::new();
    while now < 2 * HOUR {
        // The window comes to the front and goes again, and the person writes.
        if let Some(r) = w.next(now, now % 600_000 < 300_000, Some(DEVICE), Some(&node("t1")), &asks, no_sign) {
            w.on_answer(r.id, Some(200), &quiet(now), now);
            sent.push(now);
        }
        now += TICK;
    }
    assert!(sent.len() <= 9, "an old answer is renewed when the window comes to the front, at most every 15 minutes: {sent:?}");
    // What has to be known now is asked at once.
    w.ask_now();
    assert!(w.next(now, false, Some(DEVICE), Some(&node("t1")), &asks, no_sign).is_some());
}

#[test]
fn the_pauses_grow_while_somebody_is_away_and_are_short_again_after_a_message_from_the_service() {
    let mut w = Watch::default();
    let asks = [Ask { need: Need::Quiet, ..ask("r1") }];
    let mut sent = Vec::new();
    let mut now = 1_000;
    while now < 4 * HOUR {
        if now == HOUR * 3 {
            w.heard(now);
        }
        if let Some(r) = w.next(now, false, Some(DEVICE), None, &asks, no_sign) {
            w.on_answer(r.id, Some(200), &quiet(now), now);
            sent.push(now);
        }
        now += TICK;
    }
    let pauses = |from: u64, to: u64| {
        let times: Vec<u64> = sent.iter().copied().filter(|t| (from..to).contains(t)).collect();
        times.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()
    };
    let quiet_hours = pauses(HOUR, 3 * HOUR);
    assert!(quiet_hours.windows(2).all(|p| p[0] <= p[1]) && quiet_hours.iter().all(|p| *p <= LAST_PAUSE_BACK_MS), "{quiet_hours:?}");
    let after = pauses(3 * HOUR, 4 * HOUR);
    assert!(after[0] <= FIRST_PAUSE_MS && *after.last().unwrap() > 10 * 60_000, "{after:?}");
}

// ---- a day -------------------------------------------------------------------------------------------------------------------------

const TICK: u64 = 250;
const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;
/// How long a request and its answer are on the way.
const NET: u64 = 250;

/// The service as `src/watch.js` has it: it looks when the request comes, then every 2 or 15 seconds.
#[derive(Default)]
struct Service {
    seq: Vec<u64>,
    /// How many times the participants of a room changed.
    peers: Vec<u64>,
    held: Vec<(u64, Value, u64, u64)>,
    requests: u32,
}

impl Service {
    fn take(&mut self, r: &Request, now: u64) {
        self.requests += 1;
        let ask = body(r);
        let end = now + NET + ask["wait"].as_u64().unwrap() * 1000;
        self.held.push((r.id, ask, now + NET, end));
    }

    /// The answers that arrive now.
    fn answers(&mut self, now: u64) -> Vec<(u64, String)> {
        let mut out = Vec::new();
        let (seq, peers) = (&self.seq, &self.peers);
        self.held.retain_mut(|(id, ask, look_at, end)| {
            if now < *look_at {
                return true;
            }
            let news: Vec<Value> = ask["rooms"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|r| {
                    let i: usize = r["room"].as_str().unwrap()[1..].parse().unwrap();
                    let tag = peers[i].to_string();
                    let new = seq[i] > r["after"].as_u64().unwrap() || r["peers"] != json!(tag);
                    new.then(|| json!({ "room": r["room"], "status": 200, "sync": { "next": seq[i] }, "peers": [], "peers_tag": tag }))
                })
                .take(5)
                .collect();
            if news.is_empty() && now + TICK <= *end {
                *look_at = (now + if ask["front"] == json!(true) { 2_000 } else { 15_000 }).min(*end);
                return true;
            }
            out.push((*id, json!({ "now": now, "more": news.len() == 5, "rooms": news, "refused": {} }).to_string()));
            false
        });
        out
    }
}

/// What a day took: the requests, and the longest a message that came through the service was on its way (ms).
struct Day {
    requests: u32,
    slowest: u64,
}

/// A day of ten conversations. `need` says how the rooms stand at a time, `front` when the window is in front, `messages` when one
/// arrives through the service, `writes` when this person writes.
fn day(need: impl Fn(u64) -> Need, front: impl Fn(u64) -> bool, messages: &[u64], writes: &[u64]) -> Day {
    let mut service = Service { seq: vec![0; 10], peers: vec![0; 10], ..Service::default() };
    let mut w = Watch::default();
    let mut read = [0_u64; 10];
    let mut written: Vec<(usize, u64, u64)> = Vec::new();
    let mut out = Day { requests: 0, slowest: 0 };
    let ticket = node("t1");
    let mut now = TICK;
    while now < DAY {
        if messages.binary_search(&now).is_ok() {
            let room = (now / TICK % 10) as usize;
            service.seq[room] += 1;
            written.push((room, service.seq[room], now));
        }
        if writes.binary_search(&now).is_ok() {
            w.wrote(now);
        }
        for (id, text) in service.answers(now) {
            for news in w.on_answer(id, Some(200), &text, now).news {
                let room: usize = news.room[1..].parse().unwrap();
                read[room] = read[room].max(news.sync.unwrap()["next"].as_u64().unwrap());
                w.heard(now);
            }
            written.retain(|(room, seq, at)| {
                if read[*room] < *seq {
                    return true;
                }
                out.slowest = out.slowest.max(now - at);
                false
            });
        }
        let asks: Vec<Ask> =
            (0..10).map(|i| Ask { seen: Seen { after: read[i], ..Seen::default() }, announce: true, need: need(now), ..ask(&format!("r{i}")) }).collect();
        if let Some(r) = w.next(now, front(now), Some(DEVICE), Some(&ticket), &asks, |_| "sig".to_string()) {
            service.take(&r, now);
        }
        now += TICK;
    }
    out.requests = service.requests;
    out
}

/// `count` times spread over the hours `from..to`, never twice at the same distance.
fn spread(count: u64, from: u64, to: u64) -> Vec<u64> {
    let step = (to - from) * HOUR / count;
    (0..count).map(|i| (from * HOUR + i * step + (i * 7_919) % (step / 2)) / TICK * TICK + TICK).collect()
}

/// Eight hours at the desk, the window in front for ten minutes of every fifteen.
fn desk(now: u64) -> bool {
    (9 * HOUR..17 * HOUR).contains(&now) && now % (15 * 60_000) < 10 * 60_000
}

#[test]
fn a_day_with_ten_conversations_stays_under_the_budget() {
    let writes = spread(60, 9, 17);
    // Everybody is connected all day: the messages go from device to device.
    let connected = day(|_| Need::None, desk, &[], &writes);
    println!("DAY everybody connected: {} requests", connected.requests);
    assert!(connected.requests < 100, "{} requests", connected.requests);

    // Somebody of each conversation is away all day, and leaves messages on the service when he can.
    let away = day(|_| Need::Quiet, desk, &spread(60, 8, 20), &writes);
    println!("DAY a member away: {} requests, the slowest message {} s", away.requests, away.slowest / 1000);
    assert!(away.requests < 3_000, "{} requests", away.requests);
    assert!(away.slowest <= LAST_PAUSE_BACK_MS + 2_000, "{} ms", away.slowest);

    // Somebody is online all day and cannot be reached directly: everything goes through the service.
    let through = day(|_| Need::Live, desk, &spread(150, 8, 20), &writes);
    println!("DAY through the service: {} requests, the slowest message {} s", through.requests, through.slowest / 1000);
    assert!(through.requests < 3_000, "{} requests", through.requests);
    assert!(through.slowest <= 16_000, "{} ms", through.slowest);
    let watched = day(|_| Need::Live, |_| true, &spread(150, 0, 24), &[]);
    println!("DAY through the service, in front: {} requests, the slowest message {} s", watched.requests, watched.slowest / 1000);
    assert!(watched.requests < 3_000 && watched.slowest <= 3_000, "{} requests, {} ms", watched.requests, watched.slowest);
}

#[test]
fn a_call_of_an_hour_asks_for_guests_twenty_times() {
    let call = day(|now| if now < HOUR { Need::Guests } else { Need::None }, |_| true, &[], &[]).requests;
    let without = day(|_| Need::None, |_| true, &[], &[]).requests;
    println!("CALL an hour: {} requests", call - without);
    assert!((13..=22).contains(&(call - without)), "{} requests", call - without);
}

#[test]
fn a_flood_of_messages_costs_one_request_a_second_at_the_most() {
    let flood: Vec<u64> = (0..2_400).map(|i| HOUR + i * TICK).collect();
    let calm = day(|_| Need::Live, |_| true, &[], &[]).requests;
    let busy = day(|_| Need::Live, |_| true, &flood, &[]).requests;
    assert!(busy - calm <= 600, "ten minutes of four messages a second: {} requests more", busy - calm);
}

#[test]
fn an_endpoint_in_a_call_is_listed_only_as_long_as_it_asks() {
    let mut w = Watch::default();
    let shown = Ask { announce: true, ..ask("r1") };
    let called = Ask { chat_only: false, ..shown.clone() };
    let stay = |asks: &[Ask]| body(&Watch::default().next(1_000, true, Some(DEVICE), Some(&node("t1")), asks, |_| "sig".to_string()).unwrap())["stay"].clone();
    assert_eq!(stay(&[shown.clone()]), json!(STAY_SECS));
    assert_eq!(stay(&[shown.clone(), called.clone()]), json!(0));
    // Another device of the call asks for guests: this one is listed until its own next look.
    assert_eq!(stay(&[shown, Ask { need: Need::None, ..called }]), json!(CALL_STAY_SECS));
    assert!(!w.failing());
    let r = w.next(1_000, true, Some(DEVICE), None, &[ask("r1")], no_sign).unwrap();
    w.on_answer(r.id, None, "", 2_000);
    assert!(w.failing());
}

#[test]
fn a_request_names_its_service_as_the_service_names_itself() {
    for (server, host) in [
        ("https://meet.azlin.io", "meet.azlin.io"),
        ("https://Meet.Azlin.io:443/base", "meet.azlin.io"),
        ("http://127.0.0.1:8790", "127.0.0.1:8790"),
        ("http://box:80/", "box"),
        ("https://[::1]:8443/x?y#z", "[::1]:8443"),
    ] {
        assert_eq!(host_of(server), host, "{server}");
    }
    let r = Watch::default().next(1_000, true, Some(DEVICE), Some(&node("t1")), &[Ask { announce: true, ..ask("r1") }], |_| "sig".to_string()).unwrap();
    assert_eq!(body(&r)["host"], "meet.test");
}

#[test]
fn who_writes_after_a_quiet_minute_asks_who_is_in_the_room() {
    let mut w = Watch::default();
    let asks = [Ask { need: Need::None, ..ask("r1") }];
    let r = w.next(1_000, true, Some(DEVICE), None, &asks, no_sign).unwrap();
    w.on_answer(r.id, Some(200), &quiet(1_100), 1_100);
    w.wrote(30_000);
    assert_eq!(w.next(30_000, true, Some(DEVICE), None, &asks, no_sign), None, "it asked a moment ago");
    w.next(55_000, true, Some(DEVICE), None, &asks, no_sign);
    w.wrote(61_200);
    assert!(w.next(61_200, true, Some(DEVICE), None, &asks, no_sign).is_some());
}

#[test]
fn a_device_in_a_call_that_does_not_ask_stays_on_the_list() {
    let mut w = Watch::default();
    let called = Ask { announce: true, chat_only: false, need: Need::Guests, ..ask("r1") };
    let node = node("t1");
    let mut listed_until = 0;
    let mut sent = 0;
    let mut held_until = 0;
    // It asks for ten minutes. Then somebody else does, and it only keeps itself on the list.
    for now in (TICK..3 * HOUR).step_by(TICK as usize) {
        let need = if now < 10 * 60_000 { Need::Guests } else { Need::None };
        assert!(now < listed_until || listed_until == 0, "off the list at {now}");
        // The answer is noted at once here, so the time it was held is let pass by hand.
        if now < held_until {
            w.called_at = now;
            continue;
        }
        if let Some(r) = w.next(now, true, Some(DEVICE), Some(&node), &[Ask { need, ..called.clone() }], |_| "sig".to_string()) {
            let ask = body(&r);
            let stay = ask["stay"].as_u64().unwrap().max(ask["wait"].as_u64().unwrap() + 60).max(120);
            listed_until = listed_until.max(now + stay * 1000);
            sent += 1;
            w.on_answer(r.id, Some(200), &quiet(now), now);
            held_until = now + ask["wait"].as_u64().unwrap() * 1000;
        }
    }
    assert!(sent < 20, "{sent}");
}

#[test]
fn who_is_in_the_call_is_one_word_for_everybody_who_read_the_same_list() {
    let peer = |id: &str, chat_only: bool| json!({ "node_id": id, "ticket": format!("t-{id}"), "chat_only": chat_only });
    let read = |peers: Value, own: &Node| {
        let mut w = Watch::default();
        let r = w.next(1_000, true, Some(DEVICE), Some(own), &[Ask { announce: true, chat_only: false, ..ask("r1") }], |_| "sig".to_string()).unwrap();
        let text = json!({ "now": 1_000, "refused": {}, "more": false, "rooms": [{ "room": "r1", "status": 200, "peers": peers, "peers_tag": "x" }] });
        w.on_answer(r.id, Some(200), &text.to_string(), 1_000);
        w.here("r1", Some(own))
    };
    let own = |id: &str| Node { id: id.to_string(), ticket: format!("t-{id}"), host: String::new() };
    let ada = read(json!([peer("ben", false), peer("viewer", true)]), &own("ada"));
    let ben = read(json!([peer("ada", false)]), &own("ben"));
    assert!(ada.len() == 16 && ada == ben, "{ada} {ben}");
    assert_ne!(read(json!([peer("ada", false), peer("cleo", false)]), &own("ben")), ben);
    assert_eq!(Watch::default().here("r1", None), "");
}

#[test]
fn a_record_that_waits_for_its_key_does_not_wait_for_the_held_request() {
    let mut w = Watch::default();
    let live = [Ask { need: Need::Live, ..ask("r1") }];
    let held = w.next(1_000, false, Some(DEVICE), None, &live, no_sign).unwrap();
    assert_eq!(body(&held)["wait"], json!(BACK_WAIT_SECS));
    let soon = [Ask { need: Need::Soon, ..ask("r1") }];
    let look = w.next(5_000, false, Some(DEVICE), None, &soon, no_sign).unwrap();
    assert_eq!(body(&look)["wait"], json!(0));
    w.on_answer(look.id, Some(200), &quiet(5_100), 5_100);
    assert_eq!(w.next(7_000, false, Some(DEVICE), None, &live, no_sign), None, "the held one is still on its way");
    assert!(!w.on_answer(held.id, Some(200), &quiet(8_000), 8_000).rooms.is_empty());
}

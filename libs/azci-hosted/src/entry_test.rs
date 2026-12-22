use std::cell::RefCell;

use azlin_credits::server::ticket::TicketKey;

use super::*;
use crate::{keys::Public, nodes::Node};

const NOW: u64 = 1_797_933_600;

/// The token server: gives every wish a ticket, or says what it is told to say.
struct Up {
    key: TicketKey,
    says: RefCell<Option<Result<(u16, Vec<u8>), String>>>,
    asked: RefCell<Vec<String>>,
}

impl Upstream for Up {
    fn hold(&self, signed: &Signed, body: &str) -> Result<(u16, Vec<u8>), String> {
        assert!(!signed.signature.is_empty());
        self.asked.borrow_mut().push(body.to_string());
        if let Some(said) = self.says.borrow_mut().take() {
            return said;
        }
        let wish: HoldRequest = serde_json::from_str(body).unwrap();
        let ticket = Ticket {
            hold: format!("h_{}", wish.job),
            cap_micros: 6_000,
            currency: "EUR".into(),
            class: wish.class,
            cpu_s: 60,
            cpu_nanos: 100_000,
            egress_micros: 0,
            expires_at: NOW + 600,
        };
        let (text, signature) = ticket.sign(&self.key, NOW).unwrap();
        let answer = HoldAnswer { hold: ticket.hold, cap_micros: 6_000, cpu_s: 60, expires_at: ticket.expires_at, ticket: text, signature };
        Ok((200, serde_json::to_vec(&answer).unwrap()))
    }
}

struct Rig {
    entry: Entry,
    up: Up,
    nodes: Vec<Key>,
}

fn rig() -> Rig {
    let (key, ticket) = (Key::generate().unwrap(), TicketKey::generate().unwrap());
    let nodes: Vec<Key> = (0..2).map(|_| Key::generate().unwrap()).collect();
    let (suite, keys) = ticket.public();
    let node = |digit: &str, at: usize| Node {
        id: digit.repeat(64),
        class: "linux-x86-64".into(),
        cores: 16,
        memory_mb: 1024,
        key: nodes[at].public(),
        addresses: vec!["203.0.113.7:7447".parse().unwrap()],
    };
    let list = NodeList {
        serial: 1,
        issued_at: NOW,
        expires_at: NOW + 86_400,
        entry: key.public(),
        ticket: Public { suite, keys },
        nodes: vec![node("a", 0), node("b", 1)],
    };
    let entry = Entry::new(list.clone(), list.text(), "00".into(), key).unwrap();
    Rig { entry, up: Up { key: ticket, says: RefCell::default(), asked: RefCell::default() }, nodes }
}

fn wish(job: &str, class: &str) -> String {
    let hold = serde_json::json!({"account": "net", "project": "azul", "job": job, "class": class, "cpu_s": 40, "lease_s": 600}).to_string();
    serde_json::to_string(&PlaceRequest { spec: format!("sha384:{}", "0".repeat(96)), hold }).unwrap()
}

impl Rig {
    fn beat(&self, at: usize, free: u32, now: u64) -> Reply {
        let body = serde_json::to_vec(&Beat { free }).unwrap();
        let signature = self.nodes[at].sign(DOMAIN_BEAT, &signed_message("POST", "/v1/beat", now, &body), now).unwrap();
        let signed = Signed { device: ["a", "b"][at].repeat(64), time: now.to_string(), signature };
        self.entry.handle(&self.up, "POST", "/v1/beat", &signed, &body, now)
    }

    fn run(&self, device: &str, job: &str, now: u64) -> Reply {
        let signed = Signed { device: device.repeat(64), time: now.to_string(), signature: "00".into() };
        self.entry.handle(&self.up, "POST", "/v1/run", &signed, wish(job, "linux-x86-64").as_bytes(), now)
    }

    fn node_of(&self, reply: &Reply) -> String {
        assert_eq!(reply.status, 200, "{}", reply.body);
        let answer: PlaceAnswer = serde_json::from_str(&reply.body).unwrap();
        let placement = Placement::open(&answer.placement, &answer.placement_signature, &self.entry.list.entry, NOW).unwrap();
        assert_eq!((placement.node.as_str(), placement.hold.as_str()), (answer.node.as_str(), answer.hold.hold.as_str()));
        answer.node[..1].to_string()
    }
}

fn code(reply: &Reply) -> String {
    serde_json::from_str::<CreditsRefusal>(&reply.body).map(|r| r.code).unwrap_or_default()
}

#[test]
fn jobs_go_where_the_most_places_are_free_and_places_that_were_given_count_until_the_next_beat() {
    let r = rig();
    assert_eq!((r.run("d", "j0", NOW).status, code(&r.run("d", "j0", NOW))), (503, "no_free_server".into()));
    assert!(r.up.asked.borrow().is_empty(), "no credit was held for a job without a place");
    assert_eq!((r.beat(0, 1, NOW).status, r.beat(1, 2, NOW).status), (200, 200));
    let first = r.node_of(&r.run("d", "j1", NOW));
    let second = r.node_of(&r.run("d", "j2", NOW));
    let third = r.node_of(&r.run("d", "j3", NOW));
    let mut all = [first.as_str(), second.as_str(), third.as_str()];
    all.sort_unstable();
    assert_eq!(all, ["a", "b", "b"]);
    assert_eq!(first, "b", "two were free there");
    assert_eq!(r.run("d", "j4", NOW).status, 503);
    // the same job again has its place
    assert_eq!(r.node_of(&r.run("d", "j1", NOW + 1)), "b");
    // the servers say how it is now
    r.beat(1, 1, NOW + 10);
    assert_eq!(r.node_of(&r.run("d", "j4", NOW + 10)), "b");
}

#[test]
fn a_silent_server_gets_nothing_and_a_false_or_an_old_beat_says_nothing() {
    let r = rig();
    r.beat(0, 5, NOW);
    assert_eq!(r.entry.handle(&r.up, "GET", "/health", &Signed::default(), b"", NOW).status, 200);
    assert_eq!(r.run("d", "j1", NOW + SILENT_S).status, 200);
    assert_eq!(r.run("d", "j2", NOW + SILENT_S + 1).status, 503);
    assert_eq!(r.entry.handle(&r.up, "GET", "/health", &Signed::default(), b"", NOW + SILENT_S + 1).status, 503);
    // server b signs as a
    let body = serde_json::to_vec(&Beat { free: 9 }).unwrap();
    let signature = r.nodes[1].sign(DOMAIN_BEAT, &signed_message("POST", "/v1/beat", NOW, &body), NOW).unwrap();
    let signed = |device: &str, time: u64| Signed { device: device.repeat(64), time: time.to_string(), signature: signature.clone() };
    let send = |s: &Signed, now| code(&r.entry.handle(&r.up, "POST", "/v1/beat", s, &body, now));
    assert_eq!(send(&signed("a", NOW), NOW), "bad_signature");
    assert_eq!(send(&signed("c", NOW), NOW), "unknown_device");
    assert_eq!(send(&signed("b", NOW), NOW + SILENT_S + 1), "stale");
    // an older beat after a newer one
    r.beat(1, 0, NOW + 20);
    r.beat(1, 9, NOW + 10);
    r.beat(0, 0, NOW + 20);
    assert_eq!(r.run("d", "j3", NOW + 21).status, 503);
}

#[test]
fn the_token_servers_refusal_comes_through_word_for_word_and_gives_the_place_back() {
    let r = rig();
    r.beat(0, 1, NOW);
    let limit = CreditsRefusal { code: "spend_limit".into(), message: "Spend limit reached.".into() };
    let says = |answer| *r.up.says.borrow_mut() = Some(answer);
    says(Ok((402, serde_json::to_vec(&limit).unwrap())));
    let refused = r.run("d", "j1", NOW);
    assert_eq!((refused.status, serde_json::from_str::<CreditsRefusal>(&refused.body).unwrap()), (402, limit));
    for broken in [Err("down".to_string()), Ok((500, b"<html>".to_vec())), Ok((200, b"{}".to_vec()))] {
        says(broken);
        assert_eq!(r.run("d", "j1", NOW).status, 502);
    }
    // a ticket of another key
    let other = Up { key: TicketKey::generate().unwrap(), says: RefCell::default(), asked: RefCell::default() };
    let wish = wish("j1", "linux-x86-64");
    says(other.hold(&Signed { signature: "00".into(), ..Signed::default() }, &serde_json::from_str::<PlaceRequest>(&wish).unwrap().hold));
    assert_eq!(code(&r.run("d", "j1", NOW)), "bad_ticket");
    assert_eq!(r.run("d", "j1", NOW).status, 200, "the one place was given back each time");
}

#[test]
fn what_does_not_read_is_refused_before_anybody_is_asked() {
    let r = rig();
    r.beat(0, 9, NOW);
    let good = Signed { device: "d".repeat(64), time: NOW.to_string(), signature: "00".into() };
    let send = |signed: &Signed, body: &str| r.entry.handle(&r.up, "POST", "/v1/run", signed, body.as_bytes(), NOW);
    let ok = wish("j1", "linux-x86-64");
    for (signed, body) in [
        (good.clone(), String::new()),
        (good.clone(), "[]".into()),
        (good.clone(), ok.replace("sha384:", "sha1:")),
        (good.clone(), r#"{"spec": "x", "hold": "{"}"#.into()),
        (Signed { device: "me".into(), ..good.clone() }, ok.clone()),
        (Signed { signature: String::new(), ..good.clone() }, ok.clone()),
    ] {
        assert_eq!(send(&signed, &body).status, 400, "{body}");
    }
    assert_eq!(code(&send(&good, &wish("j1", "macos-arm64"))), "no_such_class");
    assert_eq!(send(&good, &"x".repeat(MAX_BODY + 1)).status, 413);
    assert_eq!(r.entry.handle(&r.up, "GET", "/v1/run", &good, b"", NOW).status, 404);
    assert!(r.up.asked.borrow().is_empty());
}

#[test]
fn a_machine_has_its_minute_and_leaves_the_others_theirs() {
    let r = rig();
    r.beat(0, 16, NOW);
    for n in 0..RUNS_PER_MINUTE {
        assert_ne!(r.run("d", &format!("j{n}"), NOW).status, 429);
    }
    assert_eq!(r.run("d", "one more", NOW).status, 429);
    assert_ne!(r.run("e", "j", NOW).status, 429);
    r.beat(0, 16, NOW + 60);
    assert_eq!(r.run("d", "one more", NOW + 60).status, 200);
}

#[test]
fn an_entry_whose_key_is_not_on_the_list_does_not_start_and_an_ended_list_closes() {
    let r = rig();
    let list = r.entry.list.clone();
    assert!(Entry::new(list.clone(), list.text(), String::new(), Key::generate().unwrap()).is_err());
    r.beat(0, 9, NOW + 86_390);
    assert_eq!(code(&r.run("d", "j", NOW + 86_400)), "closed");
}

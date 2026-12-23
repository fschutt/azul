//! A room of devices of version 2, end to end: the keys of suite 3, the signature sets, the sealed
//! copies of a room key, and the limits. The devices run against a small in-memory meet service
//! with the rules of the real one (`cf-workers/meet/src/handler.js`) for the routes a room uses. It
//! checks the Ed25519 part of a signature only, as the real one does (WebCrypto has no ML-DSA), and
//! it can be changed in its rows to play a dishonest one. Test seeds only.

use std::collections::BTreeMap;

use azul_appkit::phrase::Arg;
use azul_pim::data_uri::decode_base64;
use serde_json::{json, Value};

use super::*;
use crate::crypto::{random_id, Invite};

#[path = "chatroom_members_changed_test.rs"]
mod members_changed_test;

/// Whether the service takes the message `post` of a sender that has the key (`postMessage` of the real one): each of the `members` is
/// either among those who have the key or among the devices the post names as refused, and nobody else is in either.
pub(super) fn takes(members: &BTreeSet<&str>, has_key: &BTreeSet<&str>, post: &Value) -> bool {
    let refused: Vec<&str> = post["refused"].as_array().into_iter().flatten().map(|r| r["device"].as_str().unwrap()).collect();
    let named: BTreeSet<&str> = refused.iter().copied().collect();
    named.len() == refused.len()
        && has_key.is_disjoint(&named)
        && has_key.union(&named).copied().collect::<BTreeSet<&str>>() == *members
}

fn reply(status: u16, body: Value) -> (u16, String) {
    (status, body.to_string())
}

fn text_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

#[derive(Debug, Clone)]
struct Row {
    /// The body of the member's last PUT, as the service took it.
    body: Value,
    state: String,
    admitted_by: Option<String>,
    admission: Option<String>,
}

#[derive(Debug)]
struct Service {
    now: u64,
    seq: u64,
    room: String,
    invite_key: String,
    rev: u64,
    rows: BTreeMap<String, Row>,
    keys: Vec<Value>,
    /// (number, key id, recipient, sealed copy)
    envelopes: Vec<(u64, String, String, String)>,
    messages: Vec<Value>,
    /// The `limits` its room view lists; none when `None`.
    advertised: Option<Value>,
    /// The numbers it holds requests to.
    enforce: ServiceLimits,
    /// Refuse a record of version 1 (the setting `REQUIRE_KEM`).
    require_kem: bool,
    /// A service from before suite 3: it asks for a `dh` and knows no `kem`.
    before_suite_3: bool,
    /// Somebody joins or leaves at every post: none is taken.
    never_still: bool,
    /// How many posts of messages came.
    posts: usize,
}

impl Service {
    fn new(room: &str, invite: &Invite) -> Service {
        Service {
            now: 1_760_000_000_000,
            seq: 0,
            room: room.to_string(),
            invite_key: invite.invite_key(),
            rev: 0,
            rows: BTreeMap::new(),
            keys: Vec::new(),
            envelopes: Vec::new(),
            messages: Vec::new(),
            advertised: None,
            enforce: ServiceLimits::default(),
            require_kem: true,
            before_suite_3: false,
            never_still: false,
            posts: 0,
        }
    }

    /// Everything the service keeps, as text: what an attacker with the database reads.
    fn dump(&self) -> String {
        format!("{:?}{:?}{:?}{:?}", self.rows, self.keys, self.envelopes, self.messages)
    }

    fn handle(&mut self, me: &Identity, call: &Call) -> (u16, String) {
        let mut caller = String::new();
        if call.signed {
            let headers = me.request_headers(call.method, &call.path, self.now, &call.body);
            let ts: u64 = headers[1].1.parse().unwrap();
            let input = crypto::request_input(call.method, &call.path, ts, &call.body);
            if !crypto::verify(&headers[0].1, &headers[2].1, &input) {
                return reply(401, json!({ "error": "bad_signature" }));
            }
            caller = headers[0].1.clone();
        }
        let parts: Vec<String> = call.path.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let limit = match parts.as_slice() {
            ["rooms", _, "keys"] => self.enforce.key_body_bytes,
            ["rooms", _, "messages"] => self.enforce.message_body_bytes,
            _ => self.enforce.body_bytes,
        };
        if call.body.len() > limit {
            return reply(413, json!({ "error": "body_too_large", "limit": limit }));
        }
        let body: Value = if call.body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&call.body).unwrap()
        };
        match (call.method, parts.as_slice()) {
            ("GET", ["rooms", _, "sync"]) => self.sync(&call.query),
            ("PUT", ["rooms", _, "members", device]) if *device == caller => self.put_member(device, &body),
            ("POST", ["rooms", _, "members", device, "admit"]) => self.admit(&caller, device, &body),
            ("POST", ["rooms", _, "keys"]) => self.post_key(&caller, &body),
            ("POST", ["rooms", _, "messages"]) => self.post_message(&caller, &body),
            _ => reply(403, json!({ "error": "not_your_record" })),
        }
    }

    fn put_member(&mut self, device: &str, body: &Value) -> (u16, String) {
        let kem = text_of(body, "kem").unwrap_or_default();
        let sig_pk = text_of(body, "sig_pk").unwrap_or_default();
        let dh = text_of(body, "dh").unwrap_or_default();
        if self.before_suite_3 && dh.is_empty() {
            return reply(400, json!({ "error": "invalid_dh", "message": "dh is an X25519 public key: 64 hex digits" }));
        }
        let sealed_name = text_of(body, "sealed_name");
        let name = text_of(body, "name");
        let ts = body["ts"].as_u64().unwrap();
        let sig = text_of(body, "sig").unwrap();
        let (input, bare, proof_text) = if kem.is_empty() {
            if self.require_kem {
                return reply(426, json!({ "error": "upgrade_required" }));
            }
            (
                crypto::member_input(&self.room, device, &dh, sealed_name.as_deref(), name.as_deref(), ts),
                sig.clone(),
                crypto::proof_input(&self.room, device, &dh),
            )
        } else {
            if !strong::is_kem(&kem) || !strong::is_sig_pk(device, &sig_pk) {
                return reply(400, json!({ "error": "bad_keys" }));
            }
            let bare = strong::split_sig(&sig).map(|(bare, _)| bare.to_string()).unwrap_or_default();
            (
                strong::member_input(&self.room, device, &kem, &sig_pk, sealed_name.as_deref(), name.as_deref(), ts),
                bare,
                strong::proof_input(&self.room, device, &kem, &sig_pk),
            )
        };
        // Access control: the Ed25519 part only.
        if !crypto::verify(device, &bare, &input) {
            return reply(401, json!({ "error": "bad_record_signature" }));
        }
        let existing = self.rows.get(device).cloned();
        if existing.as_ref().is_some_and(|e| ts <= e.body["ts"].as_u64().unwrap_or(0)) {
            return reply(409, json!({ "error": "stale_record" }));
        }
        let proof = text_of(body, "proof");
        if let Some(proof) = &proof {
            if !crypto::verify(&self.invite_key, proof, &proof_text) {
                return reply(403, json!({ "error": "bad_proof" }));
            }
        }
        let counted = self.rows.iter().filter(|(d, r)| d.as_str() != device && r.state != "left").count();
        if existing.as_ref().is_none_or(|e| e.state == "left") && counted >= self.enforce.members {
            return reply(409, json!({ "error": "room_full", "limit": self.enforce.members }));
        }
        let state = if proof.is_some() || existing.as_ref().is_some_and(|e| e.state == "member") {
            "member"
        } else {
            "knocking"
        };
        let kept = existing.filter(|e| e.state == "member" && state == "member");
        self.rows.insert(
            device.to_string(),
            Row {
                body: body.clone(),
                state: state.to_string(),
                admitted_by: kept.as_ref().and_then(|e| e.admitted_by.clone()),
                admission: kept.and_then(|e| e.admission),
            },
        );
        self.rev += 1;
        reply(200, json!({ "ok": true, "state": state, "members_rev": self.rev }))
    }

    fn admit(&mut self, caller: &str, device: &str, body: &Value) -> (u16, String) {
        let admitter_ok = self
            .rows
            .get(caller)
            .is_some_and(|m| m.state == "member" && m.body["proof"].is_string());
        if !admitter_ok {
            return reply(403, json!({ "error": "not_a_member" }));
        }
        let Some(knock) = self.rows.get(device).filter(|m| m.state == "knocking").cloned() else {
            return reply(409, json!({ "error": "not_knocking" }));
        };
        let admission = text_of(body, "admission").unwrap();
        let kem = text_of(&knock.body, "kem").unwrap_or_default();
        let (input, bare) = if kem.is_empty() {
            let dh = text_of(&knock.body, "dh").unwrap_or_default();
            (crypto::admit_input(&self.room, device, &dh), admission.clone())
        } else {
            let sig_pk = text_of(&knock.body, "sig_pk").unwrap_or_default();
            let bare = strong::split_sig(&admission).map(|(bare, _)| bare.to_string()).unwrap_or_default();
            (strong::admit_input(&self.room, device, &kem, &sig_pk), bare)
        };
        if !crypto::verify(caller, &bare, &input) {
            return reply(401, json!({ "error": "bad_admission" }));
        }
        let row = self.rows.get_mut(device).unwrap();
        row.state = String::from("member");
        row.admitted_by = Some(caller.to_string());
        row.admission = Some(admission);
        self.rev += 1;
        reply(200, json!({ "ok": true, "state": "member" }))
    }

    fn post_key(&mut self, caller: &str, body: &Value) -> (u16, String) {
        let Some(sender) = self.rows.get(caller).filter(|m| m.state == "member").cloned() else {
            return reply(403, json!({ "error": "not_a_member" }));
        };
        let key_id = text_of(body, "key_id").unwrap();
        let epoch = body["epoch"].as_u64().unwrap();
        let members: Vec<String> = body["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap().to_string())
            .collect();
        let sig = text_of(body, "sig").unwrap();
        let (input, bare) = if text_of(&sender.body, "kem").is_none_or(|k| k.is_empty()) {
            (crypto::key_input(&self.room, &key_id, epoch, &members), sig.clone())
        } else {
            let bare = strong::split_sig(&sig).map(|(bare, _)| bare.to_string()).unwrap_or_default();
            (strong::key_input(&self.room, &key_id, epoch, &members), bare)
        };
        if !crypto::verify(caller, &bare, &input) {
            return reply(401, json!({ "error": "bad_key_signature" }));
        }
        if members.len() > self.enforce.members {
            return reply(409, json!({ "error": "room_full", "limit": self.enforce.members }));
        }
        if members.iter().any(|m| !self.rows.contains_key(m)) {
            return reply(400, json!({ "error": "unknown_recipient" }));
        }
        if epoch > self.keys.iter().filter_map(|k| k["epoch"].as_u64()).max().unwrap_or(0) + 1000 {
            return reply(400, json!({ "error": "invalid_key" }));
        }
        for e in body["envelopes"].as_array().unwrap() {
            let sealed = text_of(e, "sealed").unwrap();
            if sealed.len() > limits::SEALED_CHARS {
                return reply(413, json!({ "error": "sealed_too_large", "limit": limits::SEALED_CHARS }));
            }
            self.seq += 1;
            self.envelopes
                .push((self.seq, key_id.clone(), text_of(e, "recipient").unwrap(), sealed));
        }
        let mut sorted = members;
        sorted.sort();
        self.keys.push(json!({
            "key_id": key_id, "epoch": epoch, "sender": caller, "members": sorted, "sig": sig,
        }));
        reply(201, json!({ "ok": true, "key_id": key_id, "epoch": epoch }))
    }

    fn post_message(&mut self, caller: &str, body: &Value) -> (u16, String) {
        self.posts += 1;
        let Some(sender) = self.rows.get(caller).filter(|m| m.state == "member").cloned() else {
            return reply(403, json!({ "error": "not_a_member" }));
        };
        let id = text_of(body, "id").unwrap();
        let key_id = text_of(body, "key_id").unwrap();
        let message = text_of(body, "body").unwrap();
        let sig = text_of(body, "sig").unwrap();
        let (input, bare) = if text_of(&sender.body, "kem").is_none_or(|k| k.is_empty()) {
            (crypto::message_input(&self.room, &id, &key_id, &message), sig.clone())
        } else {
            let bare = strong::split_sig(&sig).map(|(bare, _)| bare.to_string()).unwrap_or_default();
            (strong::message_input(&self.room, &id, &key_id, &message), bare)
        };
        if !crypto::verify(caller, &bare, &input) {
            return reply(401, json!({ "error": "bad_message_signature" }));
        }
        if let Some(there) = self.messages.iter().find(|m| m["id"] == json!(id)) {
            if there["sender"] != json!(caller) {
                return reply(409, json!({ "error": "id_taken" }));
            }
            return reply(200, json!({ "ok": true, "id": id, "seq": there["seq"], "key_id": there["key_id"], "duplicate": true }));
        }
        let Some(key) = self.keys.iter().find(|k| k["key_id"] == json!(key_id)) else {
            return reply(409, json!({ "error": "unknown_key" }));
        };
        let members = self.rows.iter().filter(|(_, row)| row.state == "member").map(|(device, _)| device.as_str()).collect();
        let has_key = key["members"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        if self.never_still || !takes(&members, &has_key, body) {
            return reply(409, json!({ "error": "members_changed" }));
        }
        self.seq += 1;
        self.messages.push(json!({
            "seq": self.seq, "id": id, "sender": caller, "key_id": key_id, "body": message, "sig": sig,
        }));
        reply(201, json!({ "ok": true, "id": id, "seq": self.seq }))
    }

    fn sync(&self, query: &str) -> (u16, String) {
        let q: BTreeMap<&str, &str> = query.split('&').filter_map(|kv| kv.split_once('=')).collect();
        let device = q["for"];
        let after: u64 = q.get("after").map_or(0, |v| v.parse().unwrap());
        let keys_after: u64 = q.get("keys_after").map_or(0, |v| v.parse().unwrap());
        let known: Option<u64> = q.get("members_rev").map(|v| v.parse().unwrap());
        let member_json = |device: &str, row: &Row| {
            let mut m = serde_json::Map::new();
            m.insert("device".into(), json!(device));
            for key in ["dh", "kem", "sig_pk", "sealed_name", "name", "ts", "sig", "proof"] {
                if let Some(v) = row.body.get(key).filter(|v| !v.is_null()) {
                    m.insert(key.into(), v.clone());
                }
            }
            m.insert("admitted_by".into(), json!(row.admitted_by));
            m.insert("admission".into(), json!(row.admission));
            m.insert("state".into(), json!(row.state));
            m.insert("joined".into(), json!("2026-10-08T00:00:00.000Z"));
            Value::Object(m)
        };
        let mut out = json!({
            "room": {
                "room": self.room, "code": "xq4-8kd-2nm", "link": format!("azlin://meet/{}", self.room),
                "invite_key": self.invite_key, "kind": "chat", "starts_at": null, "ends_at": null,
            },
            "now": self.now,
            "members_rev": self.rev,
            "message_rule": "key_for_members",
        });
        if let Some(limits) = &self.advertised {
            out["limits"] = limits.clone();
        }
        if known != Some(self.rev) {
            out["members"] = self
                .rows
                .iter()
                .filter(|(_, row)| row.state != "left")
                .map(|(d, row)| member_json(d, row))
                .collect();
            out["left"] = self
                .rows
                .iter()
                .filter(|(_, row)| row.state == "left")
                .map(|(d, row)| member_json(d, row))
                .collect();
        }
        let keys: Vec<Value> = self
            .envelopes
            .iter()
            .filter(|(seq, _, recipient, _)| recipient == device && *seq > keys_after)
            .filter_map(|(seq, key_id, _, sealed)| {
                let k = self.keys.iter().find(|k| k["key_id"] == json!(key_id))?;
                Some(json!({
                    "seq": seq, "key_id": key_id, "epoch": k["epoch"], "sender": k["sender"],
                    "members": k["members"], "sig": k["sig"], "sealed": sealed,
                }))
            })
            .collect();
        let keys_next = keys.last().and_then(|k| k["seq"].as_u64()).unwrap_or(keys_after);
        out["keys"] = Value::Array(keys);
        out["keys_next"] = json!(keys_next);
        out["epoch"] = json!(self.keys.iter().filter_map(|k| k["epoch"].as_u64()).max().unwrap_or(0));
        let messages: Vec<Value> = self
            .messages
            .iter()
            .filter(|m| m["seq"].as_u64().unwrap_or(0) > after)
            .cloned()
            .collect();
        let next = messages.last().and_then(|m| m["seq"].as_u64()).unwrap_or(after);
        out["messages"] = Value::Array(messages);
        out["next"] = json!(next);
        out["more"] = json!(false);
        reply(200, out)
    }
}

/// A device in one room.
struct Device {
    me: Identity,
    room: ChatRoom,
}

fn seed_of(first: u8) -> [u8; 32] {
    let mut seed = [0u8; 32];
    seed[0] = first;
    seed[31] = 0x5a;
    seed
}

/// A device of version 2.
fn device(first: u8, name: &str, room: &str, invite: Option<Invite>) -> Device {
    Device {
        me: Identity::from_seed_v2(seed_of(first)).unwrap(),
        room: ChatRoom::new("http://meet.test", room, "", RoomKind::Chat, invite, name),
    }
}

/// A device of version 1, as an older program made it.
fn old_device(first: u8, name: &str, room: &str, invite: Option<Invite>) -> Device {
    Device {
        me: Identity::from_seed(seed_of(first)),
        room: ChatRoom::new("http://meet.test", room, "", RoomKind::Chat, invite, name),
    }
}

/// Runs the device's requests against `service` until it has nothing more to say: all that
/// changed. The clock moves 50 ms a step.
fn settle(d: &mut Device, service: &mut Service) -> Changes {
    let mut all = Changes::default();
    let mut quiet = 0;
    let mut idle = 0;
    for _ in 0..120 {
        service.now += 50;
        let Some(call) = d.room.next_call(&d.me, service.now, 0) else {
            idle += 1;
            if idle > 10 {
                break;
            }
            continue;
        };
        idle = 0;
        let (status, body) = service.handle(&d.me, &call);
        let changes = d.room.on_answer(&d.me, &call.what, Some(status), &body, service.now);
        let calm = call.what == CallKind::Sync && changes == Changes::default();
        all.absorb(changes);
        quiet = if calm { quiet + 1 } else { 0 };
        if quiet >= 2 {
            break;
        }
    }
    all
}

fn room() -> (String, Invite) {
    let id = random_id().unwrap();
    let invite = Invite::generate(&id).unwrap();
    (id, invite)
}

fn texts(changes: &Changes) -> Vec<(String, String)> {
    changes.arrived.iter().map(|m| (m.name.clone(), m.text.clone())).collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

/// The argument `name` of the phrase `key` in `text`.
fn arg(text: &Text, key: &str, name: &str) -> String {
    match text.phrase(key).and_then(|p| p.get(name)) {
        Some(Arg::Str(s)) => s.clone(),
        other => panic!("{key} {name}: {other:?} in {text:?}"),
    }
}

/// Ada and Ben with the link, both members of `service`, each knowing the other.
fn ada_and_ben(service: &mut Service, id: &str, invite: &Invite) -> (Device, Device) {
    let mut ada = device(1, "Ada", id, Some(invite.clone()));
    let mut ben = device(2, "Ben", id, Some(invite.clone()));
    ada.room.join();
    settle(&mut ada, service);
    ben.room.join();
    settle(&mut ben, service);
    settle(&mut ada, service);
    assert_eq!(ada.room.state, Membership::Member);
    assert_eq!(ben.room.state, Membership::Member);
    (ada, ben)
}

#[test]
fn two_devices_of_version_2_seal_a_key_to_each_other_and_chat_and_the_service_holds_no_text() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut s, &id, &invite);
    // Each knows the other with the keys of suite 3 and the 256-bit code.
    let b = ada.room.member(ben.me.device()).unwrap().clone();
    assert_eq!(b.name, "Ben");
    assert!(b.dh.is_empty(), "no X25519 key in a record of version 2");
    assert_eq!((b.kem.as_str(), b.sig_pk.as_str()), (ben.me.kem(), ben.me.sig_pk()));
    assert_eq!(b.safety_code, ben.me.safety_code());
    assert_eq!(b.safety_code.len(), strong::SAFETY_CHARS + 12);
    assert_eq!(ben.room.member(ada.me.device()).unwrap().safety_code, ada.me.safety_code());

    ada.room.send(&ada.me, "Hello Ben, can you see me?", s.now).unwrap();
    let sent = settle(&mut ada, &mut s);
    assert!(
        sent.keys.iter().any(|k| k.made_here && k.epoch == 1 && k.members == 2),
        "{sent:?}"
    );
    let got = settle(&mut ben, &mut s);
    assert_eq!(texts(&got), vec![pair("Ada", "Hello Ben, can you see me?")]);
    assert_eq!(got.keys.len(), 1, "Ben took Ada's key");
    ben.room.send(&ben.me, "Yes, loud and clear.", s.now).unwrap();
    settle(&mut ben, &mut s);
    assert_eq!(texts(&settle(&mut ada, &mut s)), vec![pair("Ben", "Yes, loud and clear.")]);

    // The service holds one envelope of suite 3 for each member, and the records' sets.
    assert_eq!(s.envelopes.len(), 2);
    for (_, _, _, sealed) in &s.envelopes {
        assert!(strong::is_envelope(&decode_base64(sealed).unwrap()), "an envelope of azul-crypto");
        assert!(sealed.len() < limits::SEALED_CHARS, "within the limit of a sealed field");
    }
    for row in s.rows.values() {
        let sig = row.body["sig"].as_str().unwrap();
        let (bare, set) = strong::split_sig(sig).unwrap();
        assert_eq!(bare.len(), 128, "the Ed25519 signature in hex");
        assert!((6000..7000).contains(&set.len()), "a set of about 6,400 characters, not {}", set.len());
        assert!(row.body["name"].is_null() && row.body["sealed_name"].is_string(), "names are sealed");
        assert!(row.body["dh"].is_null(), "no X25519 key");
    }
    for m in &s.messages {
        assert!(strong::split_sig(m["sig"].as_str().unwrap()).is_some());
    }
    let dump = s.dump();
    assert!(!dump.contains("Hello Ben") && !dump.contains("loud and clear"));
    assert_eq!(ada.room.unreadable() + ben.room.unreadable(), 0);
}

#[test]
fn a_knock_of_version_2_is_let_in_with_a_signature_set_and_then_holds_the_link() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let mut ada = device(1, "Ada", &id, Some(invite.clone()));
    ada.room.join();
    settle(&mut ada, &mut s);
    let mut cleo = device(3, "Cleo", &id, None);
    cleo.room.join();
    settle(&mut cleo, &mut s);
    assert_eq!(cleo.room.state, Membership::Knocking);
    let seen = settle(&mut ada, &mut s);
    assert_eq!(seen.knocking.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), vec!["Cleo"]);
    let knock = ada.room.knocks().next().unwrap().clone();
    assert_eq!(knock.safety_code, cleo.me.safety_code(), "Ada compares Cleo's 256-bit code first");
    ada.room.admit(&knock.device);
    let admitted = settle(&mut ada, &mut s);
    assert!(admitted.keys.iter().any(|k| k.made_here && k.members == 2), "{admitted:?}");
    let admission = s.rows[cleo.me.device()].admission.clone().unwrap();
    assert!(strong::split_sig(&admission).is_some(), "the admission is a composite signature");
    let let_in = settle(&mut cleo, &mut s);
    assert!(let_in.admitted, "{let_in:?}");
    assert_eq!(cleo.room.state, Membership::Member);
    assert_eq!(cleo.room.link("azlin://meet/"), format!("azlin://meet/{id}#{}", invite.secret()));
    assert_eq!(cleo.room.member(ada.me.device()).map(|m| m.name.as_str()), Some("Ada"));
    settle(&mut ada, &mut s);
    ada.room.send(&ada.me, "Hi Cleo", s.now).unwrap();
    settle(&mut ada, &mut s);
    assert_eq!(texts(&settle(&mut cleo, &mut s)), vec![pair("Ada", "Hi Cleo")]);
}

#[test]
fn a_member_of_version_1_is_known_to_a_device_of_version_2_but_is_no_member_and_gets_no_copy() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.require_kem = false;
    let mut ada = device(1, "Ada", &id, Some(invite.clone()));
    let mut old = old_device(7, "Olga", &id, Some(invite.clone()));
    ada.room.join();
    settle(&mut ada, &mut s);
    old.room.join();
    settle(&mut old, &mut s);
    assert_eq!(old.room.state, Membership::Member, "the service took its record of version 1");
    settle(&mut ada, &mut s);
    assert!(ada.room.member(old.me.device()).is_none(), "not a member for a device of version 2");
    assert_eq!(ada.room.members().count(), 1);
    ada.room.send(&ada.me, "Only for version 2", s.now).unwrap();
    let sent = settle(&mut ada, &mut s);
    assert!(sent.keys.iter().any(|k| k.made_here && k.members == 1), "sealed to Ada alone: {sent:?}");
    assert!(s.envelopes.iter().all(|(_, _, to, _)| to == ada.me.device()), "no copy for Olga");
    // The device of version 1 does not read the records of version 2 as members either.
    settle(&mut old, &mut s);
    assert_eq!(old.room.members().count(), 1);
    assert!(old.room.member(ada.me.device()).is_none());
    assert!(texts(&settle(&mut old, &mut s)).is_empty());
}

#[test]
fn a_service_that_requires_keys_of_suite_3_refuses_a_device_of_version_1_with_its_own_answer() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let mut old = old_device(7, "Olga", &id, Some(invite.clone()));
    old.room.join();
    let changes = settle(&mut old, &mut s);
    assert_ne!(old.room.state, Membership::Member);
    assert!(s.rows.is_empty(), "nothing was taken");
    assert!(changes.problem.is_some(), "the person is told: {changes:?}");
}

#[test]
fn a_record_with_a_bad_set_with_the_bare_part_only_or_with_the_keys_of_version_1_is_not_read_as_a_member() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let mut ada = device(1, "Ada", &id, Some(invite.clone()));
    let mut ben = device(2, "Ben", &id, Some(invite.clone()));
    ada.room.join();
    settle(&mut ada, &mut s);
    ben.room.join();
    settle(&mut ben, &mut s);
    let ben_id = ben.me.device().to_string();
    let good = s.rows[&ben_id].clone();

    // The set altered, the bare part intact: the service would take it, a device does not.
    let sig = good.body["sig"].as_str().unwrap().to_string();
    let (bare, set) = strong::split_sig(&sig).unwrap();
    let mut altered = set.as_bytes().to_vec();
    altered[100] = if altered[100] == b'A' { b'B' } else { b'A' };
    s.rows.get_mut(&ben_id).unwrap().body["sig"] = json!(format!("{bare}.{}", String::from_utf8(altered).unwrap()));
    s.rev += 1;
    settle(&mut ada, &mut s);
    assert!(ada.room.member(&ben_id).is_none(), "an altered set");

    // The bare part alone, as a record of version 1 signs: a downgrade.
    s.rows.get_mut(&ben_id).unwrap().body["sig"] = json!(bare);
    s.rev += 1;
    settle(&mut ada, &mut s);
    assert!(ada.room.member(&ben_id).is_none(), "a bare signature on a record with keys of suite 3");

    // The record as it was: read again.
    s.rows.insert(ben_id.clone(), good);
    s.rev += 1;
    settle(&mut ada, &mut s);
    assert!(ada.room.member(&ben_id).is_some(), "the control: the good record is a member");
}

#[test]
fn a_device_keeps_the_keys_it_first_showed_and_a_record_that_drops_them_or_swaps_one_is_refused() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut s, &id, &invite);
    let cleo = device(3, "Cleo", &id, None);
    let ben_id = ben.me.device().to_string();
    // A newer record of Ben's own: a new name. It is taken.
    ben.room.set_name("Benjamin");
    settle(&mut ben, &mut s);
    settle(&mut ada, &mut s);
    assert_eq!(ada.room.member(&ben_id).unwrap().name, "Benjamin");

    // The same device with another KEM key, signed by its own keys (its keys are the device).
    let ts = s.rows[&ben_id].body["ts"].as_u64().unwrap() + 1000;
    let sealed = invite.seal_name(&ben_id, "Ben").unwrap();
    let text = strong::member_input(&id, &ben_id, cleo.me.kem(), ben.me.sig_pk(), Some(sealed.as_str()), None, ts);
    let before = s.rows[&ben_id].clone();
    let mut swapped = before.clone();
    swapped.body = json!({
        "kem": cleo.me.kem(), "sig_pk": ben.me.sig_pk(), "sealed_name": sealed, "name": null, "ts": ts,
        "sig": ben.me.sign_text(&text),
        "proof": invite.proof_v2(&ben_id, cleo.me.kem(), ben.me.sig_pk()),
        "wire": WIRE_VERSION_V2,
    });
    s.rows.insert(ben_id.clone(), swapped);
    s.rev += 1;
    settle(&mut ada, &mut s);
    let kept = ada.room.member(&ben_id).map(|m| (m.kem.clone(), m.name.clone()));
    assert_eq!(
        kept,
        None,
        "the swapped record is refused, and the member it replaces is not listed any more"
    );

    // A record of version 1 for the same device: no keys of suite 3 where it showed them.
    let dh_text = crypto::member_input(&id, &ben_id, ben.me.dh(), Some(sealed.as_str()), None, ts + 1000);
    let mut downgraded = before;
    downgraded.body = json!({
        "dh": ben.me.dh(), "sealed_name": sealed, "name": null, "ts": ts + 1000,
        "sig": ben.me.sign(&dh_text), "proof": invite.proof(&ben_id, ben.me.dh()), "wire": WIRE_VERSION,
    });
    s.rows.insert(ben_id.clone(), downgraded);
    s.rev += 1;
    settle(&mut ada, &mut s);
    assert!(ada.room.member(&ben_id).is_none(), "a record without the keys is not followed");
}

#[test]
fn a_message_with_an_altered_set_is_not_listed_and_is_counted_unreadable() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut s, &id, &invite);
    ada.room.send(&ada.me, "The truth", s.now).unwrap();
    settle(&mut ada, &mut s);
    let sig = s.messages[0]["sig"].as_str().unwrap().to_string();
    let (bare, set) = strong::split_sig(&sig).unwrap();
    let mut altered = set.as_bytes().to_vec();
    altered[200] = if altered[200] == b'A' { b'B' } else { b'A' };
    s.messages[0]["sig"] = json!(format!("{bare}.{}", String::from_utf8(altered).unwrap()));
    let got = settle(&mut ben, &mut s);
    assert!(texts(&got).is_empty(), "{got:?}");
    assert_eq!(ben.room.unreadable(), 1);
    // The bare part alone does not do either.
    s.messages[0]["sig"] = json!(bare);
    let mut ben2 = device(2, "Ben", &id, Some(invite.clone()));
    ben2.room.join();
    let got = settle(&mut ben2, &mut s);
    assert!(texts(&got).is_empty(), "{got:?}");
}

#[test]
fn a_room_past_the_member_limit_names_the_limit_when_the_service_refuses_and_when_a_key_would_not_go() {
    // The service holds the room to two members.
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.enforce.members = 2;
    let (ada, _ben) = ada_and_ben(&mut s, &id, &invite);
    let mut cleo = device(3, "Cleo", &id, Some(invite.clone()));
    cleo.room.join();
    let refused = settle(&mut cleo, &mut s);
    assert_eq!(cleo.room.state, Membership::Closed);
    let problem = refused.problem.expect("a notice");
    assert_eq!(arg(&problem, "azmeet-room-full-limit", "limit"), "2");
    assert_eq!(ada.room.members().count(), 2);

    // The service takes three records but says in its room view that it allows two: a device
    // makes no key for three, and says so with both numbers.
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.advertised = Some(json!({ "members": 2 }));
    let (mut ada, mut ben) = ada_and_ben(&mut s, &id, &invite);
    let mut cleo = device(3, "Cleo", &id, Some(invite.clone()));
    cleo.room.join();
    settle(&mut cleo, &mut s);
    settle(&mut ben, &mut s);
    settle(&mut ada, &mut s);
    assert_eq!(ada.room.members().count(), 3);
    ada.room.send(&ada.me, "Three of us", s.now).unwrap();
    let blocked = settle(&mut ada, &mut s);
    let problem = blocked.problem.expect("a notice");
    assert_eq!(arg(&problem, "azmeet-room-too-many-members", "members"), "3");
    assert_eq!(arg(&problem, "azmeet-room-too-many-members", "limit"), "2");
    assert!(ada.room.key_blocked);
    assert!(s.keys.is_empty(), "no key was made, no sealing work was done");

    // The service raises its number: the key is made at once.
    s.advertised = Some(json!({ "members": 3 }));
    s.enforce.members = 3;
    let sent = settle(&mut ada, &mut s);
    assert!(!ada.room.key_blocked);
    assert!(sent.keys.iter().any(|k| k.made_here && k.members == 3), "{sent:?}");
    assert_eq!(texts(&settle(&mut cleo, &mut s)), vec![pair("Ada", "Three of us")]);
}

#[test]
fn a_request_over_a_limit_is_not_sent_when_the_room_view_names_it_and_a_refusal_names_it_when_not() {
    // A message body limit in the room view: the message is not sent, the notice names both numbers.
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.advertised = Some(json!({ "message_body_bytes": 4000 }));
    s.enforce.message_body_bytes = 4000;
    let (mut ada, _ben) = ada_and_ben(&mut s, &id, &invite);
    assert_eq!(ada.room.limits.message_body_bytes, 4000, "taken from the room view");
    ada.room.send(&ada.me, "Too big for this service", s.now).unwrap();
    let held = settle(&mut ada, &mut s);
    let problem = held.problem.expect("a notice");
    assert_eq!(arg(&problem, "azmeet-request-too-large", "limit"), "4000");
    assert!(arg(&problem, "azmeet-request-too-large", "size").parse::<usize>().unwrap() > 4000);
    assert!(s.messages.is_empty(), "nothing was sent");
    assert!(ada.room.messages().is_empty(), "and it is not listed as sent");

    // The service says nothing of its limits and holds messages to 4000: it refuses, with the number.
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.enforce.message_body_bytes = 4000;
    let (mut ada, _ben) = ada_and_ben(&mut s, &id, &invite);
    ada.room.send(&ada.me, "Too big for this service", s.now).unwrap();
    let refused = settle(&mut ada, &mut s);
    let problem = refused.problem.expect("a notice");
    assert_eq!(arg(&problem, "azmeet-request-too-large-service", "limit"), "4000");
    assert!(s.messages.is_empty());
    assert!(ada.room.messages().is_empty(), "it is dropped, as after a 413 before");

    // The key upload: the estimate is over the number the room view names, so no key is sealed.
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let tight = limits::key_body_bytes(2, strong::base64_chars(1800)) - 1;
    s.advertised = Some(json!({ "key_body_bytes": tight }));
    let (mut ada, _ben) = ada_and_ben(&mut s, &id, &invite);
    ada.room.send(&ada.me, "No key fits", s.now).unwrap();
    let blocked = settle(&mut ada, &mut s);
    let problem = blocked.problem.expect("a notice");
    assert_eq!(arg(&problem, "azmeet-request-too-large", "limit"), tight.to_string());
    assert!(s.keys.is_empty());

    // And a service that holds key uploads to 9,000 bytes without saying so refuses the upload
    // (two copies of 2,400 characters and the set are about 11.8 KB).
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.enforce.key_body_bytes = 9000;
    let (mut ada, _ben) = ada_and_ben(&mut s, &id, &invite);
    ada.room.send(&ada.me, "No key fits", s.now).unwrap();
    let refused = settle(&mut ada, &mut s);
    let problem = refused.problem.expect("a notice");
    assert_eq!(arg(&problem, "azmeet-request-too-large-service", "limit"), "9000");
    assert!(s.keys.is_empty());
}

#[test]
fn the_limits_of_a_service_are_the_defaults_until_its_room_view_names_others() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    let mut ada = device(1, "Ada", &id, Some(invite.clone()));
    assert_eq!(ada.room.limits, ServiceLimits::default());
    assert_eq!(ada.room.limits.members, 100);
    assert_eq!(ada.room.limits.key_body_bytes, 1024 * 1024);
    ada.room.join();
    settle(&mut ada, &mut s);
    assert_eq!(ada.room.limits, ServiceLimits::default(), "a view without limits changes none");
    s.advertised = Some(json!({ "members": 250, "key_body_bytes": 2_000_000, "unknown": 5, "body_bytes": 0 }));
    settle(&mut ada, &mut s);
    assert_eq!(ada.room.limits.members, 250);
    assert_eq!(ada.room.limits.key_body_bytes, 2_000_000);
    assert_eq!(ada.room.limits.body_bytes, ServiceLimits::default().body_bytes, "0 is no limit");
    assert_eq!(ada.room.limits.message_body_bytes, ServiceLimits::default().message_body_bytes);
}

#[test]
fn a_service_from_before_suite_3_closes_the_room_with_a_notice_that_says_it_is_too_old() {
    let (id, invite) = room();
    let mut s = Service::new(&id, &invite);
    s.before_suite_3 = true;
    let mut ada = device(1, "Ada", &id, Some(invite.clone()));
    ada.room.join();
    let refused = settle(&mut ada, &mut s);
    assert_eq!(ada.room.state, Membership::Closed, "asking again would not change it");
    assert_eq!(refused.problem.expect("a notice").keys(), vec!["azmeet-service-too-old"]);
    assert!(s.rows.is_empty());
}

/// The part of the one request for all rooms (`crate::watch`) that answers `d`: the service gives the same as to the room's own.
fn watched(d: &Device, service: &Service) -> Value {
    let seen = d.room.seen();
    let rev = seen.members_rev.map(|rev| format!("&members_rev={rev}")).unwrap_or_default();
    let (status, body) = service.sync(&format!("for={}&after={}&keys_after={}{rev}", d.me.device(), seen.after, seen.keys_after));
    assert_eq!(status, 200);
    serde_json::from_str(&body).unwrap()
}

#[test]
fn a_room_reads_from_the_one_request_what_it_reads_alone() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "first", service.now);
    settle(&mut ada, &mut service);
    assert!(ben.room.is_watchable());

    // Ben writes at the same moment: his own request is on its way when the answer comes.
    let before = ben.room.seen();
    ben.room.send(&ben.me, "mine", service.now);
    let call = ben.room.next_call(&ben.me, service.now, WATCHED).unwrap();
    let changes = ben.room.on_watched(&ben.me, 200, Some(watched(&ben, &service)), service.now);
    assert_eq!(changes.arrived.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["first"]);
    assert_ne!(ben.room.seen(), before);
    let (status, body) = service.handle(&ben.me, &call);
    ben.room.on_answer(&ben.me, &call.what, Some(status), &body, service.now);
    settle(&mut ben, &mut service);
    let texts = |d: &Device| d.room.messages().iter().map(|m| m.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&ben), ["first", "mine"]);

    // The same news a second time (an older request that was replaced is answered too) change nothing.
    let answer = watched(&ada, &service);
    assert_eq!(ada.room.on_watched(&ada.me, 200, Some(answer.clone()), service.now).arrived.len(), 1);
    assert!(ada.room.on_watched(&ada.me, 200, Some(answer), service.now).arrived.is_empty());
    assert_eq!(texts(&ada), ["first", "mine"]);

    // No entry is no news. An entry that cannot be read makes the room ask for itself. A room that has ended is closed.
    assert_eq!(ben.room.on_watched(&ben.me, 200, None, service.now), Changes::default());
    assert_eq!(ben.room.next_call(&ben.me, service.now, WATCHED).map(|c| c.what), None);
    ben.room.on_watched(&ben.me, 200, Some(json!({ "room": 5 })), service.now);
    assert_eq!(ben.room.next_call(&ben.me, service.now, WATCHED).unwrap().what, CallKind::Sync);
    ben.room.on_watched(&ben.me, 404, None, service.now);
    assert_eq!(ben.room.state, Membership::Closed);
    assert!(!ben.room.is_watchable());
}

#[test]
fn a_record_without_a_key_is_given_up_after_three_quiet_answers() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let mut ada = device(1, "Ada", &id, Some(invite.clone()));
    ada.room.join();
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "before Ben came", service.now);
    settle(&mut ada, &mut service);
    let mut ben = device(2, "Ben", &id, Some(invite));
    ben.room.join();
    let call = ben.room.next_call(&ben.me, service.now, WATCHED).unwrap();
    let (status, body) = service.handle(&ben.me, &call);
    ben.room.on_answer(&ben.me, &call.what, Some(status), &body, service.now);
    ben.room.on_watched(&ben.me, 200, Some(watched(&ben, &service)), service.now);
    assert!(ben.room.reads_again(), "the record waits for its key");
    // Ben's app has nothing of it on its disk, so the service must keep it.
    ben.room.mark_stored();
    assert_eq!(ben.room.stored(), service.messages[0]["seq"].as_u64().unwrap() - 1);
    let shown: Vec<bool> = (0..3).map(|_| ben.room.on_watched(&ben.me, 200, None, service.now).shown).collect();
    assert!(shown.iter().all(|s| !s), "that it was there is not told: {shown:?}");
    assert_eq!(ben.room.unopened(), Unopened::default());
    assert!(!ben.room.reads_again());
    assert_eq!(ben.room.before_join(), 1);
    ben.room.mark_stored();
    assert_eq!(ben.room.stored(), ben.room.seen().after);
}

/// Hands what `from` wrote over a connection to `to`, and the word that it arrived back.
fn hand_over(from: &mut Device, to: &mut Device) {
    for record in from.room.peer_records(&from.me) {
        let id = record.id.clone();
        to.room.take_record(&to.me, record);
        assert!(to.room.holds(&id, from.me.device()));
        from.room.confirm(&from.me, to.me.device(), &[id]);
    }
}

fn linked(devices: &[&Device]) -> BTreeSet<String> {
    devices.iter().map(|d| d.me.device().to_string()).collect()
}

#[test]
fn a_message_every_member_confirms_never_reaches_the_service() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    let sent = ada.room.send(&ada.me, "just us", service.now).unwrap();
    assert!(ada.room.is_sending(&sent), "nobody has it yet");
    hand_over(&mut ada, &mut ben);
    assert!(!ada.room.is_sending(&sent));
    settle(&mut ada, &mut service);
    assert_eq!(service.messages.len(), 1, "only the first one");
    assert_eq!(ben.room.messages().last().unwrap().text, "just us");
}

#[test]
fn a_connection_that_dies_in_the_middle_loses_nothing() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    ada.room.peer_records(&ada.me);
    // The record goes out, the connection looks alive (a phone that fell asleep), and no word comes back.
    let sent = ada.room.send(&ada.me, "are you there", service.now).unwrap();
    assert_eq!(ada.room.peer_records(&ada.me).len(), 1);
    let start = service.now;
    assert_eq!(ada.room.next_call(&ada.me, start, WATCHED).map(|c| c.what), None);
    assert_eq!(ada.room.next_call(&ada.me, start + crate::delivery::CONFIRM_MS - 1, WATCHED).map(|c| c.what), None);
    assert!(ada.room.is_sending(&sent), "a crash now keeps it as unsent");
    service.now = start + crate::delivery::CONFIRM_MS;
    let call = ada.room.next_call(&ada.me, service.now, WATCHED).unwrap();
    assert!(matches!(call.what, CallKind::PostMessage(_)));
    let (status, body) = service.handle(&ada.me, &call);
    ada.room.on_answer(&ada.me, &call.what, Some(status), &body, service.now);
    assert!(!ada.room.is_sending(&sent));
    settle(&mut ben, &mut service);
    assert_eq!(ben.room.messages().iter().filter(|m| m.text == "are you there").count(), 1);
}

#[test]
fn a_member_who_is_away_gets_it_from_the_service_and_nobody_gets_it_twice() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    cleo.room.join();
    settle(&mut cleo, &mut service);
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "a key first", service.now);
    for d in [&mut ada, &mut ben, &mut cleo] {
        settle(d, &mut service);
    }
    // Cleo is offline: the service gets the message at once, Ben has it over the connection.
    ada.room.set_linked(linked(&[&ben]));
    ada.room.send(&ada.me, "for all three", service.now);
    hand_over(&mut ada, &mut ben);
    let call = ada.room.next_call(&ada.me, service.now, WATCHED).unwrap();
    assert!(matches!(call.what, CallKind::PostMessage(_)), "without a wait");
    let (status, body) = service.handle(&ada.me, &call);
    ada.room.on_answer(&ada.me, &call.what, Some(status), &body, service.now);
    // Ada goes, Cleo comes: the two were never online together.
    settle(&mut cleo, &mut service);
    settle(&mut ben, &mut service);
    for d in [&ben, &cleo] {
        assert_eq!(d.room.messages().iter().filter(|m| m.text == "for all three").count(), 1);
    }
    // Cleo answers while nobody else is there.
    cleo.room.set_linked(BTreeSet::new());
    cleo.room.send(&cleo.me, "I am late", service.now);
    settle(&mut cleo, &mut service);
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.messages().last().unwrap().text, "I am late");
}

#[test]
fn a_record_the_service_must_keep_does_not_wait_behind_one_that_waits_for_its_word() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    let first = ada.room.send(&ada.me, "first", service.now).unwrap();
    let second = ada.room.send(&ada.me, "second", service.now).unwrap();
    ada.room.peer_records(&ada.me);
    ada.room.next_call(&ada.me, service.now, WATCHED);
    // The second is confirmed, the first is not: it alone goes to the service.
    ada.room.confirm(&ada.me, ben.me.device(), &[second.id.clone()]);
    assert!(!ada.room.is_sending(&second) && ada.room.is_sending(&first));
    let call = ada.room.next_call(&ada.me, service.now + crate::delivery::CONFIRM_MS, WATCHED).unwrap();
    assert_eq!(call.what, CallKind::PostMessage(first.id.clone()));
}

/// Ada, Ben and Cleo with a key for the three, and a message of Ada's whose id Cleo puts on a text of its own.
fn a_copied_id() -> (Service, Device, Device, Device, RoomMessage) {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    cleo.room.join();
    settle(&mut cleo, &mut service);
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "a key first", service.now);
    for d in [&mut ada, &mut ben, &mut cleo] {
        settle(d, &mut service);
    }
    cleo.room.peer_records(&cleo.me);
    let real = ada.room.send(&ada.me, "the real one", service.now).unwrap();
    assert!(cleo.room.requeue(&real.id, Entry::message("a copy", None, service.now)));
    // An app that does not ask the service first, as it should.
    cleo.room.maybe_there.clear();
    (service, ada, ben, cleo, real)
}

#[test]
fn a_member_who_copies_the_id_of_a_message_does_not_hide_it() {
    let (mut service, mut ada, mut ben, mut cleo, real) = a_copied_id();
    for record in cleo.room.peer_records(&cleo.me) {
        assert!(ben.room.take_record(&ben.me, record).1);
    }
    assert!(!ben.room.holds(&real.id, ada.me.device()), "Ben does not say that he has Ada's");
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    assert!(ben.room.holds(&real.id, ada.me.device()));
    let texts: Vec<&str> = ben.room.messages().iter().map(|m| m.text.as_str()).collect();
    assert!(texts.contains(&"a copy") && texts.contains(&"the real one"), "{texts:?}");
    let count = ben.room.messages().len();
    for record in ada.room.peer_records(&ada.me) {
        assert!(!ben.room.take_record(&ben.me, record).1, "listed once");
    }
    assert_eq!(ben.room.messages().len(), count);
}

#[test]
fn a_message_whose_id_is_taken_at_the_service_stays_unsent_and_does_not_hold_up_the_next() {
    let (mut service, mut ada, mut ben, mut cleo, real) = a_copied_id();
    settle(&mut cleo, &mut service);
    ada.room.set_linked(BTreeSet::new());
    let next = ada.room.send(&ada.me, "the next one", service.now).unwrap();
    settle(&mut ada, &mut service);
    assert!(ada.room.is_sending(&real), "the service has somebody else's");
    assert!(!ada.room.is_sending(&next));
    // The members get it directly, and say so.
    let record = ada.room.peer_records(&ada.me).into_iter().find(|r| r.id == real.id).unwrap();
    for d in [&mut ben, &mut cleo] {
        d.room.take_record(&d.me, record.clone());
        assert!(d.room.holds(&real.id, ada.me.device()));
        ada.room.confirm(&ada.me, d.me.device(), &[real.id.clone()]);
    }
    assert!(!ada.room.is_sending(&real));
}

/// The names of what the service had: also of a message that a connection had brought, and never the one of a copy under the same id.
#[test]
fn what_the_service_brought_is_named_by_its_id_and_its_sender() {
    let (mut service, mut ada, mut ben, mut cleo, real) = a_copied_id();
    ben.room.take_brought();
    for record in cleo.room.peer_records(&cleo.me) {
        ben.room.take_record(&ben.me, record);
    }
    let name = record_name(&real.id, ada.me.device());
    assert!(!ben.room.has(&name), "Cleo's copy is not Ada's message");
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    assert!(ben.room.has(&name));
    let brought = ben.room.take_brought();
    assert!(brought.new && brought.names.contains(&name));
    assert_eq!(ben.room.take_brought(), Brought::default(), "said once");
}

/// Two members hand a newcomer the same old message, and hand it over again with their next connection: it is one message.
#[test]
fn a_message_from_before_this_device_joined_is_counted_once_whoever_brings_it() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "before Cleo", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    cleo.room.join();
    // The service has forgotten the message: every member of then had it.
    service.messages.clear();
    settle(&mut cleo, &mut service);
    let have = cleo.room.have();
    for round in 0..3 {
        for from in [&ada, &ben] {
            for record in from.room.missing_for(&have) {
                cleo.room.take_record(&cleo.me, record);
            }
        }
        assert_eq!(cleo.room.reads_again(), round == 0, "it waits for its key once");
        for _ in 0..4 {
            cleo.room.on_watched(&cleo.me, 200, None, service.now);
        }
        assert_eq!(cleo.room.before_join(), 1);
    }
}

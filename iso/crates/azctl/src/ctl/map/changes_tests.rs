//! Nothing in a map changes without a line for the operator. The sample is the golden map of libs/cluster-map,
//! in which every field is in use; the test walks through its text, so a field that a later release adds is
//! changed here too without a new test.

use std::collections::BTreeSet;

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{Rule, VoterCount};
use serde_json::{json, Value};

use super::*;
use crate::ctl::map::{plan_doc, Draft};

const T0: i64 = 1_760_000_000;

fn sample() -> Value {
    let text = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../libs/cluster-map/golden/map-2.json"
    ));
    let whole: Value = serde_json::from_str(text).unwrap();
    whole["map"].clone()
}

fn read(map: &Value) -> Option<ClusterMap> {
    serde_json::from_value(map.clone()).ok()
}

fn words(old: &ClusterMap, new: &ClusterMap) -> Vec<String> {
    changes(Some(old), new)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// Where each value and each list of a map stands, as JSON pointers: `/servers/0/name`.
fn places(value: &Value, at: &str, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (name, inner) in fields {
                places(inner, &format!("{at}/{name}"), found);
            }
        }
        Value::Array(list) => {
            found.push(at.to_string());
            for (i, inner) in list.iter().enumerate() {
                places(inner, &format!("{at}/{i}"), found);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            found.push(at.to_string());
        }
    }
}

/// Other values for one place. Not each of them is one that the map can have there: a key with another
/// length does not read, and then the next one is tried.
fn others(value: &Value) -> Vec<Value> {
    match value {
        Value::Null => vec![json!(T0 + 7)],
        Value::Bool(b) => vec![json!(!b)],
        Value::Number(n) => {
            let n = n.as_i64().unwrap();
            vec![json!(n + 1), json!(n + 2), json!(n - 1), Value::Null]
        }
        Value::String(s) => {
            // a state of a server, one of a disk, a kind of an account, and a longer name
            let words = ["removed", "draining", "family"];
            let mut all: Vec<Value> = words.iter().map(|word| json!(word)).collect();
            all.push(json!(format!("{s}x")));
            // one digit of a name, a key or a port: the first one, and the last one alone
            let mut chars: Vec<char> = s.chars().collect();
            if let (Some(first), Some(last)) = (chars.first().copied(), chars.last().copied()) {
                let other = |is: char, a: char, b: char| if is == a { b } else { a };
                let end = chars.len() - 1;
                chars[0] = other(first, 'a', 'b');
                all.push(json!(chars.iter().collect::<String>()));
                chars[0] = first;
                chars[end] = other(last, '2', '3');
                all.push(json!(chars.iter().collect::<String>()));
            }
            all
        }
        Value::Array(list) => {
            let shorter = list.split_last().map(|(_, rest)| json!(rest));
            let turned: Vec<Value> = list.iter().rev().cloned().collect();
            shorter.into_iter().chain([json!(turned)]).collect()
        }
        Value::Object(_) => vec![],
    }
}

/// The operator signs what the plan shows him, and every server does what he signed. So each value of the
/// map is changed alone, there and back: the plan has a line each time, and the line says which way it goes.
#[test]
fn every_field_of_the_map_that_changes_has_a_line_in_the_plan() {
    let sample = sample();
    let old = read(&sample).expect("the golden map");
    assert_eq!(words(&old, &old), Vec::<String>::new());

    let mut all = Vec::new();
    places(&sample, "", &mut all);
    let (mut silent, mut fixed) = (BTreeSet::new(), BTreeSet::new());
    for place in &all {
        let mut tried = 0;
        for other in others(sample.pointer(place).unwrap()) {
            let mut map = sample.clone();
            *map.pointer_mut(place).unwrap() = other.clone();
            let Some(new) = read(&map).filter(|new| *new != old) else {
                continue;
            };
            tried += 1;
            let (there, back) = (words(&old, &new), words(&new, &old));
            if there.is_empty() && back.is_empty() {
                silent.insert(place.as_str());
                continue;
            }
            let order = [Change::Order.to_string()];
            assert!(
                !there.is_empty() && !back.is_empty() && (there != back || there == order),
                "{place} to {other} says {there:?}, and back {back:?}"
            );
        }
        if tried == 0 {
            fixed.insert(place.as_str());
        }
    }
    // they are others in every map; the plan's first line has the number
    assert_eq!(silent, BTreeSet::from(["/created_at", "/epoch", "/prev"]));
    // no map reads with another shape of the class that every chunk is in
    assert_eq!(
        fixed,
        BTreeSet::from(["/classes/0/k", "/classes/0/m", "/classes/0/name"])
    );
}

/// A draft that adds a disk and beside it gives the cluster another payments key, another identity key and a
/// server of somebody else: the plan shows each of them with what tells it apart.
#[test]
fn a_plan_names_the_new_keys_beside_a_new_disk() {
    let published = read(&sample()).expect("the golden map");
    let mut next = Draft::on(&published, T0);
    let strange = fixture::map_key(1);
    let key = strange.public();
    next.map.disks.push(fixture::disk(3, 1));
    next.map.payments.push(PaymentsKey {
        key: key.clone(),
        from: T0,
        until: None,
    });
    next.map.groups[0].until = Some(T0 + 60);
    next.map.groups.push(GroupKey {
        group: 0,
        key: key.clone(),
        from: T0,
        until: None,
    });
    let server = fixture::server(3, 1);
    next.map.servers.push(server.clone());

    let plan = plan_doc(Some(&published), &next, &[], 0, 1).changes;
    let name = short(&key.signer_id().to_string());
    let has = |parts: &[&str]| {
        assert!(
            plan.iter().any(|l| parts.iter().all(|p| l.contains(p))),
            "{parts:?} in one line of {plan:?}"
        );
    };
    has(&["disk 3 on s1", "joins as in"]);
    has(&["a new payments key", &name, "2025-10-09T08:53:20Z"]);
    has(&["a new identity key of metadata group 0", &name]);
    has(&["identity key", "until 2025-10-09T08:54:20Z"]);
    has(&[
        "server s3 joins in dc1",
        &server.sign_pubkey,
        &server.link.to_string()[..16],
        &server.seal.to_string()[..16],
        "10.0.0.3:9001",
    ]);
}

/// Two servers with one name are told apart by their numbers, or a line about one could mean the other.
#[test]
fn servers_with_the_same_name_have_their_numbers_in_the_lines() {
    let published = read(&sample()).expect("the golden map");
    let mut new = published.clone();
    new.servers[1].name = "s1".into();
    new.voters = VoterCount::Three;
    let lines = words(&published, &new);
    assert!(
        lines.contains(&"2 servers vote from now on: s1 (1), s1 (2)".to_string()),
        "{lines:?}"
    );
    // two of three: the line about who votes does not say how many shall
    assert!(
        lines.contains(&"the cluster: its number of votes changes from 1 to 3".to_string()),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"server s1 (2): its name changes from s2 to s1".to_string()),
        "{lines:?}"
    );
}

/// Three servers, and 2 of them have to say that they hold a file. When two are drained, only one can say it. A map that still asked for
/// two would be refused, so azctl works the number out again and shows the change in the plan.
#[test]
fn a_plan_with_drained_servers_asks_for_fewer_receipts() {
    let mut published = fixture::grid(1, 3, 1, Rule::THREE_SERVERS, fixture::even);
    published.receipts_needed = published.receipts_by_rule();
    assert_eq!(published.receipts_needed, 2);
    let mut next = Draft::on(&published, T0);
    for disk in &mut next.map.disks[..2] {
        disk.state = DiskState::Draining;
    }
    assert!(next.map.validate().is_err(), "two receipts, and one server");
    let plan = plan_doc(Some(&published), &next, &[], 0, 1);
    let shown = |line: &String| line.contains("servers that confirm a file");
    assert!(plan.changes.iter().any(shown), "{:?}", plan.changes);
    assert!(
        !plan.error.is_some_and(|why| why.contains("receipts")),
        "the plan is not refused for it"
    );
}

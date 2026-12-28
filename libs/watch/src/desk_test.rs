use super::*;
use crate::{
    help::{alert, id, keys, Net, NET, NOW},
    item::{Item, Items, Kind},
    signed::Body,
};

fn say(desk: &Desk, from: &Id, question: &Question, now: u64) -> Reply {
    serde_json::from_slice(&desk.answer(from, &serde_json::to_vec(question).unwrap(), now)).unwrap()
}

fn beat(net: &Net, number: u64, at_ms: u64) -> Question {
    let beat = Beat { server: id(&net.one).to_string(), network: NET.into(), boot: 1, number, at_ms, baseline: None, alerts: 0, version: String::new() };
    Question::Beat { signed: Signed::sign(&beat, &net.one).unwrap() }
}

fn refused(why: NotTaken) -> Reply {
    Reply::Refused { why }
}

fn owned<T: Body>(net: &Net, body: &T) -> Signed {
    Signed::sign(body, &net.owner).unwrap()
}

#[test]
fn a_sign_of_life_is_not_taken_from_another_server_or_again() {
    let (net, one) = (Net::new(), beat(&Net::new(), 1, NOW));
    let desk = net.desk_two();
    let first = beat(&net, 1, NOW);
    assert_eq!(say(&desk, &id(&net.two), &first, NOW), refused(NotTaken::OtherServer), "handed on");
    assert_eq!(say(&desk, &id(&net.one), &one, NOW), refused(NotTaken::OtherServer), "of a stranger");
    assert_eq!(say(&desk, &id(&net.one), &first, NOW), Reply::Taken);
    assert_eq!(say(&desk, &id(&net.one), &first, NOW + 1), refused(NotTaken::Old), "again");
    assert_eq!(desk.last_beat(&id(&net.one).to_string()).unwrap().0, NOW);
}

#[test]
fn an_alert_of_a_member_is_kept_whoever_brings_it() {
    let net = Net::new();
    let desk = net.desk_two();
    let question = Question::Alert { signed: Signed::sign(&alert(&net.one, 1, What::Ends), &net.one).unwrap() };
    assert_eq!(say(&desk, &id(&net.two), &question, NOW), Reply::Taken);
    assert_eq!(say(&desk, &id(&net.one), &question, NOW + 9), Reply::Taken);
    let kept = desk.alerts();
    assert_eq!((kept.len(), kept[0].came_ms), (1, NOW));
    assert!(rings(&kept[0]));
    desk.see(&kept[0].id).unwrap();
    assert!(!rings(&desk.alerts()[0]));
}

#[test]
fn an_alert_of_a_stranger_or_in_the_name_of_another_is_refused() {
    let net = Net::new();
    let (desk, stranger) = (net.desk_two(), keys().1);
    let foreign = Signed::sign(&alert(&stranger, 1, What::Ends), &stranger).unwrap();
    assert_eq!(desk.take_alert(&foreign, NOW), Err(NotTaken::NotAMember));
    let forged = Signed::sign(&alert(&net.one, 1, What::Ends), &net.two).unwrap();
    assert_eq!(desk.take_alert(&forged, NOW), Err(NotTaken::OtherServer));
}

#[test]
fn the_state_goes_to_the_owner_only() {
    let net = Net::new();
    let desk = net.desk_one();
    let ask = |server: String, at_ms| Ask { server, network: NET.into(), at_ms };
    let own = id(&net.one).to_string();
    let by_server = Signed::sign(&ask(own.clone(), NOW), &net.two).unwrap();
    assert_eq!(say(&desk, &id(&net.two), &Question::State { signed: by_server }, NOW), refused(NotTaken::NotSigned));
    let other = owned(&net, &ask(id(&net.two).to_string(), NOW));
    assert_eq!(say(&desk, &id(&net.two), &Question::State { signed: other }, NOW), refused(NotTaken::OtherServer));
    let right = owned(&net, &ask(own, NOW));
    assert_eq!(say(&desk, &id(&net.two), &Question::State { signed: right.clone() }, NOW + 400_000), refused(NotTaken::Time));
    assert_eq!(say(&desk, &id(&net.two), &Question::State { signed: right.clone() }, NOW), Reply::NoWatch);
    let state = State { at_ms: NOW, is_whole: true, items: Items::default() };
    write_json(&desk.own_folder().join("state.json"), &state).unwrap();
    assert_eq!(say(&desk, &id(&net.two), &Question::State { signed: right }, NOW), Reply::State { state });
}

fn baseline(net: &Net, serial: u64, items: Items) -> Baseline {
    Baseline { server: id(&net.one).to_string(), network: NET.into(), serial, at_ms: NOW, items }
}

#[test]
fn an_older_baseline_does_not_come_back() {
    let net = Net::new();
    let desk = net.desk_one();
    let mut items = Items::default();
    items.put(Item::new(Kind::Port, "tcp 1"), crate::item::Mark::Open { by: 0 });
    assert_eq!(desk.take_baseline(&owned(&net, &baseline(&net, 5, items.clone()))).unwrap().serial, 5);
    assert_eq!(desk.take_baseline(&owned(&net, &baseline(&net, 4, Items::default()))), Err(NotTaken::Old));
    assert_eq!(desk.take_baseline(&owned(&net, &baseline(&net, 5, Items::default()))), Err(NotTaken::Old));
    let forged = Signed::sign(&baseline(&net, 9, Items::default()), &net.one).unwrap();
    assert_eq!(desk.take_baseline(&forged), Err(NotTaken::NotSigned));
    assert_eq!(desk.baseline(desk.own()).unwrap().items, items);
    // whoever writes the file himself has no signature
    write_json(&desk.baseline_file(desk.own()), &forged).unwrap();
    assert_eq!(desk.baseline(desk.own()), None);
}

#[test]
fn an_announced_change_ends_and_is_short() {
    let net = Net::new();
    let desk = net.desk_one();
    let expected = |from_ms, until_ms| Expected { server: id(&net.one).to_string(), network: NET.into(), number: from_ms, from_ms, until_ms, items: Vec::new() };
    assert_eq!(desk.take_expected(&owned(&net, &expected(NOW, NOW + MOST_AHEAD_MS + 1)), NOW), Err(NotTaken::Time));
    assert_eq!(desk.take_expected(&owned(&net, &expected(NOW + 1, NOW)), NOW), Err(NotTaken::Time));
    assert_eq!(desk.take_expected(&owned(&net, &expected(NOW, NOW + 60_000)), NOW), Ok(()));
    assert_eq!(desk.expected(NOW).len(), 1);
    assert_eq!(desk.expected(NOW + 60_001).len(), 0);
}

#[test]
fn a_flood_of_one_server_takes_out_its_own_light_ones() {
    let net = Net::new();
    let desk = net.desk_two();
    // files with the right names stand for alerts here: signing hundreds of them says nothing more
    let light = Signed::sign(&alert(&net.one, 1, What::SignIn { user: "a".into(), has_shell: true }), &net.one).unwrap();
    let heavy = Signed::sign(&alert(&net.one, 2, What::Ends), &net.one).unwrap();
    let begin = crate::cut(&id(&net.one).to_string(), 12).to_string();
    for number in 0..MOST_ALERTS {
        let signed = if number == 7 { light.clone() } else { heavy.clone() };
        write_json(&desk.folder.join(format!("alerts/{begin}-1-{number}.json")), &Came { came_ms: NOW, signed }).unwrap();
    }
    let new = Signed::sign(&alert(&net.one, 900, What::Ends), &net.one).unwrap();
    let name = desk.take_alert(&new, NOW).unwrap();
    assert!(desk.alert(&name).is_some());
    assert!(desk.alert(&format!("{begin}-1-7")).is_none());
    assert_eq!(desk.alerts().len(), MOST_ALERTS);
}

#[test]
fn a_name_from_outside_never_leaves_the_folder() {
    let desk = Net::new().desk_one();
    for name in ["../own/state", "", "a/b", "a.json", &"a".repeat(200)] {
        assert!(desk.alert(name).is_none() && desk.last_beat(name).is_none() && desk.baseline(name).is_none());
    }
}

#[test]
fn rubbish_is_answered() {
    let net = Net::new();
    let desk = net.desk_one();
    let reply: Reply = serde_json::from_slice(&desk.answer(&id(&net.two), b"\xff{", NOW)).unwrap();
    assert_eq!(reply, refused(NotTaken::Malformed));
    let reply: Reply = serde_json::from_slice(&desk.answer(&id(&net.two), br#"{"t":"new-word"}"#, NOW)).unwrap();
    assert_eq!(reply, Reply::NotKnown);
}

#[test]
fn missing_alerts_are_counted_by_the_start_of_the_watch() {
    let net = Net::new();
    let (desk, own) = (net.desk_two(), id(&net.one).to_string());
    desk.take_alert(&Signed::sign(&alert(&net.one, 2, What::Ends), &net.one).unwrap(), NOW).unwrap();
    assert_eq!(desk.missing(&own, 0xabc, 2), 1);
    assert_eq!(desk.missing(&own, 0xabd, 2), 2);
}

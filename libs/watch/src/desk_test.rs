use super::*;
use crate::{
    alert::{Cause, Origin, Wall},
    help::{alert, id, keys, Net, NET, NOW},
    item::{Item, Items, Kind, Mark},
    signed::{Body, Comes, Start},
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
    desk.see(&kept[0]).unwrap();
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
    let state = State { at_ms: NOW, is_whole: true, items: Items::default(), left_out: Vec::new() };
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
    let expected = |from_ms, until_ms| Expected { server: id(&net.one).to_string(), network: NET.into(), number: from_ms, from_ms, until_ms, items: Vec::new(), start: Start::Again };
    assert_eq!(desk.take_expected(&owned(&net, &expected(NOW, NOW + MOST_AHEAD_MS + 1)), NOW), Err(NotTaken::Time));
    assert_eq!(desk.take_expected(&owned(&net, &expected(NOW + 1, NOW)), NOW), Err(NotTaken::Time));
    assert_eq!(desk.take_expected(&owned(&net, &expected(NOW, NOW + 60_000)), NOW), Ok(()));
    assert_eq!(desk.expected(NOW).len(), 1);
    assert_eq!(desk.expected(NOW + 60_001).len(), 0);
}

/// The announcement of an install ends with the install. Fails when a copy of it, given once more, opens the rest of its quarter of an hour again.
#[test]
fn an_announcement_that_is_over_explains_nothing_new_and_does_not_begin_again() {
    let net = Net::new();
    let desk = net.desk_one();
    let own = id(&net.one).to_string();
    let expected = |items: Vec<(Item, Comes)>| owned(&net, &Expected { server: own.clone(), network: NET.into(), number: NOW, from_ms: NOW, until_ms: NOW + 900_000, items, start: Start::Again });
    let over = |server: &str, network: &str, number: u64| Over { server: server.into(), network: network.into(), number };
    let first = expected(Vec::new());
    desk.take_expected(&first, NOW).unwrap();
    assert_eq!(desk.take_over(&Signed::sign(&over(&own, NET, NOW), &net.one).unwrap(), NOW), Err(NotTaken::NotSigned), "the server ends nothing itself");
    assert_eq!(desk.take_over(&owned(&net, &over("other", NET, NOW)), NOW), Err(NotTaken::OtherServer));
    assert_eq!(desk.take_over(&owned(&net, &over(&own, "other", NOW)), NOW), Err(NotTaken::OtherNetwork));
    assert_eq!(desk.take_over(&owned(&net, &over(&own, NET, NOW + 1)), NOW), Ok(()), "there is none with this number");
    assert_eq!(desk.expected(NOW + 899_000).len(), 1);

    let done = owned(&net, &over(&own, NET, NOW));
    assert_eq!(desk.take_over(&done, NOW + 5_000), Ok(()));
    // what the install did last is not looked at yet
    assert_eq!(desk.expected(NOW + 5_000 + STILL_SEEN_MS).len(), 1);
    let after = NOW + 5_001 + STILL_SEEN_MS;
    assert_eq!(desk.expected(after).len(), 0);
    assert_eq!(desk.take_expected(&first, after), Ok(()), "a repeated question is answered as before");
    assert_eq!(desk.take_over(&done, after), Ok(()));
    assert_eq!(desk.expected(after).len(), 0);
    let evil = expected(vec![(Item::new(Kind::Program, "/usr/bin/x"), Comes::Before)]);
    assert_eq!(desk.take_expected(&evil, after), Err(NotTaken::Old), "another one under the same number");
}

#[test]
fn a_flood_of_one_server_leaves_its_first_alerts_and_those_of_the_others() {
    let net = Net::new();
    let (desk, one) = (net.desk_two(), id(&net.one).to_string());
    let take = |keys: &azul_crypto::sig::SigningKeys, number: u64| desk.take_alert(&Signed::sign(&alert(keys, number, What::Ends), keys).unwrap(), NOW + number).unwrap();
    let (first, other) = (take(&net.one, 1), take(&net.two, 1));
    // the record is filled up by hand: to sign hundreds of alerts shows the same and takes long
    let mut numbers = desk.numbers(&one);
    let (room, weight) = (Room::of(&What::Ends), What::Ends.weight());
    while numbers.take(Short { at: At { boot: 0xabc, number: numbers.were_here(0xabc, 1_000) + 1 }, room, weight, came_ms: NOW, line: None, maker: String::new() }, &|_| false).0 == How::Kept {}
    write_json(&desk.numbers_file(&one), &numbers).unwrap();
    let late = take(&net.one, 900);
    assert_eq!((late.how, desk.alert(&late.name)), (How::Counted, None));
    assert_eq!(take(&net.one, 900).how, How::Before, "it is counted once");
    assert!(desk.alert(&first.name).is_some() && desk.alert(&other.name).is_some());
    assert_eq!(desk.more(), [(one, More { count: 2, since_ms: NOW, weight })]);
    // the last open alert of the server is seen, and the count goes with it
    desk.see(&desk.alert(&first.name).unwrap()).unwrap();
    assert_eq!(desk.more().len(), 1, "others are still open");
    assert_eq!(desk.see_all().unwrap(), (1, 2));
    assert_eq!((desk.more(), desk.see_all().unwrap()), (vec![], (0, 0)));
}

#[test]
fn ordinary_sign_ins_of_an_account_from_one_address_are_one_alert_with_a_number() {
    let net = Net::new();
    let desk = net.desk_two();
    let take = |number: u64, address: &str| {
        let what = What::SignIn { user: "felix".into(), has_shell: true, from: Origin::Address { address: address.into() } };
        let alert = Alert { at_ms: NOW + number * 60_000, ..alert(&net.one, number, what) };
        desk.take_alert(&Signed::sign(&alert, &net.one).unwrap(), NOW + number * 60_000).unwrap()
    };
    let stranger = take(1, "203.0.113.5");
    for number in 2..=4 {
        assert_eq!(take(number, "198.51.100.7").how, How::Kept);
    }
    let alerts = desk.alerts();
    let lines: Vec<String> = alerts.iter().map(|kept| kept.line.as_ref().unwrap().words()).collect();
    assert_eq!(lines, ["3x, 2027-01-15 08:02 UTC - 2027-01-15 08:04 UTC", "1x, 2027-01-15 08:01 UTC - 2027-01-15 08:01 UTC"]);
    assert_eq!((alerts[1].id.as_str(), desk.alert(&alerts[0].id).unwrap().line), (stranger.name.as_str(), alerts[0].line.clone()));
    assert_eq!(desk.more(), vec![], "each of them is in its line");
    // without the file of the numbers each alert that is here begins its line again
    fs::remove_file(desk.numbers_file(&id(&net.one).to_string())).unwrap();
    assert_eq!(take(5, "198.51.100.7").how, How::Kept);
    assert_eq!(desk.alerts()[0].line.as_ref().map(|line| line.times), Some(2));
}

/// Somebody who broke out of an app makes 600 alerts on purpose and does the real thing after them.
#[test]
fn what_an_app_can_cause_600_times_does_not_hide_what_comes_after_it() {
    let refused = |_| What::Refused { wall: Wall::Runner, count: 1 };
    let opened = |port| What::Added { item: Item::new(Kind::Port, format!("tcp 0.0.0.0:{port}")), is: Mark::Open { by: 990 }, cause: Cause::NotSaid };
    let child = |number| What::Child { service: "azrun".into(), program: format!("x{number}"), process: 7 };
    let floods: [&dyn Fn(u16) -> What; 3] = [&refused, &opened, &child];
    let file = |digest: &str| Mark::File { digest: digest.into(), mode: 0o644, owner: 0 };
    let unit = What::Changed { item: Item::new(Kind::Service, "/etc/systemd/system/web.service"), was: file("a"), is: file("b"), cause: Cause::NotSaid };
    let sign_in = What::SignIn { user: "web".into(), has_shell: false, from: Origin::NotKnown };
    let net = Net::new();
    let (desk, one) = (net.desk_two(), id(&net.one).to_string());
    // the record is filled by hand: to sign 1800 alerts shows the same and takes long
    let (mut numbers, mut number) = (desk.numbers(&one), 0);
    for flood in floods {
        let mut is_kept = |name: &u16| {
            let what = flood(*name);
            number += 1;
            numbers.take(Short { at: At { boot: 0xabc, number }, room: Room::of(&what), weight: what.weight(), came_ms: NOW, line: None, maker: what.maker() }, &|_| false).0 == How::Kept
        };
        assert_eq!((1..=600).filter(|name| is_kept(name)).count(), Room::of(&flood(1)).places());
    }
    write_json(&desk.numbers_file(&one), &numbers).unwrap();
    for (number, what) in (2_000..).zip([sign_in, unit]) {
        let took = desk.take_alert(&Signed::sign(&alert(&net.one, number, what), &net.one).unwrap(), NOW + 1).unwrap();
        assert_eq!(took.how, How::Kept);
        assert!(rings(&desk.alert(&took.name).unwrap()));
    }
}

#[test]
fn an_alert_that_made_room_is_known_when_somebody_brings_it_again() {
    let net = Net::new();
    let desk = net.desk_two();
    let sign = |number| Signed::sign(&alert(&net.one, number, What::Ends), &net.one).unwrap();
    let took = desk.take_alert(&sign(1), NOW).unwrap();
    fs::remove_file(desk.alert_file(&took.name)).unwrap();
    assert_eq!(desk.take_alert(&sign(1), NOW + 9), Ok(Took { name: took.name, how: How::Before }));
    assert_eq!(desk.alerts(), vec![]);
    // one that comes behind a higher number for the first time rings, and says that it is late
    desk.take_alert(&sign(5), NOW).unwrap();
    let late = desk.take_alert(&sign(3), NOW).unwrap();
    let kept = desk.alert(&late.name).unwrap();
    assert!(kept.order == Order::Late && rings(&kept));
}

#[test]
fn a_record_of_the_numbers_that_cannot_be_read_is_made_from_the_alerts() {
    let net = Net::new();
    let (desk, one) = (net.desk_two(), id(&net.one).to_string());
    let sign = |number| Signed::sign(&alert(&net.one, number, What::Ends), &net.one).unwrap();
    for number in [1, 2] {
        desk.take_alert(&sign(number), NOW + number).unwrap();
    }
    let before = desk.numbers(&one);
    fs::write(desk.numbers_file(&one), b"{").unwrap();
    assert_eq!(desk.numbers(&one), before);
    assert_eq!(desk.take_alert(&sign(2), NOW + 5).unwrap().how, How::Before);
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
    let name = desk.alert_ids().remove(0);
    fs::remove_file(desk.alert_file(&name)).unwrap();
    assert_eq!(desk.missing(&own, 0xabc, 2), 1, "one that made room was here");
}

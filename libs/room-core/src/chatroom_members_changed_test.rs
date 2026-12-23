//! The service takes a message only under a key for the members of that moment. What the devices do with a refusal, with a post nobody
//! answered, and with a listed device whose record does not pass their check.

use super::*;

/// `d` joins `service` with its link and reads the room.
fn enter(d: &mut Device, service: &mut Service) {
    d.room.join();
    settle(d, service);
    assert_eq!(d.room.state, Membership::Member);
}

/// The second half of the record of `device` is altered: the service cannot tell, every app can.
fn break_the_second_half(service: &mut Service, device: &str) {
    let row = service.rows.get_mut(device).unwrap();
    let sig = row.body["sig"].as_str().unwrap().to_string();
    let (bare, set) = strong::split_sig(&sig).unwrap();
    let mut altered = set.as_bytes().to_vec();
    altered[100] = if altered[100] == b'A' { b'B' } else { b'A' };
    row.body["sig"] = json!(format!("{bare}.{}", String::from_utf8(altered).unwrap()));
    service.rev += 1;
}

/// The members of the key message `at` of the log is sealed with.
fn readers(service: &Service, at: usize) -> BTreeSet<String> {
    let key = service.keys.iter().find(|k| k["key_id"] == service.messages[at]["key_id"]).unwrap();
    key["members"].as_array().unwrap().iter().map(|m| m.as_str().unwrap().to_string()).collect()
}

/// `d` posts its next message: it arrives, and the answer does not.
fn post_without_an_answer(d: &mut Device, service: &mut Service) {
    let call = d.room.next_call(&d.me, service.now, WATCHED).unwrap();
    assert!(matches!(call.what, CallKind::PostMessage(_)), "{:?}", call.what);
    assert_eq!(service.handle(&d.me, &call).0, 201);
    d.room.on_answer(&d.me, &call.what, None, "", service.now);
}

fn says(d: &Device, text: &str) -> usize {
    d.room.messages().iter().filter(|m| m.text == text).count()
}

#[test]
fn a_message_written_before_the_newcomer_was_seen_is_readable_for_it_once_the_service_takes_it() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "before Cleo", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    // Cleo joins, and Ada's device has not heard of it.
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    let sent = ada.room.send(&ada.me, "who is there", service.now).unwrap();
    settle(&mut ada, &mut service);
    assert_eq!(service.messages.len(), 2, "one record for one message");
    assert_eq!(service.messages[1]["id"], json!(sent.id));
    assert_eq!(readers(&service, 1), linked(&[&ada, &ben, &cleo]));
    assert_eq!(readers(&service, 0), linked(&[&ada, &ben]), "what was in the log is as it was");
    for _ in 0..4 {
        settle(&mut cleo, &mut service);
    }
    settle(&mut ben, &mut service);
    assert_eq!((says(&cleo, "who is there"), says(&cleo, "before Cleo")), (1, 0));
    assert_eq!(cleo.room.unopened(), Unopened::default(), "and not a word of the older one");
    assert_eq!(cleo.room.own_record(), OwnRecord::Fine);
    assert_eq!(says(&ben, "who is there"), 1);
}

#[test]
fn a_member_who_left_meanwhile_has_no_key_of_the_message() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    service.rows.get_mut(ben.me.device()).unwrap().state = String::from("left");
    service.rev += 1;
    ada.room.send(&ada.me, "without Ben", service.now);
    settle(&mut ada, &mut service);
    assert_eq!(service.messages.len(), 2);
    assert_eq!(readers(&service, 1), linked(&[&ada]));
}

/// The answer is lost, the message is in the log, and somebody joins: what was written before stays closed for the newcomer, from the
/// service and from the writer.
#[test]
fn a_post_nobody_answered_goes_again_as_it_was_and_opens_for_nobody_new() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    let sent = ada.room.send(&ada.me, "just the two of us", service.now).unwrap();
    post_without_an_answer(&mut ada, &mut service);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    ada.room.set_linked(linked(&[&ben, &cleo]));
    service.now += 5000;
    settle(&mut ada, &mut service);
    assert_eq!(service.messages.iter().filter(|m| m["id"] == json!(sent.id)).count(), 1);
    assert_eq!(readers(&service, 1), linked(&[&ada, &ben]));
    for record in ada.room.peer_records(&ada.me) {
        cleo.room.take_record(&cleo.me, record);
    }
    for record in ada.room.missing_for(&cleo.room.have()) {
        cleo.room.take_record(&cleo.me, record);
    }
    settle(&mut cleo, &mut service);
    assert_eq!(says(&cleo, "just the two of us"), 0);
}

#[test]
fn after_a_restart_the_service_is_asked_before_anybody_gets_another_copy() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    let sent = ada.room.send_entry(&ada.me, Entry::message("just the two of us", None, 0), service.now).unwrap();
    post_without_an_answer(&mut ada, &mut service);
    let mut cleo = device(3, "Cleo", &id, Some(invite.clone()));
    enter(&mut cleo, &mut service);
    // Ada's app starts again: what it knows is that the message was not confirmed.
    service.now += 5000;
    let mut again = device(1, "Ada", &id, Some(invite));
    enter(&mut again, &mut service);
    again.room.set_linked(linked(&[&ben, &cleo]));
    again.room.send(&again.me, "a key for three", service.now);
    settle(&mut again, &mut service);
    assert!(again.room.requeue(&sent.id, sent.entry.clone()));
    let handed: Vec<String> = again.room.peer_records(&again.me).into_iter().map(|r| r.id).collect();
    assert!(!handed.contains(&sent.id), "the service has not said yet whether it has it");
    settle(&mut again, &mut service);
    assert!(!again.room.is_waiting(&sent.id));
    assert_eq!(readers(&service, 1), linked(&[&ada, &ben]), "the record of the log stays");
    assert_eq!(service.messages.iter().filter(|m| m["id"] == json!(sent.id)).count(), 1);
    assert!(again.room.peer_records(&again.me).iter().all(|r| r.id != sent.id), "and there is no other");
}

/// The service deletes what every member has. A message that was there is not posted as a new one, which would open it for a newcomer.
#[test]
fn a_message_seen_in_the_log_is_not_posted_again() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    let sent = ada.room.send(&ada.me, "read and gone", service.now).unwrap();
    post_without_an_answer(&mut ada, &mut service);
    assert!(ada.room.is_waiting(&sent.id));
    let read = watched(&ada, &service);
    ada.room.on_watched(&ada.me, 200, Some(read), service.now);
    assert_eq!(ada.room.standing(&sent.id), Standing::Sent);
    service.messages.clear();
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    service.now += 5000;
    settle(&mut ada, &mut service);
    assert!(service.messages.is_empty());
}

#[test]
fn devices_with_a_broken_second_half_stop_nobody_get_no_key_and_are_named() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    for (n, seeds) in [(1, 10..11), (20, 11..30)] {
        for seed in seeds {
            let mut mallory = device(seed, "Mallory", &id, Some(invite.clone()));
            enter(&mut mallory, &mut service);
            break_the_second_half(&mut service, mallory.me.device());
        }
        let text = format!("with {n} of them");
        ada.room.send(&ada.me, &text, service.now);
        settle(&mut ada, &mut service);
        assert_eq!(readers(&service, service.messages.len() - 1), linked(&[&ada, &ben]));
        assert_eq!(ada.room.not_accepted().count(), n);
        assert!(ada.room.not_accepted().all(|r| r.why == NotAccepted::BadSignature && r.name == "Mallory"));
        assert!(ada.room.members().all(|m| m.name != "Mallory"));
        settle(&mut ben, &mut service);
        assert_eq!(says(&ben, &text), 1);
    }
}

#[test]
fn a_message_stands_as_not_sent_after_five_tries_and_goes_when_the_person_says_so() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    service.never_still = true;
    let (before, keys) = (service.posts, service.keys.len());
    let sent = ada.room.send(&ada.me, "hold still", service.now).unwrap();
    for _ in 0..10 {
        service.now += 10_000;
        settle(&mut ada, &mut service);
    }
    assert_eq!(service.posts - before, 5);
    assert_eq!(service.keys.len(), keys, "the same members: the same key");
    assert_eq!(ada.room.standing(&sent.id), Standing::NotSent(NotSent::MembersKeepChanging));
    assert!(ada.room.is_waiting(&sent.id), "kept on the disk");
    assert_eq!(says(&ada, "hold still"), 1);
    service.never_still = false;
    // The next message is not held up by it.
    ada.room.send(&ada.me, "the next one", service.now);
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.standing(&sent.id), Standing::NotSent(NotSent::MembersKeepChanging));
    assert_eq!(ada.room.lines().iter().map(|l| l.way_out).collect::<Vec<_>>(), [Some(WayOut::SendAgain)]);
    ada.room.take(WayOut::SendAgain);
    assert!(ada.room.lines().is_empty());
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.standing(&sent.id), Standing::Sent);
    settle(&mut ben, &mut service);
    assert_eq!((says(&ben, "hold still"), says(&ben, "the next one")), (1, 1));
}

#[test]
fn a_device_whose_own_record_is_broken_says_so_posts_nothing_and_registers_again() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    break_the_second_half(&mut service, ada.me.device());
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.own_record(), OwnRecord::NotAccepted(NotAccepted::BadSignature));
    assert_eq!(ada.room.not_accepted().count(), 0, "it does not name itself");
    let sent = ada.room.send(&ada.me, "can you hear me", service.now).unwrap();
    settle(&mut ada, &mut service);
    assert_eq!((service.posts, ada.room.standing(&sent.id)), (0, Standing::OnItsWay));
    assert_eq!(ada.room.lines().iter().map(|l| l.way_out).collect::<Vec<_>>(), [Some(WayOut::RegisterAgain)]);
    ada.room.take(WayOut::RegisterAgain);
    service.now += 1000;
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.own_record(), OwnRecord::Fine);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    assert_eq!(says(&ben, "can you hear me"), 1);
}

#[test]
fn a_member_that_another_one_leaves_out_finds_out_and_can_register_again() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    settle(&mut ben, &mut service);
    // Ada's device takes Ben's record for one from before he left.
    let ts = service.rows[ben.me.device()].body["ts"].as_u64().unwrap();
    ada.room.departed.insert(ben.me.device().to_string(), ts);
    service.rev += 1;
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "without Ben", service.now);
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.not_accepted().next().map(|r| r.why), Some(NotAccepted::OldRecord));
    for _ in 0..4 {
        settle(&mut ben, &mut service);
    }
    assert_eq!(says(&ben, "without Ben"), 0);
    assert_eq!(ben.room.own_record(), OwnRecord::LeftOut);
    ben.room.take(WayOut::RegisterAgain);
    assert_eq!(ben.room.own_record(), OwnRecord::Fine);
    service.now += 1000;
    settle(&mut ben, &mut service);
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.not_accepted().count(), 0);
    ada.room.send(&ada.me, "there you are", service.now);
    settle(&mut ada, &mut service);
    for _ in 0..4 {
        settle(&mut ben, &mut service);
    }
    assert_eq!((says(&ben, "there you are"), ben.room.own_record()), (1, OwnRecord::Fine));
}

/// Ben hands Cleo a message of Ada that was sealed before Ada's device had seen Cleo. Then the service's copy comes, sealed for all.
#[test]
fn a_record_on_its_way_is_counted_until_its_readable_copy_comes_and_history_is_not() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "old", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    for _ in 0..4 {
        settle(&mut cleo, &mut service);
    }
    ada.room.set_linked(linked(&[&ben]));
    let sent = ada.room.send(&ada.me, "new", service.now).unwrap();
    for record in ada.room.peer_records(&ada.me).into_iter().filter(|r| r.id == sent.id) {
        assert_eq!(record.handed, Handed::New);
        ben.room.take_record(&ben.me, record.clone());
        ada.room.confirm(&ada.me, ben.me.device(), &[record.id.clone()]);
        assert!(cleo.room.take_record(&cleo.me, record).1);
    }
    cleo.room.on_watched(&cleo.me, 200, None, service.now);
    assert_eq!(cleo.room.unopened(), Unopened { on_their_way: 1, damaged: 0 });
    // What Ben holds from before is history.
    let mut dora = device(4, "Dora", &id, ada.room.invite().cloned());
    enter(&mut dora, &mut service);
    for record in ben.room.missing_for(&dora.room.have()) {
        assert_eq!(record.handed, Handed::History);
        dora.room.take_record(&dora.me, record);
    }
    dora.room.on_watched(&dora.me, 200, None, service.now);
    assert_eq!(dora.room.unopened(), Unopened::default());
}

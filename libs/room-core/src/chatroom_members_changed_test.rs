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

/// `d` posts its next message, and the service answers 409.
fn post_and_be_refused(d: &mut Device, service: &mut Service) {
    let call = d.room.next_call(&d.me, service.now, WATCHED).unwrap();
    assert!(matches!(call.what, CallKind::PostMessage(_)), "{:?}", call.what);
    let (status, body) = service.handle(&d.me, &call);
    assert_eq!((status, body.contains("members_changed")), (409, true), "{body}");
    d.room.on_answer(&d.me, &call.what, Some(status), &body, service.now);
}

/// `device` is no member any more, and nobody was told.
fn remove(service: &mut Service, device: &str) {
    service.rows.get_mut(device).unwrap().state = String::from("left");
    service.rev += 1;
}

/// Ada, Ben and Cleo in one room, with a key for the three.
fn three(service: &mut Service, id: &str, invite: &Invite) -> (Device, Device, Device) {
    let (mut ada, mut ben) = ada_and_ben(service, id, invite);
    let mut cleo = device(3, "Cleo", id, Some(invite.clone()));
    enter(&mut cleo, service);
    settle(&mut ada, service);
    ada.room.send(&ada.me, "a key for three", service.now);
    for d in [&mut ada, &mut ben, &mut cleo] {
        settle(d, service);
    }
    (ada, ben, cleo)
}

fn way_outs(d: &Device) -> Vec<Option<WayOut>> {
    d.room.lines().iter().map(|l| l.way_out).collect()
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
    remove(&mut service, ben.me.device());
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
    let handed = ada.room.peer_records(&ada.me);
    assert!(handed.iter().any(|r| r.id == sent.id));
    for record in handed.into_iter().filter(|r| r.id == sent.id) {
        assert_eq!(record.handed, Handed::History, "Cleo is not told that it is there");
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
    assert_eq!(ben.room.left_out_by.keys().map(|d| ben.room.shown_name(d)).collect::<Vec<_>>(), [format!("Ada ({})", &ada.me.device()[..8])], "whose word it is");
    assert_eq!(way_outs(&ben), [Some(WayOut::RegisterAgain)]);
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

#[test]
fn a_member_that_is_accepted_again_has_nothing_to_do() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    settle(&mut ben, &mut service);
    let ts = service.rows[ben.me.device()].body["ts"].as_u64().unwrap();
    ada.room.departed.insert(ben.me.device().to_string(), ts);
    service.rev += 1;
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "without Ben", service.now);
    settle(&mut ada, &mut service);
    for _ in 0..4 {
        settle(&mut ben, &mut service);
    }
    assert_eq!(ben.room.own_record(), OwnRecord::LeftOut);
    ada.room.departed.clear();
    service.rev += 1;
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "and with him", service.now);
    settle(&mut ada, &mut service);
    for _ in 0..4 {
        settle(&mut ben, &mut service);
    }
    assert_eq!((says(&ben, "and with him"), ben.room.own_record()), (1, OwnRecord::Fine));
}

/// Between the refusal and the new list nothing goes out under the old key: Cleo is connected still, and holds it.
#[test]
fn after_a_refusal_nobody_is_handed_a_record_under_the_old_key() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, ben, cleo) = three(&mut service, &id, &invite);
    let _ = ada.room.peer_records(&ada.me); // drop: the key's message is not what this is about
    remove(&mut service, cleo.me.device());
    ada.room.send(&ada.me, "without Cleo", service.now);
    post_and_be_refused(&mut ada, &mut service);
    ada.room.send(&ada.me, "and this neither", service.now);
    assert!(ada.room.peer_records(&ada.me).is_empty());
    settle(&mut ada, &mut service);
    let handed = ada.room.peer_records(&ada.me);
    assert_eq!(handed.len(), 2);
    let old = &service.messages[0]["key_id"];
    assert!(handed.iter().all(|r| json!(r.key_id) != *old));
    for at in 1..3 {
        assert_eq!(readers(&service, at), linked(&[&ada, &ben]));
    }
}

/// Ben's "I have it" comes after the service has said that somebody joined: it is not everybody.
#[test]
fn a_late_confirmation_does_not_settle_a_refused_message() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    let sent = ada.room.send(&ada.me, "who has it", service.now).unwrap();
    for record in ada.room.peer_records(&ada.me) {
        ben.room.take_record(&ben.me, record);
    }
    settle(&mut ada, &mut service);
    assert_eq!(service.messages.len(), 1, "Ben may still say that he has it");
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    service.now += 60_000;
    post_and_be_refused(&mut ada, &mut service);
    ada.room.confirm(&ada.me, ben.me.device(), &[sent.id.clone()]);
    assert_eq!(ada.room.standing(&sent.id), Standing::OnItsWay);
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.standing(&sent.id), Standing::Sent);
    assert_eq!(readers(&service, 1), linked(&[&ada, &ben, &cleo]));
}

/// Everybody that Ada accepts is connected and has the message. It goes into the log all the same, where the other one finds out.
#[test]
fn while_a_device_is_not_accepted_the_messages_go_into_the_log() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben, cleo) = three(&mut service, &id, &invite);
    break_the_second_half(&mut service, cleo.me.device());
    settle(&mut ada, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    let sent = ada.room.send(&ada.me, "for the two of us", service.now).unwrap();
    settle(&mut ada, &mut service);
    for record in ada.room.peer_records(&ada.me) {
        ben.room.take_record(&ben.me, record);
    }
    ada.room.confirm(&ada.me, ben.me.device(), &[sent.id.clone()]);
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.standing(&sent.id), Standing::Sent);
    assert_eq!(service.messages.iter().filter(|m| m["id"] == json!(sent.id)).count(), 1);
}

#[test]
fn a_list_that_was_overtaken_on_its_way_changes_nothing() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, _) = ada_and_ben(&mut service, &id, &invite);
    let old: Value = serde_json::from_str(&service.sync(&format!("for={}", ada.me.device())).1).unwrap();
    assert_eq!(old["members"].as_array().unwrap().len(), 2);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    settle(&mut ada, &mut service);
    ada.room.on_watched(&ada.me, 200, Some(old), service.now);
    assert!(ada.room.member(cleo.me.device()).is_some());
    assert_eq!(ada.room.seen().members_rev, Some(service.rev));
}

/// The members were asked for after a refusal, and the answer has none: again after a pause, not at once and for ever.
#[test]
fn an_answer_without_the_members_that_were_asked_for_is_followed_by_a_pause() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, _) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    ada.room.send(&ada.me, "who is there", service.now);
    post_and_be_refused(&mut ada, &mut service);
    let call = ada.room.next_call(&ada.me, service.now, WATCHED).unwrap();
    assert_eq!(call.what, CallKind::Sync);
    let mut answer: Value = serde_json::from_str(&service.handle(&ada.me, &call).1).unwrap();
    answer.as_object_mut().unwrap().remove("members").unwrap();
    ada.room.on_answer(&ada.me, &call.what, Some(200), &answer.to_string(), service.now);
    assert!(ada.room.next_call(&ada.me, service.now, WATCHED).is_none());
    service.now += 60_000;
    settle(&mut ada, &mut service);
    assert_eq!(readers(&service, 1).len(), 3);
}

/// Ben's copy is under a key Cleo never gets, and was given up. The one of the log comes before its key does: it is waited for.
#[test]
fn the_copy_of_the_log_is_read_after_another_one_was_given_up() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    let mut cleo = device(3, "Cleo", &id, Some(invite));
    enter(&mut cleo, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    ada.room.send(&ada.me, "for all of us", service.now);
    for record in ada.room.peer_records(&ada.me) {
        cleo.room.take_record(&cleo.me, record);
    }
    for _ in 0..WAIT_READS + 1 {
        cleo.room.on_watched(&cleo.me, 200, None, service.now);
    }
    assert!(cleo.room.waiting.is_empty(), "given up");
    service.now += 60_000;
    settle(&mut ada, &mut service);
    let mut without_the_key = watched(&cleo, &service);
    without_the_key["keys"] = json!([]);
    without_the_key["keys_next"] = json!(cleo.room.seen().keys_after);
    cleo.room.on_watched(&cleo.me, 200, Some(without_the_key), service.now);
    assert_eq!(says(&cleo, "for all of us"), 0);
    settle(&mut cleo, &mut service);
    assert_eq!(says(&cleo, "for all of us"), 1);
}

/// The service shows Ada a message under her name and with the id of one that is still to be sent.
#[test]
fn a_record_the_service_made_up_does_not_count_as_sent() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    let sent = ada.room.send(&ada.me, "did it arrive", service.now).unwrap();
    let mut read = watched(&ada, &service);
    let mut made_up = service.messages[0].clone();
    made_up["id"] = json!(sent.id);
    made_up["seq"] = json!(service.seq + 1);
    read["messages"] = json!([made_up]);
    ada.room.on_watched(&ada.me, 200, Some(read), service.now);
    assert_eq!(ada.room.standing(&sent.id), Standing::OnItsWay);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    assert_eq!(says(&ben, "did it arrive"), 1);
}

#[test]
fn a_device_the_service_does_not_list_says_so_and_does_not_ask_without_end() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, _) = ada_and_ben(&mut service, &id, &invite);
    let row = service.rows.remove(ada.me.device()).unwrap();
    service.rev += 1;
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.own_record(), OwnRecord::NotListed);
    assert_eq!(way_outs(&ada), [Some(WayOut::RegisterAgain)]);
    let sent = ada.room.send(&ada.me, "am I here", service.now).unwrap();
    let mut asked = 0;
    for _ in 0..50 {
        service.now += 100;
        if let Some(call) = ada.room.next_call(&ada.me, service.now, WATCHED) {
            asked += 1;
            let (status, body) = service.handle(&ada.me, &call);
            ada.room.on_answer(&ada.me, &call.what, Some(status), &body, service.now);
        }
    }
    assert!(asked <= 1, "{asked} questions in five seconds");
    assert_eq!(ada.room.standing(&sent.id), Standing::OnItsWay);
    // Listed again with the record of before, which is older than the moment it was gone: a new one is the way out.
    service.rows.insert(ada.me.device().to_string(), row);
    service.rev += 1;
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.own_record(), OwnRecord::NotAccepted(NotAccepted::OldRecord));
    ada.room.take(WayOut::RegisterAgain);
    service.now += 1000;
    settle(&mut ada, &mut service);
    settle(&mut ada, &mut service);
    assert_eq!((ada.room.own_record(), ada.room.standing(&sent.id)), (OwnRecord::Fine, Standing::Sent));
}

#[test]
fn a_message_whose_key_the_service_does_not_keep_stands_with_that_reason() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, _) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "a key first", service.now);
    settle(&mut ada, &mut service);
    let sent = ada.room.send(&ada.me, "again and again", service.now).unwrap();
    for _ in 0..1000 {
        service.now += 500;
        let Some(call) = ada.room.next_call(&ada.me, service.now, 0) else {
            continue;
        };
        if matches!(call.what, CallKind::PostMessage(_)) {
            service.keys.clear();
        }
        let (status, body) = service.handle(&ada.me, &call);
        ada.room.on_answer(&ada.me, &call.what, Some(status), &body, service.now);
    }
    assert_eq!(ada.room.standing(&sent.id), Standing::NotSent(NotSent::KeyNotKept));
    assert_eq!(way_outs(&ada), [Some(WayOut::SendAgain)]);
}

/// The copy of a key for Ben does not open. He says that a message is damaged, blames nobody, and makes a key for all of them.
#[test]
fn a_device_whose_copy_of_a_key_is_broken_makes_a_new_one_for_everybody() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "lost", service.now);
    settle(&mut ada, &mut service);
    let keys = service.keys.len();
    for (_, _, recipient, sealed) in &mut service.envelopes {
        if recipient == ben.me.device() {
            let at = sealed.len() / 2;
            let other = if sealed.as_bytes()[at] == b'A' { "B" } else { "A" };
            sealed.replace_range(at..=at, other);
        }
    }
    for _ in 0..4 {
        settle(&mut ben, &mut service);
    }
    assert_eq!((ben.room.unopened(), ben.room.own_record()), (Unopened { on_their_way: 0, damaged: 1 }, OwnRecord::Fine));
    assert_eq!(service.keys.len(), keys + 1, "one new key");
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "found", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    assert_eq!((says(&ben, "lost"), says(&ben, "found")), (0, 1));
}

/// The service was set back to an earlier day: its numbers are lower than the ones this device has read.
#[test]
fn a_room_goes_on_with_a_service_that_was_set_back() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben, cleo) = three(&mut service, &id, &invite);
    for text in ["one", "two", "three"] {
        ada.room.send(&ada.me, text, service.now);
        settle(&mut ada, &mut service);
        settle(&mut ben, &mut service);
    }
    ben.room.mark_stored();
    assert_ne!(ben.room.stored(), 0);
    service.rows.remove(cleo.me.device());
    service.rev = 1;
    service.seq = 0;
    service.keys.clear();
    service.envelopes.clear();
    service.messages.clear();
    for _ in 0..3 {
        service.now += 5000;
        settle(&mut ben, &mut service);
    }
    assert_eq!(ben.room.stored(), 0, "nothing of what the service has now is stored");
    let sent = ada.room.send(&ada.me, "still here", service.now).unwrap();
    for _ in 0..6 {
        service.now += 5000;
        settle(&mut ada, &mut service);
    }
    assert_eq!(ada.room.standing(&sent.id), Standing::Sent);
    assert_eq!(readers(&service, 0), linked(&[&ada, &ben]));
    settle(&mut ben, &mut service);
    assert_eq!((says(&ben, "still here"), says(&ben, "one")), (1, 1), "the new one is read, the old ones stand once");
}

/// Mallory posts a good key for Ben and herself with a high epoch, and a broken one for all of them right under it.
#[test]
fn a_good_key_for_some_does_not_hide_a_broken_one_for_all() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben, mallory) = three(&mut service, &id, &invite);
    let all = linked(&[&ada, &ben, &mallory]);
    let some = linked(&[&ben, &mallory]);
    let held = |epoch, members: &BTreeSet<String>| HeldKey {
        key: RoomKey::generate().unwrap(),
        epoch,
        sender: mallory.me.device().to_string(),
        members: members.clone(),
    };
    let good = held(900, &some);
    ben.room.keys.insert(good.key.id().to_string(), good);
    let broken = held(899, &all);
    ada.room.max_epoch = 900;
    ben.room.max_epoch = 900;
    ben.room.bad_copies.insert(broken.key.id().to_string(), 899);
    ada.room.keys.insert(broken.key.id().to_string(), broken.clone());
    service.keys.push(json!({
        "key_id": broken.key.id(), "epoch": 899, "sender": broken.sender, "members": all.iter().collect::<Vec<_>>(), "sig": "",
    }));
    ada.room.send(&ada.me, "lost", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    // Ben waits a moment for somebody else's key before he makes one
    service.now += 5000;
    settle(&mut ben, &mut service);
    settle(&mut ada, &mut service);
    ada.room.send(&ada.me, "found", service.now);
    settle(&mut ada, &mut service);
    settle(&mut ben, &mut service);
    assert_eq!((says(&ben, "lost"), says(&ben, "found")), (0, 1));
}

/// The service was set back so far that it does not take the epochs this device has reached.
#[test]
fn a_key_after_a_set_back_has_an_epoch_the_service_takes() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, _ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.max_epoch = 5000;
    ada.room.new_key = NewKey::Now;
    let sent = ada.room.send(&ada.me, "after it", service.now).unwrap();
    settle(&mut ada, &mut service);
    assert_eq!(ada.room.standing(&sent.id), Standing::Sent);
}

/// The copy that was broken comes again and opens: the messages under its key are read.
#[test]
fn a_good_copy_that_comes_later_counts() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
    ada.room.send(&ada.me, "first", service.now);
    settle(&mut ada, &mut service);
    let key = service.messages[0]["key_id"].as_str().unwrap().to_string();
    ben.room.bad_copies.insert(key, 1);
    settle(&mut ben, &mut service);
    assert!(ben.room.bad_copies.is_empty());
    assert_eq!((says(&ben, "first"), ben.room.new_key), (1, NewKey::NotAsked));
}

/// Ben gets the message over the connection first, and its copy in the log after that.
#[test]
fn the_line_goes_when_a_member_writes_for_this_device_again_whichever_way_it_comes() {
    for over_the_connection_alone in [true, false] {
        let (id, invite) = room();
        let mut service = Service::new(&id, &invite);
        let (mut ada, mut ben) = ada_and_ben(&mut service, &id, &invite);
        settle(&mut ben, &mut service);
        let ts = service.rows[ben.me.device()].body["ts"].as_u64().unwrap();
        ada.room.departed.insert(ben.me.device().to_string(), ts);
        service.rev += 1;
        settle(&mut ada, &mut service);
        ada.room.send(&ada.me, "without Ben", service.now);
        settle(&mut ada, &mut service);
        for _ in 0..4 {
            settle(&mut ben, &mut service);
        }
        assert_eq!(ben.room.own_record(), OwnRecord::LeftOut);
        ada.room.departed.clear();
        service.rev += 1;
        settle(&mut ada, &mut service);
        let sent = ada.room.send(&ada.me, "and with him", service.now).unwrap();
        settle(&mut ada, &mut service);
        // Ben has the key, and the message not yet.
        let mut keys_alone = watched(&ben, &service);
        keys_alone["messages"] = json!([]);
        keys_alone["next"] = json!(ben.room.seen().after);
        ben.room.on_watched(&ben.me, 200, Some(keys_alone), service.now);
        for mut record in ada.room.peer_records(&ada.me).into_iter().filter(|r| r.id == sent.id) {
            record.handed = if over_the_connection_alone { Handed::New } else { Handed::History };
            ben.room.take_record(&ben.me, record);
        }
        assert_eq!(says(&ben, "and with him"), 1);
        if !over_the_connection_alone {
            assert_eq!(ben.room.own_record(), OwnRecord::LeftOut, "one from before says nothing about now");
            settle(&mut ben, &mut service);
        }
        assert_eq!(ben.room.own_record(), OwnRecord::Fine, "over the connection alone: {over_the_connection_alone}");
    }
}

/// A picture is too large for the service, and everybody it is for has it: it is not reported as not sent because of a broken device.
#[test]
fn a_large_message_everybody_has_stays_sent_while_a_device_is_not_accepted() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, mut ben, cleo) = three(&mut service, &id, &invite);
    break_the_second_half(&mut service, cleo.me.device());
    settle(&mut ada, &mut service);
    ada.room.set_linked(linked(&[&ben]));
    let mut large = Entry::message("a picture", None, 0);
    large.files = vec![crate::entry::Attachment {
        name: String::from("picture.png"),
        size: 60_000,
        data: "AAAA".repeat(20_000),
        ..crate::entry::Attachment::default()
    }];
    let sent = ada.room.send_entry(&ada.me, large, service.now).unwrap();
    settle(&mut ada, &mut service);
    for record in ada.room.peer_records(&ada.me) {
        ben.room.take_record(&ben.me, record);
    }
    ada.room.confirm(&ada.me, ben.me.device(), &[sent.id.clone()]);
    settle(&mut ada, &mut service);
    assert_eq!((ada.room.standing(&sent.id), says(&ada, "a picture")), (Standing::Sent, 1));
    assert!(service.messages.iter().all(|m| m["id"] != json!(sent.id)));
}

/// The refused record is not given to somebody who asks for what it lacks.
#[test]
fn a_refused_record_is_not_handed_on() {
    let (id, invite) = room();
    let mut service = Service::new(&id, &invite);
    let (mut ada, _, cleo) = three(&mut service, &id, &invite);
    ada.room.set_linked(linked(&[]));
    let sent = ada.room.send(&ada.me, "without Cleo", service.now).unwrap();
    assert!(ada.room.peer_records(&ada.me).iter().any(|r| r.id == sent.id), "harness: Ada holds it");
    remove(&mut service, cleo.me.device());
    post_and_be_refused(&mut ada, &mut service);
    let lacks = |ada: &Device| ada.room.missing_for(&cleo.room.have()).into_iter().find(|r| r.id == sent.id);
    assert_eq!(lacks(&ada), None);
    settle(&mut ada, &mut service);
    let handed = lacks(&ada).expect("the one of the log");
    assert_eq!(json!(handed.key_id), service.messages.last().unwrap()["key_id"]);
}

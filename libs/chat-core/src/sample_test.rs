use super::*;
use crate::log::Log;

const NOW: u64 = 1_800_000_000_000;

fn log_of(s: &Sample, n: u32) -> Log {
    let mut log = Log::new();
    for r in &s.records[&room_id(n)] {
        log.apply(r);
    }
    log
}

#[test]
fn the_sample_is_the_same_every_time_and_its_ids_are_room_ids() {
    let a = sample(NOW);
    let b = sample(NOW);
    assert_eq!(a.index, b.index);
    assert_eq!(a.records, b.records);
    assert!(a.index.spaces.iter().all(|s| azul_room_core::crypto::is_id(&s.id)));
    assert_eq!((a.index.spaces.len(), a.index.teams.len()), (11, 3));
    assert!(azul_room_core::crypto::is_id(&room_id(900)));
}

#[test]
fn general_shows_a_thread_a_reaction_an_edit_a_delete_a_call_a_file_and_a_mention() {
    let s = sample(NOW);
    let log = log_of(&s, 1);
    let top = log.top_level(100);
    let root = top.iter().find(|m| m.text.starts_with("Does anyone know")).unwrap();
    assert_eq!(log.reply_count(&root.id), 3);
    let first = top.first().unwrap();
    assert_eq!(first.reactions["thumb"].len(), 3);
    assert!(top.iter().any(|m| m.edited.is_some() && m.text.contains("10:30")));
    assert!(top.iter().any(|m| m.deleted));
    assert!(top.iter().any(|m| m.call.is_some()));
    assert!(top.iter().any(|m| m.files.iter().any(|f| f.name.ends_with(".pdf"))));
    assert!(top.iter().any(|m| m.files.iter().any(|f| f.ms > 0 && !f.wave.is_empty())));
    assert_eq!(log.pinned().len(), 1);
    assert!(top.iter().any(|m| m.quote.is_some()));
    let unread = log.unread(&s.index.find(&room_id(1)).unwrap().read, ME);
    // the mention, the call and the two that follow it
    assert_eq!((unread.count, unread.mentions), (4, 1));
}

#[test]
fn the_direct_message_has_two_unread_and_the_read_ones_have_none() {
    let s = sample(NOW);
    let unread = |n: u32| log_of(&s, n).unread(&s.index.find(&room_id(n)).unwrap().read, ME);
    assert_eq!(unread(5).count, 2);
    assert_eq!(unread(6).count, 0);
    assert_eq!(unread(2).count, 0);
}

#[test]
fn the_request_is_a_request_and_the_releases_channel_is_muted() {
    let s = sample(NOW);
    assert_eq!(s.index.find(&room_id(8)).unwrap().state, SpaceState::Request);
    assert!(s.index.find(&room_id(3)).unwrap().muted);
    assert_eq!(s.index.find(&room_id(7)).unwrap().shown_title(ME), "Chiara, Dmitri");
}

#[test]
fn every_person_of_a_team_has_a_face_and_the_studio_has_its_channels() {
    let s = sample(NOW);
    let home = room_id(1);
    assert!(s.index.find(&home).unwrap().people.iter().all(|p| face(&p.device).is_some()));
    let names: Vec<&str> = s.index.channels_of(&home).iter().map(|sp| sp.title.as_str()).collect();
    assert_eq!(names, vec!["general", "design", "releases", "random"]);
    let voice: Vec<&str> = s.index.team(&home).unwrap().voice.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(voice, vec!["Stand-up", "Lounge"]);
    assert!(in_voice().iter().all(|(room, who)| s.index.teams.iter().any(|t| t.voice.iter().any(|v| v.id == *room)) && face(who).is_some()));
}

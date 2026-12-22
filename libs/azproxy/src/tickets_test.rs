use super::*;

#[test]
fn a_ticket_opens_where_its_key_is_known_and_nowhere_else() {
    let (one, two) = (Tickets::default(), Tickets::default());
    let now = Instant::now();
    let ticket = one.seal_at(b"session", now).unwrap();
    assert_eq!(one.open_at(&ticket, now).as_deref(), Some(&b"session"[..]));
    assert_eq!(two.open_at(&ticket, now), None);
    // The other server of the network hears of the key, over parts as the link carries them.
    let keys = one.own(now).iter().map(|key| { let (id, bytes, seconds) = key.parts(now); Key::from_parts(id, *bytes, seconds, now) }).collect();
    two.learn("one", keys);
    assert_eq!(two.open_at(&ticket, now).as_deref(), Some(&b"session"[..]), "a visitor whose server is gone is known here");
    two.forget("one");
    assert_eq!(two.open_at(&ticket, now), None, "a server that left the network");
}

#[test]
fn a_key_seals_for_six_hours_and_opens_for_twelve() {
    let tickets = Tickets::default();
    let now = Instant::now();
    let first = tickets.seal_at(b"a", now).unwrap();
    let later = tickets.seal_at(b"a", now + SEALS - Duration::from_secs(1)).unwrap();
    assert_eq!(first[..ID_BYTES], later[..ID_BYTES]);
    let next = tickets.seal_at(b"a", now + SEALS + Duration::from_secs(1)).unwrap();
    assert_ne!(first[..ID_BYTES], next[..ID_BYTES]);
    assert!(tickets.open_at(&first, now + OPENS - Duration::from_secs(1)).is_some());
    assert!(tickets.open_at(&first, now + OPENS + Duration::from_secs(1)).is_none());
    assert_eq!(tickets.own(now + OPENS + Duration::from_secs(2)).len(), 2, "the second key and a third: the first is dropped");
    // Another server cannot make its key live longer.
    let long = Key::from_parts([1; 8], [2; 32], u64::MAX / 4, now);
    assert_eq!(long.parts(now).2, OPENS.as_secs());
}

#[test]
fn a_ticket_that_was_changed_or_made_up_opens_nothing() {
    let tickets = Tickets::default();
    let ticket = tickets.encrypt(b"session").unwrap();
    for at in 0..ticket.len() {
        let mut other = ticket.clone();
        other[at] ^= 1;
        assert_eq!(tickets.decrypt(&other), None, "byte {at}");
    }
    for made_up in [&[][..], &ticket[..4], &ticket[..ID_BYTES], &ticket[..ticket.len() - 1], &vec![0u8; MOST_TICKET + 1]] {
        assert_eq!(tickets.decrypt(made_up), None);
    }
    assert_ne!(tickets.encrypt(b"session").unwrap(), ticket, "two tickets of one session are not told apart by their text");
}

#[test]
fn the_keys_are_in_no_debug_text() {
    let tickets = Tickets::default();
    let _ = tickets.encrypt(b"x");
    assert_eq!(format!("{tickets:?} {:?}", tickets.own(Instant::now())), "Tickets(..) [Key(..)]");
}

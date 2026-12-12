use super::*;

#[test]
fn the_same_string_has_one_id() {
    let mut t = Interner::new();
    let a = t.intern(b"alpha");
    let b = t.intern(b"beta");
    assert_ne!(a, b);
    assert_eq!(t.intern(b"alpha"), a);
    assert_eq!(t.get(a), b"alpha");
    assert_eq!(t.get(b), b"beta");
    assert_eq!(t.len(), 2);
}

#[test]
fn the_empty_string_is_id_zero() {
    let mut t = Interner::new();
    assert_eq!(t.intern(b""), NO_STR);
    assert_eq!(t.get(0), b"");
    assert_eq!(t.get(77), b"");
    assert!(t.is_empty());
}

#[test]
fn many_strings_grow_the_table() {
    let mut t = Interner::new();
    let ids: Vec<u32> = (0..5000).map(|i| t.intern(format!("name_{}", i).as_bytes())).collect();
    for (i, id) in ids.iter().enumerate() {
        assert_eq!(t.get(*id), format!("name_{}", i).as_bytes());
        assert_eq!(t.find(format!("name_{}", i).as_bytes()), Some(*id));
    }
    assert_eq!(t.find(b"missing"), None);
}

#[test]
fn a_table_survives_a_round_trip() {
    let mut t = Interner::new();
    for i in 0..300 {
        t.intern(format!("s{}", i).as_bytes());
    }
    let mut buf = Vec::new();
    t.write(&mut buf);
    let mut at = 0;
    let back = Interner::read(&buf, &mut at).expect("read");
    assert_eq!(at, buf.len());
    assert_eq!(back.len(), 300);
    assert_eq!(back.find(b"s299"), t.find(b"s299"));
}

#[test]
fn a_cut_table_is_refused_not_a_crash() {
    let mut t = Interner::new();
    t.intern(b"one");
    t.intern(b"two");
    let mut buf = Vec::new();
    t.write(&mut buf);
    for cut in 0..buf.len() {
        let mut at = 0;
        let _ = Interner::read(&buf[..cut], &mut at);
    }
    let mut bad = buf.clone();
    bad[8] = 0xff;
    bad[9] = 0xff;
    let mut at = 0;
    assert!(Interner::read(&bad, &mut at).is_none());
}

use super::strings::*;
use super::hash::hash64;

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

#[test]
fn the_hash_is_stable_and_uses_every_byte() {
    assert_eq!(hash64(b"", 0), hash64(b"", 0));
    assert_ne!(hash64(b"a", 0), hash64(b"b", 0));
    assert_ne!(hash64(b"a", 0), hash64(b"a", 1));
    let mut seen = std::collections::HashSet::new();
    for len in 0..70usize {
        let v = vec![7u8; len];
        assert!(seen.insert(hash64(&v, 0)), "length {} collides", len);
    }
    let mut data = vec![0u8; 100];
    let base = hash64(&data, 0);
    for i in 0..100 {
        data[i] ^= 1;
        assert_ne!(hash64(&data, 0), base, "byte {} is ignored", i);
        data[i] ^= 1;
    }
}

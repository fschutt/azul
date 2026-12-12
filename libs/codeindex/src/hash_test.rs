use super::*;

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

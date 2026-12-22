#![no_main]
//! The needle headers: decoding arbitrary bytes never panics, and a decoded header re-encodes to
//! the same bytes. A decoded shard header follows its rules, and the block table of any payload
//! has one entry per 64 KiB.
use azlin_proto::needle::{
    block_hashes, crc32c, needle_size, shard_needle_size, NeedleHeader, ShardHeader, BLOCK,
    BLOCK_HASH_LEN, HEADER_LEN, SHARD_HEADER_LEN,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(h) = NeedleHeader::decode(data) {
        assert_eq!(&h.encode()[..], &data[..HEADER_LEN]);
        let _ = needle_size(h.len);
    }
    if let Some(h) = ShardHeader::decode(data) {
        assert_eq!(&h.encode()[..], &data[..SHARD_HEADER_LEN]);
        assert_eq!(h.problem(), None);
        assert!(shard_needle_size(h.len) >= SHARD_HEADER_LEN as u64 + u64::from(h.len));
    }
    let _ = crc32c(data);
    let table = block_hashes(data);
    assert_eq!(
        table.len(),
        data.len().div_ceil(BLOCK as usize) * BLOCK_HASH_LEN
    );
});

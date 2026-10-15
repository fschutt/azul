#![no_main]
//! The shard RPC bodies and receipts (the repair's many-digest and peek requests too): any bytes
//! split into a framed head and payload, decode into
//! each request and answer, or fail, without a panic; a receipt that decodes re-encodes to the
//! same bytes; a chunk range maps to data shards inside the chunk.
use azlin_proto::receipt::Receipt;
use azlin_proto::rpc;
use azlin_proto::shard::{
    data_ranges, shard_len, unframe, DigestMany, DigestPg, DigestsReply, GetReply, GetShard,
    HasShard, ListPg, ListReply, Peek, PeekReply, PutReply, PutShard,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok((head, at)) = unframe(data) {
        assert!(at <= data.len());
        let _ = rpc::decode::<PutShard>(head);
        let _ = rpc::decode::<GetReply>(head);
    }
    let _ = rpc::decode::<GetShard>(data);
    let _ = rpc::decode::<HasShard>(data);
    let _ = rpc::decode::<ListPg>(data);
    let _ = rpc::decode::<DigestPg>(data);
    let _ = rpc::decode::<DigestMany>(data);
    let _ = rpc::decode::<DigestsReply>(data);
    let _ = rpc::decode::<Peek>(data);
    let _ = rpc::decode::<PeekReply>(data);
    let _ = rpc::decode::<PutReply>(data);
    let _ = rpc::decode::<ListReply>(data);
    let _ = rpc::decode::<Option<Receipt>>(data);
    if let Ok(r) = Receipt::decode(data) {
        assert_eq!(&r.encode()[..], data);
    }
    if data.len() >= 13 {
        let word = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
        let (chunk_len, k, offset, len) = (word(0) % (8 << 20), data[4] % 16, word(5), word(9));
        let shard = shard_len(chunk_len as usize, usize::from(k)) as u64;
        for r in data_ranges(chunk_len, k, offset, len) {
            assert!(r.pos < k.max(1));
            assert!(u64::from(r.offset) + u64::from(r.len) <= shard);
            assert!(r.len > 0);
        }
    }
});

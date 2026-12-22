#![no_main]
//! Range headers and the byte arithmetic behind a GET: s3s's `Range::parse` and `check`, our
//! `read_range` / `content_range`, and the data path's chunk plan never panic, and what they answer
//! stays inside the object.
use arbitrary::Arbitrary;
use azinit::s3d::datapath::chunks_for_range;
use azinit::s3d::s3::{content_range, read_range};
use azlin_proto::raft::ChunkRef;
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
struct Input {
    header: String,
    size: u64,
    chunk_lens: Vec<u32>,
}

fuzz_target!(|input: Input| {
    let range = s3s::dto::Range::parse(&input.header).ok();
    if let Some((start, end, partial)) = read_range(range.as_ref(), input.size) {
        assert!(start <= end && end <= input.size, "{start}..{end} of {}", input.size);
        assert!(!partial || start < end, "a partial answer is never empty");
        assert!(content_range(start, end, input.size).starts_with("bytes "));
    }
    // nonsense in, still no panic
    let _ = content_range(input.size, 0, input.size);
    let chunks: Vec<ChunkRef> = input
        .chunk_lens
        .iter()
        .take(64)
        .map(|&len| ChunkRef {
            id: [0; 16],
            len,
            piece_len: 0,
            rot: 0,
            pieces: Vec::new(),
            blake3: [0; 32],
            epoch: 0,
        })
        .collect();
    let total: u64 = chunks.iter().map(|c| u64::from(c.len)).sum();
    let start = input.size % (total + 1);
    let end = input.size.rotate_left(17) % (total + 1);
    for (i, from, len) in chunks_for_range(&chunks, start, end) {
        let c = chunks.get(i).expect("the plan names a chunk it was given");
        assert!(from + len <= c.len as usize, "inside chunk {i}");
    }
});

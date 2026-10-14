//! Chunking and k+m Reed-Solomon coding. A trial block uses 2+1, a live block 4+2, and any k+m
//! works.
//!
//! A chunk of `len` bytes is split into `k` data pieces of `shard = ceil(len / k)` bytes rounded up to a
//! multiple of 64 (the SIMD engine wants even sizes; 64 keeps it aligned), zero-padded, plus `m` parity
//! pieces. Piece `j` of chunk `c` goes to slot `(j + c) mod (k + m)`, so parity rotates over the nodes.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::BTreeMap;

/// A block's coding layout: `k` data pieces and `m` parity pieces per chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Data pieces per chunk, at least 1. Any `k` pieces rebuild the chunk.
    pub k: usize,
    /// Parity pieces per chunk: how many pieces a chunk may lose.
    pub m: usize,
}

impl Layout {
    pub fn new(k: u32, m: u32) -> Layout {
        Layout {
            k: k.max(1) as usize,
            m: m as usize,
        }
    }
    pub fn n(&self) -> usize {
        self.k + self.m
    }
    /// Pieces that must be durable before a write is acknowledged: all but one, and at least `k`
    /// (2 of 3, 5 of 6). So one slow or down node cannot block a write.
    pub fn required(&self) -> usize {
        (self.k + self.m).saturating_sub(1).max(self.k)
    }
    /// Bytes per piece of a chunk of `len` bytes, as the shard store's range reads expect it.
    pub fn shard_size(&self, len: usize) -> usize {
        azlin_proto::shard::shard_len(len, self.k)
    }
    /// Which piece index the node in `slot` holds for chunk number `chunk` (`ChunkRef` carries the
    /// rotation in production; these spell out the rule the tests check).
    #[cfg(test)]
    pub fn piece_for_slot(&self, chunk: usize, slot: usize) -> usize {
        (slot + self.n() - chunk % self.n()) % self.n()
    }
    /// Which slot holds piece `piece` of chunk number `chunk`.
    #[cfg(test)]
    pub fn slot_for_piece(&self, chunk: usize, piece: usize) -> usize {
        (piece + chunk) % self.n()
    }
    pub fn is_data_piece(&self, piece: usize) -> bool {
        piece < self.k
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EcError {
    /// The Reed-Solomon library refused the input.
    #[error("reed-solomon: {0}")]
    Rs(String),
    /// Fewer than `k` pieces to decode from.
    #[error("not enough pieces: have {have}, need {need}")]
    NotEnough { have: usize, need: usize },
}

/// Encodes `data` into `k + m` pieces of equal length (`pieces[0..k]` data, then parity).
pub fn encode(layout: Layout, data: &[u8]) -> Result<Vec<Vec<u8>>, EcError> {
    let shard = layout.shard_size(data.len());
    let mut pieces: Vec<Vec<u8>> = (0..layout.k)
        .map(|i| {
            let start = (i * shard).min(data.len());
            let end = ((i + 1) * shard).min(data.len());
            let mut p = data.get(start..end).unwrap_or_default().to_vec();
            p.resize(shard, 0);
            p
        })
        .collect();
    if layout.m == 0 {
        return Ok(pieces);
    }
    let parity = reed_solomon_simd::encode(layout.k, layout.m, &pieces)
        .map_err(|e| EcError::Rs(e.to_string()))?;
    pieces.extend(parity);
    Ok(pieces)
}

/// Rebuilds the original `len` bytes from any `k` pieces, given as `(piece index, bytes)`.
pub fn decode(layout: Layout, len: usize, have: &[(usize, Vec<u8>)]) -> Result<Vec<u8>, EcError> {
    if have.len() < layout.k {
        return Err(EcError::NotEnough {
            have: have.len(),
            need: layout.k,
        });
    }
    let shard = layout.shard_size(len);
    let mut data: BTreeMap<usize, &[u8]> = have
        .iter()
        .filter(|(i, _)| *i < layout.k)
        .map(|(i, p)| (*i, p.as_slice()))
        .collect();
    let restored;
    if data.len() < layout.k {
        let originals: Vec<(usize, &[u8])> = data.iter().map(|(i, p)| (*i, *p)).collect();
        let recovery: Vec<(usize, &[u8])> = have
            .iter()
            .filter(|(i, _)| *i >= layout.k)
            .map(|(i, p)| (i - layout.k, p.as_slice()))
            .collect();
        restored = reed_solomon_simd::decode(layout.k, layout.m, originals, recovery)
            .map_err(|e| EcError::Rs(e.to_string()))?;
        for (i, p) in &restored {
            data.insert(*i, p.as_slice());
        }
    }
    let mut out = Vec::with_capacity(len);
    for i in 0..layout.k {
        let p = data.get(&i).ok_or(EcError::NotEnough {
            have: data.len(),
            need: layout.k,
        })?;
        if p.len() != shard {
            return Err(EcError::Rs(format!(
                "piece {i} has {} bytes, expected {shard}",
                p.len()
            )));
        }
        out.extend_from_slice(p);
    }
    out.truncate(len);
    Ok(out)
}

/// Recomputes one missing piece (data or parity) from any `k` pieces: used by repair.
pub fn rebuild_piece(
    layout: Layout,
    len: usize,
    have: &[(usize, Vec<u8>)],
    want: usize,
) -> Result<Vec<u8>, EcError> {
    if want >= layout.n() {
        return Err(EcError::Rs(format!(
            "piece {want} is not in a {}+{} layout",
            layout.k, layout.m
        )));
    }
    if let Some((_, p)) = have.iter().find(|(i, _)| *i == want) {
        return Ok(p.clone());
    }
    let original = decode(layout, len, have)?;
    let all = encode(layout, &original)?;
    all.into_iter()
        .nth(want)
        .ok_or_else(|| EcError::Rs(format!("piece {want} was not encoded")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 13) as u8).collect()
    }

    /// The coder and the shard store's range reads must cut a chunk into the same shards, or a
    /// range read would return bytes of the wrong part of the chunk.
    #[test]
    fn the_coder_cuts_chunks_as_the_shard_range_reads_expect() {
        for k in 1..=6u32 {
            let layout = Layout::new(k, 2);
            for len in [
                0usize,
                1,
                63,
                64,
                1000,
                65_536,
                1 << 20,
                (4 << 20) - 1,
                4 << 20,
            ] {
                let want = azlin_proto::shard::shard_len(len, k as usize);
                assert_eq!(layout.shard_size(len), want, "k {k}, {len} bytes");
            }
        }
        let chunk = data(1_000_000);
        let layout = Layout::new(4, 2);
        let pieces = encode(layout, &chunk).unwrap();
        let ranges = azlin_proto::shard::data_ranges(1_000_000, 4, 300_000, 500_000);
        let mut got = Vec::new();
        for r in &ranges {
            let piece = &pieces[r.pos as usize];
            got.extend_from_slice(&piece[r.offset as usize..(r.offset + r.len) as usize]);
        }
        assert_eq!(
            got,
            &chunk[300_000..800_000],
            "the data shards hold the chunk in order"
        );
    }

    #[test]
    fn every_two_of_three_combination() {
        let layout = Layout::new(2, 1);
        for len in [0usize, 1, 63, 64, 65, 1000, 4096 + 1, 4 * 1024 * 1024 - 3] {
            let d = data(len);
            let pieces = encode(layout, &d).unwrap();
            assert_eq!(pieces.len(), 3);
            for drop in 0..3 {
                let have: Vec<(usize, Vec<u8>)> = pieces
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != drop)
                    .map(|(i, p)| (i, p.clone()))
                    .collect();
                assert_eq!(
                    decode(layout, len, &have).unwrap(),
                    d,
                    "len {len} without piece {drop}"
                );
                assert_eq!(
                    rebuild_piece(layout, len, &have, drop).unwrap(),
                    pieces[drop]
                );
            }
            assert!(decode(
                layout,
                len,
                &pieces[..1].iter().cloned().enumerate().collect::<Vec<_>>()
            )
            .is_err());
        }
    }

    #[test]
    fn rebuilding_a_piece_the_layout_does_not_have_is_an_error_not_a_panic() {
        let layout = Layout::new(2, 1);
        let d = data(1000);
        let pieces = encode(layout, &d).unwrap();
        let have: Vec<(usize, Vec<u8>)> = pieces.iter().cloned().enumerate().take(2).collect();
        assert!(rebuild_piece(layout, d.len(), &have, 3).is_err());
        assert!(rebuild_piece(layout, d.len(), &have, usize::MAX).is_err());
        assert_eq!(rebuild_piece(layout, d.len(), &have, 2).unwrap(), pieces[2]);
    }

    #[test]
    fn four_plus_two_any_four() {
        let layout = Layout::new(4, 2);
        let d = data(100_001);
        let pieces = encode(layout, &d).unwrap();
        assert_eq!(pieces.len(), 6);
        for a in 0..6 {
            for b in a + 1..6 {
                let have: Vec<(usize, Vec<u8>)> = pieces
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != a && *i != b)
                    .map(|(i, p)| (i, p.clone()))
                    .collect();
                assert_eq!(decode(layout, d.len(), &have).unwrap(), d);
            }
        }
    }

    #[test]
    fn rotation() {
        let l = Layout::new(2, 1);
        for c in 0..9 {
            for piece in 0..3 {
                let slot = l.slot_for_piece(c, piece);
                assert_eq!(l.piece_for_slot(c, slot), piece);
            }
        }
        assert_eq!(l.slot_for_piece(0, 2), 2);
        assert_eq!(
            l.slot_for_piece(1, 2),
            0,
            "parity moves to slot 0 on the second chunk"
        );
        assert_eq!(l.required(), 2);
        assert_eq!(Layout::new(4, 2).required(), 5);
    }
}

#[cfg(all(test, feature = "dev"))]
mod independent {
    //! An independent check of the coding. `reed-solomon-simd` is a Leopard-RS code, so another
    //! implementation cannot reproduce its parity bytes. What is independent of the encoder is the
    //! property every k-subset of pieces must have: decoding it gives the original data, and the data
    //! pieces are the plaintext split. `reed-solomon-erasure` encodes the same stripes as a second
    //! witness that a different code agrees on the recovered bytes for every erasure pattern.
    use super::*;

    fn subsets(n: usize, k: usize) -> Vec<Vec<usize>> {
        let mut out = Vec::new();
        for mask in 0u32..(1 << n) {
            if mask.count_ones() as usize == k {
                out.push((0..n).filter(|i| mask & (1 << i) != 0).collect());
            }
        }
        out
    }

    fn check_layout(k: u32, m: u32, len: usize, seed: u64) {
        let layout = Layout::new(k, m);
        let mut x = seed | 1;
        let data: Vec<u8> = (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        let pieces = encode(layout, &data).unwrap();
        assert_eq!(pieces.len(), layout.n());
        let shard = layout.shard_size(len);
        for (i, p) in pieces.iter().enumerate().take(layout.k) {
            let start = (i * shard).min(len);
            let end = ((i + 1) * shard).min(len);
            assert_eq!(
                &p[..end - start],
                &data[start..end],
                "data piece {i} is the plaintext split"
            );
        }
        // every k-subset decodes to the data
        for sub in subsets(layout.n(), layout.k) {
            let have: Vec<(usize, Vec<u8>)> = sub.iter().map(|&i| (i, pieces[i].clone())).collect();
            assert_eq!(decode(layout, len, &have).unwrap(), data, "subset {sub:?}");
            // and rebuilds every missing piece bit for bit
            for (want, expected) in pieces.iter().enumerate() {
                if !sub.contains(&want) {
                    assert_eq!(
                        &rebuild_piece(layout, len, &have, want).unwrap(),
                        expected,
                        "rebuild {want} from {sub:?}"
                    );
                }
            }
        }
        // the second witness: reed-solomon-erasure recovers the same data from the same erasures
        let rs =
            reed_solomon_erasure::galois_8::ReedSolomon::new(layout.k, layout.m.max(1)).unwrap();
        let mut shards: Vec<Vec<u8>> = pieces.iter().take(layout.k).cloned().collect();
        for _ in 0..layout.m.max(1) {
            shards.push(vec![0u8; shard]);
        }
        rs.encode(&mut shards).unwrap();
        for sub in subsets(layout.k + layout.m.max(1), layout.k) {
            let mut opt: Vec<Option<Vec<u8>>> = shards
                .iter()
                .enumerate()
                .map(|(i, s)| sub.contains(&i).then(|| s.clone()))
                .collect();
            rs.reconstruct(&mut opt).unwrap();
            let joined: Vec<u8> = opt
                .iter()
                .take(layout.k)
                .flat_map(|s| s.clone().unwrap())
                .take(len)
                .collect();
            assert_eq!(joined, data, "reed-solomon-erasure subset {sub:?}");
        }
    }

    #[test]
    fn every_k_subset_decodes_2_1_and_4_2() {
        for (k, m) in [(2, 1), (4, 2)] {
            for (len, seed) in [(1usize, 1u64), (63, 2), (64, 3), (1000, 4), (65_537, 5)] {
                check_layout(k, m, len, seed);
            }
        }
    }

    /// The nightly's long form: random lengths up to a full chunk, 20 stripes per layout.
    #[test]
    #[ignore]
    fn independent_rs() {
        let mut x = 0xC0FFEEu64;
        for (k, m) in [(2, 1), (4, 2), (8, 4)] {
            for i in 0..20u64 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let len = 1 + (x % (4 * 1024 * 1024)) as usize;
                check_layout(k, m, len, x + i);
            }
        }
    }
}

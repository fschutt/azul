//! Chunking and k+m Reed-Solomon coding (§4.2, §4.3): 2+1 in trial, 4+2 live, any k+m in general.
//!
//! A chunk of `len` bytes is split into `k` data pieces of `shard = ceil(len / k)` bytes rounded up to a
//! multiple of 64 (the SIMD engine wants even sizes; 64 keeps it aligned), zero-padded, plus `m` parity
//! pieces. Piece `j` of chunk `c` goes to slot `(j + c) mod (k + m)`, so parity rotates over the nodes.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub k: usize,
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
    /// Pieces that must be durable before a write is acknowledged: 2 of 3, 5 of 6 (§4.2).
    pub fn required(&self) -> usize {
        (self.k + self.m).saturating_sub(1).max(self.k)
    }
    pub fn shard_size(&self, len: usize) -> usize {
        let per = len.div_ceil(self.k).max(1);
        per.div_ceil(64) * 64
    }
    /// Which piece index the node in `slot` holds for chunk number `chunk`.
    pub fn piece_for_slot(&self, chunk: usize, slot: usize) -> usize {
        (slot + self.n() - chunk % self.n()) % self.n()
    }
    /// Which slot holds piece `piece` of chunk number `chunk`.
    pub fn slot_for_piece(&self, chunk: usize, piece: usize) -> usize {
        (piece + chunk) % self.n()
    }
    pub fn is_data_piece(&self, piece: usize) -> bool {
        piece < self.k
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EcError {
    #[error("reed-solomon: {0}")]
    Rs(String),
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
            let mut p = data[start..end].to_vec();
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
    if let Some((_, p)) = have.iter().find(|(i, _)| *i == want) {
        return Ok(p.clone());
    }
    let original = decode(layout, len, have)?;
    let mut all = encode(layout, &original)?;
    Ok(all.swap_remove(want))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 13) as u8).collect()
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

//! A string table: every distinct byte string once, a `u32` id for it. Id 0 is the empty string.
//! One blob, one array of end offsets, one open-addressed hash table: no allocation per string.
//! Used per file while scanning (small) and per root in the index (big).

use crate::hash::hash64;

/// The id of the empty string, "no name".
pub const NO_STR: u32 = 0;

#[derive(Clone, Debug)]
pub struct Interner {
    blob: Vec<u8>,
    /// `ends[i]` is the end offset of string `i + 1` in `blob`; string `i + 1` starts at `ends[i - 1]` (or 0).
    ends: Vec<u32>,
    /// Open addressing, linear probing. Each slot holds a string id, 0 for empty. The length is a power of two.
    table: Vec<u32>,
}

impl Default for Interner {
    fn default() -> Self {
        Interner::new()
    }
}

impl Interner {
    pub fn new() -> Interner {
        Interner { blob: Vec::new(), ends: Vec::new(), table: vec![0; 64] }
    }

    /// The number of strings, the empty string not counted.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The bytes held in the blob (the memory the table costs is `heap_bytes`).
    pub fn blob_len(&self) -> usize {
        self.blob.len()
    }

    pub fn heap_bytes(&self) -> usize {
        self.blob.capacity() + self.ends.capacity() * 4 + self.table.capacity() * 4
    }

    /// The bytes of string `id`. An id this table does not know gives the empty slice.
    pub fn get(&self, id: u32) -> &[u8] {
        if id == 0 || id as usize > self.ends.len() {
            return &[];
        }
        let i = id as usize - 1;
        let end = self.ends[i] as usize;
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.blob[start..end]
    }

    /// The string `id` as text (invalid UTF-8 is replaced).
    pub fn text(&self, id: u32) -> String {
        String::from_utf8_lossy(self.get(id)).into_owned()
    }

    /// The string `id` as `&str` when it is valid UTF-8, else "".
    pub fn str(&self, id: u32) -> &str {
        std::str::from_utf8(self.get(id)).unwrap_or("")
    }

    /// Frees the hash table. The strings stay; `find` then reads them one by one (fine for the
    /// few dozen names of one file) and `intern` rebuilds the table.
    pub fn drop_table(&mut self) {
        self.table = Vec::new();
        self.blob.shrink_to_fit();
        self.ends.shrink_to_fit();
    }

    /// The id of `s`, when it is in the table.
    pub fn find(&self, s: &[u8]) -> Option<u32> {
        if s.is_empty() {
            return Some(0);
        }
        if self.table.is_empty() {
            return (1..=self.ends.len() as u32).find(|id| self.get(*id) == s);
        }
        let mask = self.table.len() - 1;
        let mut slot = (hash64(s, 0) as usize) & mask;
        loop {
            let id = self.table[slot];
            if id == 0 {
                return None;
            }
            if self.get(id) == s {
                return Some(id);
            }
            slot = (slot + 1) & mask;
        }
    }

    /// The id of `s`; it is added when it is new. The empty string is id 0. A table that would
    /// pass 4 GiB of text refuses new strings and answers 0.
    pub fn intern(&mut self, s: &[u8]) -> u32 {
        if s.is_empty() {
            return 0;
        }
        if self.table.is_empty() {
            self.table = vec![0; 64];
            self.grow_to_fit();
        }
        let mask = self.table.len() - 1;
        let mut slot = (hash64(s, 0) as usize) & mask;
        loop {
            let id = self.table[slot];
            if id == 0 {
                break;
            }
            if self.get(id) == s {
                return id;
            }
            slot = (slot + 1) & mask;
        }
        if self.blob.len() + s.len() > u32::MAX as usize - 1 || self.ends.len() >= u32::MAX as usize - 2 {
            return 0;
        }
        self.blob.extend_from_slice(s);
        self.ends.push(self.blob.len() as u32);
        let id = self.ends.len() as u32;
        self.table[slot] = id;
        if self.ends.len() * 2 > self.table.len() {
            self.grow();
        }
        id
    }

    pub fn intern_str(&mut self, s: &str) -> u32 {
        self.intern(s.as_bytes())
    }

    fn grow_to_fit(&mut self) {
        let mut n = 64usize;
        while n < self.ends.len().saturating_mul(2).saturating_add(2) {
            n *= 2;
        }
        self.table = vec![0; n];
        let mask = n - 1;
        for id in 1..=self.ends.len() as u32 {
            let mut slot = (hash64(self.get(id), 0) as usize) & mask;
            while self.table[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            self.table[slot] = id;
        }
    }

    fn grow(&mut self) {
        let n = self.table.len() * 2;
        let mut table = vec![0u32; n];
        let mask = n - 1;
        for id in 1..=self.ends.len() as u32 {
            let mut slot = (hash64(self.get(id), 0) as usize) & mask;
            while table[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            table[slot] = id;
        }
        self.table = table;
    }

    /// Writes the table to `out` (count, end offsets, blob, little endian).
    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.ends.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.blob.len() as u32).to_le_bytes());
        for e in &self.ends {
            out.extend_from_slice(&e.to_le_bytes());
        }
        out.extend_from_slice(&self.blob);
    }

    /// Reads a table written by `write`. `None` when the bytes are cut or inconsistent. The hash
    /// table is built when the first new string is added.
    pub fn read(data: &[u8], at: &mut usize) -> Option<Interner> {
        let n = read_u32(data, at)? as usize;
        let blob_len = read_u32(data, at)? as usize;
        let ends_bytes = n.checked_mul(4)?;
        let end = at.checked_add(ends_bytes)?.checked_add(blob_len)?;
        if end > data.len() {
            return None;
        }
        let mut ends = Vec::with_capacity(n);
        let mut prev = 0u32;
        for i in 0..n {
            let mut w = [0u8; 4];
            w.copy_from_slice(&data[*at + i * 4..*at + i * 4 + 4]);
            let e = u32::from_le_bytes(w);
            if e < prev || e as usize > blob_len {
                return None;
            }
            prev = e;
            ends.push(e);
        }
        *at += ends_bytes;
        let blob = data[*at..*at + blob_len].to_vec();
        *at += blob_len;
        let t = Interner { blob, ends, table: Vec::new() };
        Some(t)
    }
}

/// Reads a little endian `u32` at `*at` and moves `*at` on. `None` at the end of the data.
pub fn read_u32(data: &[u8], at: &mut usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    if end > data.len() {
        return None;
    }
    let mut w = [0u8; 4];
    w.copy_from_slice(&data[*at..end]);
    *at = end;
    Some(u32::from_le_bytes(w))
}

pub fn read_u64(data: &[u8], at: &mut usize) -> Option<u64> {
    let end = at.checked_add(8)?;
    if end > data.len() {
        return None;
    }
    let mut w = [0u8; 8];
    w.copy_from_slice(&data[*at..end]);
    *at = end;
    Some(u64::from_le_bytes(w))
}

pub fn read_u16(data: &[u8], at: &mut usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    if end > data.len() {
        return None;
    }
    let mut w = [0u8; 2];
    w.copy_from_slice(&data[*at..end]);
    *at = end;
    Some(u16::from_le_bytes(w))
}

#[cfg(test)]
#[path = "strings_test.rs"]
mod tests;

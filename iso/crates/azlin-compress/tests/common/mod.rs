//! Helpers shared by the integration tests: a seeded generator (the property tests are
//! repeatable without a dependency) and inputs of each shape.

#![allow(dead_code)]

/// xorshift64*: small, seeded, good enough to make arbitrary bytes.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

const WORDS: &[&str] = &[
    "the", "drive", "keeps", "every", "file", "small", "and", "safe", "on", "this", "computer",
    "before", "it", "leaves", "for", "the", "storage", "nodes", "which", "never", "see", "a",
    "plaintext", "byte", "of", "what", "you", "store", "there", "photos", "letters", "invoices",
];

/// Prose-like text from a small vocabulary.
pub fn text(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 16);
    while out.len() < len {
        out.extend_from_slice(WORDS[rng.below(WORDS.len() as u64) as usize].as_bytes());
        out.push(if rng.below(12) == 0 { b'\n' } else { b' ' });
    }
    out.truncate(len);
    out
}

/// JSON records.
pub fn json(rng: &mut Rng, records: usize) -> Vec<u8> {
    let mut out = String::from("[");
    for i in 0..records {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":{},\"name\":\"user{}\",\"active\":{},\"score\":{}}}",
            i,
            rng.below(10_000),
            rng.below(2) == 1,
            rng.below(1000)
        ));
    }
    out.push(']');
    out.into_bytes()
}

/// Inputs of every shape the codec stage meets: empty, tiny, random, repetitive, text, and
/// a mix whose compressible part starts after an incompressible one.
pub fn shapes(rng: &mut Rng, segment: usize) -> Vec<Vec<u8>> {
    let mut mixed = rng.bytes(segment * 2);
    mixed.extend_from_slice(&text(rng, segment * 12));
    vec![
        Vec::new(),
        vec![0x42],
        rng.bytes(segment - 1),
        rng.bytes(segment),
        rng.bytes(segment + 1),
        vec![0u8; segment * 3 + 7],
        text(rng, segment * 2 + 333),
        json(rng, 200),
        mixed,
    ]
}

/// A minimal PDF around `streams` (each one an object with its own dictionary), with a text
/// page of `pages` lines: enough structure for detection and the JPEG scan.
pub fn pdf(streams: &[(&str, &[u8])], lines: usize) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut content = String::new();
    for i in 0..lines {
        content.push_str(&format!("BT /F1 12 Tf 72 {} Td (Line {} of the report) Tj ET\n", 720 - i % 60 * 12, i));
    }
    let mut objects: Vec<(String, Vec<u8>)> = vec![(String::from("/Length ") + &content.len().to_string(), content.into_bytes())];
    for (dict, data) in streams {
        objects.push((format!("{dict} /Length {}", data.len()), data.to_vec()));
    }
    for (n, (dict, data)) in objects.iter().enumerate() {
        out.extend_from_slice(format!("{} 0 obj\n<< {} >>\nstream\n", n + 1, dict).as_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }
    out.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
    out
}

/// A ZIP archive whose members are all stored (method 0).
pub fn stored_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in members {
        let offset = out.len() as u32;
        let crc = 0u32; // nobody here checks it; the bytes must only come back unchanged
        let mut local = Vec::new();
        local.extend_from_slice(b"PK\x03\x04");
        local.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&local);
        out.extend_from_slice(data);
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00");
    out.extend_from_slice(&(members.len() as u16).to_le_bytes());
    out.extend_from_slice(&(members.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

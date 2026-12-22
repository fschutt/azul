//! The hash of what an import wrote: `blake3:<hex>`, the algorithm in front, so that a later one can stand beside it.

use std::io::{self, Read};

use azul_crypto::hash::{blake3_256, Blake3Hasher};

fn text(hash: [u8; 32]) -> String {
    let mut out = String::from("blake3:");
    for byte in hash {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[must_use]
pub fn of(bytes: &[u8]) -> String {
    text(blake3_256(bytes))
}

/// The hash of everything `reader` yields.
///
/// # Errors
///
/// The reader's.
pub fn of_reader(reader: &mut dyn Read) -> io::Result<String> {
    let mut hashing = Hashing::new(reader);
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        match hashing.read(&mut buffer) {
            Ok(0) => return Ok(hashing.done().1),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// A reader that hashes what goes through it.
pub struct Hashing<'a> {
    inner: &'a mut dyn Read,
    hasher: Blake3Hasher,
    size: u64,
    /// What the reader said when it failed: a copy that stops because of it is no fault of the disk.
    failed: Option<String>,
}

impl<'a> Hashing<'a> {
    #[must_use]
    pub fn new(inner: &'a mut dyn Read) -> Hashing<'a> {
        Hashing { inner, hasher: Blake3Hasher::new(), size: 0, failed: None }
    }

    /// The reader's error, when it had one.
    #[must_use]
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// The bytes that went through and their hash.
    #[must_use]
    pub fn done(&self) -> (u64, String) {
        (self.size, text(self.hasher.snapshot()))
    }
}

impl Read for Hashing<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = match self.inner.read(buf) {
            Ok(n) => n,
            Err(e) => {
                if e.kind() != io::ErrorKind::Interrupted {
                    self.failed = Some(e.to_string());
                }
                return Err(e);
            }
        };
        self.hasher.update(&buf[..n]);
        self.size += n as u64;
        Ok(n)
    }
}

//! The sealed meta pages of META (section 2.5 "Meta pages", section 2.8 "Where it lives").
//!
//! The specification leaves the byte layout of META open; this crate fixes it (CUT.md, "META") as a
//! VERSIONED ENVELOPE, one frame per page:
//!
//! ```text
//!  1 byte   envelope version (1)
//!  1 byte   kind: 0 the manifest, 1 a page of the block table
//!  1 byte   the number of the suite (the prelude's)
//!  1 byte   flags (all zero in version 1; bit 0 would be "deflated", which this cut does not read)
//!  4 bytes  the number of the page
//!  4 bytes  n, the length of what follows
//!  n bytes  the sealed page: a 12 byte random nonce, the ciphertext, the 16 byte tag
//! ```
//!
//! Page 0 is the manifest. The block table follows in pages 1, 2, ...: each holds a count and that many
//! hashes of PLAIN blocks, 2000 at most. The key of a page is `MK` of section 2.5 and its associated data is
//! `container_id || kind || number`, as the specification says. A reader refuses an envelope version, a
//! kind, a suite or a flag it does not know; it never skips a page.

use zeroize::Zeroizing;

use crate::{
    error::{Result, SdtError},
    suite::{AuthFailed, Suite, DIGEST_BYTES, KEY_BYTES, NONCE_BYTES, TAG_BYTES},
};

/// The version of the envelope.
pub const ENVELOPE_VERSION: u8 = 1;
/// The bytes before the sealed page.
pub const FRAME_HEADER_BYTES: usize = 12;
/// The hashes of one page of the block table.
pub const HASHES_PER_PAGE: usize = 2000;
/// The kind of the manifest page.
pub const KIND_MANIFEST: u8 = 0;
/// The kind of a page of the block table.
pub const KIND_BLOCK_TABLE: u8 = 1;

/// The key of the meta pages of one build: `HKDF(FK, "sdt1 meta" || container_id)`.
///
/// # Errors
///
/// `sdt-crypto` when the derivation is refused.
pub fn meta_key(suite: Suite, file_key: &[u8; KEY_BYTES], container_id: &[u8; 16]) -> Result<Zeroizing<[u8; KEY_BYTES]>> {
    suite.derive(file_key, b"sdt1 meta", &[container_id])
}

/// The associated data of a page: `container_id || kind || number`.
fn page_ad(container_id: &[u8; 16], kind: u8, number: u32) -> Vec<u8> {
    let mut ad = Vec::with_capacity(21);
    ad.extend_from_slice(container_id);
    ad.push(kind);
    ad.extend_from_slice(&number.to_le_bytes());
    ad
}

/// The frame of one page: the header and the sealed page.
///
/// # Errors
///
/// `sdt-crypto` or `sdt-rng` from the suite.
pub fn seal_page(suite: Suite, key: &[u8; KEY_BYTES], container_id: &[u8; 16], kind: u8, number: u32, body: &[u8], rng: &mut dyn azul_crypto::rng::Rng) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_BYTES];
    suite.random(rng, &mut nonce)?;
    let sealed = suite.seal(key, &nonce, &page_ad(container_id, kind, number), body)?;
    let length = u32::try_from(NONCE_BYTES + sealed.len()).map_err(|_| SdtError::input("sdt-meta-page", "a meta page is too large"))?;
    let mut frame = Vec::with_capacity(FRAME_HEADER_BYTES + NONCE_BYTES + sealed.len());
    frame.extend_from_slice(&[ENVELOPE_VERSION, kind, suite.id(), 0]);
    frame.extend_from_slice(&number.to_le_bytes());
    frame.extend_from_slice(&length.to_le_bytes());
    frame.extend_from_slice(&nonce);
    frame.extend_from_slice(&sealed);
    Ok(frame)
}

/// The body of a page of the block table: the count, then the hashes.
#[must_use]
pub fn table_body(hashes: &[[u8; DIGEST_BYTES]]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + hashes.len() * DIGEST_BYTES);
    body.extend_from_slice(&u32::try_from(hashes.len()).unwrap_or(u32::MAX).to_le_bytes());
    for hash in hashes {
        body.extend_from_slice(hash);
    }
    body
}

/// The pages of the block table for these plain-block hashes: one body for each page.
#[must_use]
pub fn table_pages(hashes: &[[u8; DIGEST_BYTES]]) -> Vec<Vec<u8>> {
    hashes.chunks(HASHES_PER_PAGE).map(table_body).collect()
}

/// What META holds after it is opened: the manifest's text and the hashes of the plain blocks.
#[derive(Debug)]
pub struct Opened {
    pub manifest: Vec<u8>,
    pub block_hashes: Vec<[u8; DIGEST_BYTES]>,
}

fn frame_at<'a>(region: &'a [u8], at: &mut usize, suite: Suite) -> Result<(u8, u32, &'a [u8])> {
    let header = region.get(*at..*at + FRAME_HEADER_BYTES).ok_or_else(|| SdtError::reject(3, "sdt-reject-meta-length", "a meta page is cut off"))?;
    if header[0] != ENVELOPE_VERSION {
        return Err(SdtError::reject(20, "sdt-reject-meta-version", format!("a meta page is of envelope version {}, this build reads {ENVELOPE_VERSION}", header[0])));
    }
    let kind = header[1];
    if kind != KIND_MANIFEST && kind != KIND_BLOCK_TABLE {
        return Err(SdtError::reject(20, "sdt-reject-meta-kind", format!("a meta page is of kind {kind}, which this build does not know")));
    }
    if header[2] != suite.id() {
        return Err(SdtError::reject(20, "sdt-reject-meta-suite", format!("a meta page is of suite {}, the container's is {}", header[2], suite.id())));
    }
    if header[3] != 0 {
        return Err(SdtError::not_in_cut("sdt-meta-flags", format!("a meta page has the flags {:#x} set (a deflated page, or a flag of a later version); this cut reads none", header[3])));
    }
    let number = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let length = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if length < NONCE_BYTES + TAG_BYTES {
        return Err(SdtError::reject(3, "sdt-reject-meta-length", "a meta page is shorter than its nonce and its tag"));
    }
    let start = *at + FRAME_HEADER_BYTES;
    let sealed = region.get(start..start.checked_add(length).ok_or_else(|| SdtError::reject(3, "sdt-reject-meta-length", "a meta page is cut off"))?).ok_or_else(|| SdtError::reject(3, "sdt-reject-meta-length", "a meta page is cut off"))?;
    *at = start + length;
    Ok((kind, number, sealed))
}

fn open_one(suite: Suite, key: &[u8; KEY_BYTES], container_id: &[u8; 16], kind: u8, number: u32, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut nonce = [0u8; NONCE_BYTES];
    nonce.copy_from_slice(&sealed[..NONCE_BYTES]);
    suite.open(key, &nonce, &page_ad(container_id, kind, number), &sealed[NONCE_BYTES..]).map_err(|AuthFailed| SdtError::reject(5, "sdt-reject-meta-tag", format!("the authentication tag of meta page {number} does not match (a wrong key, or an altered page)")))
}

/// Opens META: the manifest page, then the pages of the block table for `block_count` blocks. The
/// region must be used up exactly.
///
/// # Errors
///
/// Rule 3 (`sdt-reject-meta-length`, `sdt-reject-meta-pages`), rule 5 (`sdt-reject-meta-tag`), rule 20
/// (`sdt-reject-meta-version`, `-kind`, `-suite`), a flag set (`sdt-meta-flags`, not in the cut), and
/// `sdt-too-large` for a manifest page over `manifest_bytes`.
pub fn open_region(suite: Suite, key: &[u8; KEY_BYTES], container_id: &[u8; 16], region: &[u8], block_count: u32, manifest_bytes: usize) -> Result<Opened> {
    let mut at = 0usize;
    let (kind, number, sealed) = frame_at(region, &mut at, suite)?;
    if kind != KIND_MANIFEST || number != 0 {
        return Err(SdtError::reject(3, "sdt-reject-meta-pages", "the first meta page is not the manifest (kind 0, number 0)"));
    }
    let plain_len = sealed.len() - NONCE_BYTES - TAG_BYTES;
    if plain_len > manifest_bytes {
        return Err(SdtError::too_large("manifest-bytes", "the manifest", plain_len as u64, manifest_bytes as u64));
    }
    let manifest = open_one(suite, key, container_id, kind, number, sealed)?.to_vec();
    let mut hashes: Vec<[u8; DIGEST_BYTES]> = Vec::new();
    let wanted = block_count as usize;
    let mut page_number = 1u32;
    while hashes.len() < wanted {
        let (kind, number, sealed) = frame_at(region, &mut at, suite)?;
        if kind != KIND_BLOCK_TABLE || number != page_number {
            return Err(SdtError::reject(3, "sdt-reject-meta-pages", format!("meta page {page_number} should be the next page of the block table")));
        }
        let body = open_one(suite, key, container_id, kind, number, sealed)?;
        let count = body.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| SdtError::reject(3, "sdt-reject-meta-pages", "a page of the block table has no count"))? as usize;
        let expected = (wanted - hashes.len()).min(HASHES_PER_PAGE);
        if count != expected || body.len() != 4 + count * DIGEST_BYTES {
            return Err(SdtError::reject(3, "sdt-reject-meta-pages", format!("page {number} of the block table holds {count} hashes, it should hold {expected}")));
        }
        for chunk in body[4..].chunks_exact(DIGEST_BYTES) {
            let mut hash = [0u8; DIGEST_BYTES];
            hash.copy_from_slice(chunk);
            hashes.push(hash);
        }
        page_number += 1;
    }
    if at != region.len() {
        return Err(SdtError::reject(3, "sdt-reject-meta-length", "the meta region holds more than the manifest and the block table"));
    }
    Ok(Opened { manifest, block_hashes: hashes })
}

#[cfg(test)]
#[path = "meta_test.rs"]
mod tests;

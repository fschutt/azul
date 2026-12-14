//! The reader: opens a container with the secret of one of its key slots, applies the rules of section
//! 2.14 that this cut implements, and reads bodies by arithmetic (section 2.13).
//!
//! `open` is cheap and total: it reads the head, the footer, META and TREE (never the blocks), checks the
//! layout, the footer's ids, the hash of META, the signature, the whole tree against the root, and the
//! manifest. A block is read, and checked, only when it is asked for; `verify` asks for all of them. A
//! check that fails refuses the whole container.

use std::fmt;

use zeroize::Zeroizing;

use crate::{
    error::{Result, SdtError},
    json,
    limits::{Limits, HARD_MANIFEST_BYTES},
    manifest::{self, Body, Context, FileRow, Manifest},
    meta,
    prelude::{decode_head, footer_bytes, head_len, slot_info, Footer, Prelude, Slot, SlotKind, FOOTER_BYTES, HEAD_BYTES},
    source::ReadAt,
    suite::{AuthFailed, Suite, DIGEST_BYTES, KEY_BYTES, NONCE_BYTES},
    tree,
};

/// How a container is opened.
#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    pub limits: Limits,
    /// The id of the publisher ([`Suite::publisher_id`]: the public key of suite 1, a hash of the keys of suite 3). When it is
    /// set, a container that is not signed by exactly this publisher is refused (rule 7).
    pub publisher: Option<[u8; KEY_BYTES]>,
}

/// What `verify` checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub blocks: u64,
    pub files: usize,
    pub bytes: u64,
}

/// An open container.
pub struct Container<S: ReadAt> {
    source: S,
    suite: Suite,
    prelude: Prelude,
    slots: Vec<Slot>,
    footer: Footer,
    manifest: Manifest,
    plain_hashes: Vec<[u8; DIGEST_BYTES]>,
    leaves: Vec<[u8; DIGEST_BYTES]>,
    file_key: Zeroizing<[u8; KEY_BYTES]>,
    slot_index: usize,
}

/// The last block read, so that the small bodies of one block cost one read, and which blocks a walk
/// has checked.
#[derive(Default)]
struct Walk {
    last: Option<(u64, Zeroizing<Vec<u8>>)>,
    seen: Vec<bool>,
}

fn reject_layout(detail: impl Into<String>) -> SdtError {
    SdtError::reject(3, "sdt-reject-layout", detail)
}

/// Rule 3: every offset in range, the regions apart, the size what the prelude says, nothing after the
/// footer. `head_end` is the size of HEAD.
fn check_layout(prelude: &Prelude, size: u64, suite: Suite, head_end: u64) -> Result<()> {
    if prelude.size_total != size {
        return Err(SdtError::reject(3, "sdt-reject-size", format!("the prelude says {} bytes, the file has {size}", prelude.size_total)));
    }
    let (unsigned, signed) = (footer_bytes(suite, false) as u64, footer_bytes(suite, true) as u64);
    if !size.checked_sub(prelude.footer_off).is_some_and(|length| length == unsigned || length == signed) {
        let which = if unsigned == signed { format!("{unsigned} bytes") } else { format!("{unsigned} or {signed} bytes") };
        return Err(SdtError::reject(3, "sdt-reject-size", format!("the footer is not the last {which} of the file (something follows it, or it is cut off)")));
    }
    if !prelude.data_off.is_multiple_of(4096) {
        return Err(reject_layout("DATA does not start at a multiple of 4096"));
    }
    let data_len = u64::from(prelude.block_count).checked_mul(prelude.stored_block_bytes()).ok_or_else(|| reject_layout("the number of blocks is too large"))?;
    let want_tree = tree::stored_hashes(u64::from(prelude.block_count)) * DIGEST_BYTES as u64;
    if u64::from(prelude.tree_len) != want_tree {
        return Err(reject_layout(format!("TREE is {} bytes, {} blocks need {want_tree}", prelude.tree_len, prelude.block_count)));
    }
    let most_meta = (HARD_MANIFEST_BYTES as u64).saturating_add(64).saturating_add(u64::from(prelude.block_count) * (DIGEST_BYTES as u64 + 1)).saturating_add((u64::from(prelude.block_count) / 2000 + 1) * 64);
    if u64::from(prelude.meta_len) > most_meta {
        return Err(reject_layout(format!("META is {} bytes, more than a manifest and a table of {} blocks can fill", prelude.meta_len, prelude.block_count)));
    }
    let mut regions = [("META", prelude.meta_off, u64::from(prelude.meta_len)), ("TREE", prelude.tree_off, u64::from(prelude.tree_len)), ("DATA", prelude.data_off, data_len)];
    regions.sort_by_key(|region| region.1);
    let mut end_of_last = head_end;
    for (name, start, length) in regions {
        if length == 0 {
            continue;
        }
        let end = start.checked_add(length).ok_or_else(|| reject_layout(format!("{name} runs past the end of a number")))?;
        if start < end_of_last {
            return Err(reject_layout(format!("{name} starts at {start}, inside the part before it (it ends at {end_of_last})")));
        }
        if end > prelude.footer_off {
            return Err(reject_layout(format!("{name} ends at {end}, past the footer at {}", prelude.footer_off)));
        }
        end_of_last = end;
    }
    Ok(())
}

fn read_region<S: ReadAt>(source: &S, offset: u64, length: u64) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; usize::try_from(length).map_err(|_| reject_layout("a region is too large for this computer"))?];
    source.read_at(offset, &mut bytes)?;
    Ok(bytes)
}

impl<S: ReadAt> fmt::Debug for Container<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Container(version {}, {} files, {} blocks)", self.footer.version, self.manifest.files.len(), self.plain_hashes.len())
    }
}

impl<S: ReadAt> Container<S> {
    /// Opens a container with the secret of one of its key slots (a bridge's or an owner's).
    ///
    /// # Errors
    ///
    /// Every `sdt-reject-*` of rules 1 to 5, 7, 9 to 11, 15 to 17 and 20 that is about the head, the
    /// footer, META, the tree and the manifest; `sdt-key-no-slot` and `sdt-key-unwrap` when the secret
    /// opens nothing; `sdt-too-large` for a container over its cap; `sdt-not-in-cut` for a feature of
    /// version 1 that this cut does not read; `sdt-io` for a read that failed.
    pub fn open(source: S, slot_secret: &[u8; KEY_BYTES], options: &OpenOptions) -> Result<Container<S>> {
        let limits = &options.limits;
        let size = source.len()?;
        if size > limits.container_bytes {
            return Err(SdtError::too_large("container-bytes", "the container", size, limits.container_bytes));
        }
        if size < (HEAD_BYTES + FOOTER_BYTES) as u64 {
            return Err(SdtError::reject(3, "sdt-reject-truncated", format!("the file is {size} bytes, a container is at least {}", HEAD_BYTES + FOOTER_BYTES)));
        }
        // The first HEAD_BYTES say how long the head is (suite 3 has a head of 8192 bytes for three slots), then the rest is read.
        let mut head = read_region(&source, 0, HEAD_BYTES as u64)?;
        let head_size = head_len(&head)?;
        if size < (head_size + FOOTER_BYTES) as u64 {
            return Err(SdtError::reject(3, "sdt-reject-truncated", format!("the file is {size} bytes, its head alone is {head_size} and a footer is at least {FOOTER_BYTES}")));
        }
        if head_size > head.len() {
            head.extend_from_slice(&read_region(&source, head.len() as u64, (head_size - head.len()) as u64)?);
        }
        let (prelude, slots) = decode_head(&head)?;
        let suite = Suite::from_id(prelude.suite)?;
        check_layout(&prelude, size, suite, head_size as u64)?;

        let footer = Footer::from_bytes(suite, &read_region(&source, prelude.footer_off, size - prelude.footer_off)?)?;
        if footer.container_id != prelude.container_id || footer.site_id != prelude.site_id {
            return Err(SdtError::reject(4, "sdt-reject-ids", "the footer names another container or another site than the head"));
        }
        let meta_region = read_region(&source, prelude.meta_off, u64::from(prelude.meta_len))?;
        if suite.digest(&[&meta_region]) != footer.meta_hash {
            return Err(SdtError::reject(5, "sdt-reject-meta-hash", "META is not the one the footer hashed (a page was changed or swapped)"));
        }
        match (&footer.signature, options.publisher) {
            (Some((public, signature)), publisher) => {
                if !suite.verify(public, &footer.signed_message(), signature) {
                    return Err(SdtError::reject(7, "sdt-reject-signature", "the signature of the footer is not valid"));
                }
                if publisher.is_some_and(|wanted| wanted != suite.publisher_id(public)) {
                    return Err(SdtError::reject(7, "sdt-reject-signer", "the container is signed by another key than the publisher's"));
                }
            }
            (None, Some(_)) => return Err(SdtError::reject(7, "sdt-reject-unsigned", "a signature by the publisher's key is required and the container has none")),
            (None, None) => {}
        }

        let (slot_index, file_key) = unwrap_file_key(suite, &prelude, &slots, slot_secret)?;
        let epoch = slots[slot_index].epoch;
        let meta_key = meta::meta_key(suite, &file_key, &prelude.container_id)?;
        let opened = meta::open_region(suite, &meta_key, &prelude.container_id, &meta_region, prelude.block_count, limits.manifest_bytes)?;
        let context = Context { site_id: prelude.site_id, container_id: prelude.container_id, version: footer.version, block_log2: prelude.block_log2, block_count: prelude.block_count };
        let manifest = manifest::from_json(&json::parse(&opened.manifest, limits.manifest_bytes)?, &context, limits)?;
        if manifest.epoch != epoch {
            return Err(SdtError::reject(4, "sdt-reject-epoch", "the epoch of the manifest is not the one of the key slot that opened it"));
        }

        let tree_bytes = read_region(&source, prelude.tree_off, u64::from(prelude.tree_len))?;
        let leaves: Vec<[u8; DIGEST_BYTES]> = tree_bytes.as_chunks::<DIGEST_BYTES>().0.iter().take(prelude.block_count as usize).copied().collect();
        let levels = tree::levels(suite, leaves.clone());
        if tree::to_bytes(&levels) != tree_bytes {
            return Err(SdtError::reject(6, "sdt-reject-tree", "TREE is not the hash tree of its own leaves"));
        }
        if tree::root(suite, &levels) != footer.root {
            return Err(SdtError::reject(6, "sdt-reject-root", "the root of the tree is not the root in the footer"));
        }
        Ok(Container { source, suite, prelude, slots, footer, manifest, plain_hashes: opened.block_hashes, leaves, file_key, slot_index })
    }

    /// The prelude.
    #[must_use]
    pub fn prelude(&self) -> &Prelude {
        &self.prelude
    }

    /// The footer.
    #[must_use]
    pub fn footer(&self) -> &Footer {
        &self.footer
    }

    /// The key slots of the head.
    #[must_use]
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// The index of the slot that opened this container.
    #[must_use]
    pub fn opened_by(&self) -> usize {
        self.slot_index
    }

    /// The manifest.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The root of the hash tree: the identity of the container.
    #[must_use]
    pub fn root(&self) -> [u8; DIGEST_BYTES] {
        self.footer.root
    }

    /// The version of the site this container holds.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.footer.version
    }

    /// The id of the publisher that signed the container, when it is signed ([`Suite::publisher_id`]).
    #[must_use]
    pub fn signed_by(&self) -> Option<[u8; KEY_BYTES]> {
        self.footer.signature.as_ref().map(|(public, _)| self.suite.publisher_id(public))
    }

    /// The file row of a path.
    #[must_use]
    pub fn find(&self, path: &str) -> Option<&FileRow> {
        self.manifest.files.iter().find(|row| row.path == path)
    }

    /// One block, plain, checked: its leaf in the tree (rule 6), its tag and its hash in the table (rule
    /// 5).
    ///
    /// # Errors
    ///
    /// `sdt-reject-block` for a number outside the container, `sdt-reject-leaf`, `sdt-reject-block-tag`,
    /// `sdt-reject-block-hash`, `sdt-io`.
    pub fn read_block(&self, block: u64) -> Result<Zeroizing<Vec<u8>>> {
        let at = usize::try_from(block).ok().filter(|at| *at < self.plain_hashes.len()).ok_or_else(|| SdtError::reject(11, "sdt-reject-block", format!("block {block} is outside the container ({} blocks)", self.plain_hashes.len())))?;
        let stored_len = self.prelude.stored_block_bytes();
        let mut stored = vec![0u8; usize::try_from(stored_len).map_err(|_| reject_layout("a block is too large for this computer"))?];
        self.source.read_at(self.prelude.data_off + block * stored_len, &mut stored)?;
        if self.suite.leaf(&stored) != self.leaves[at] {
            return Err(SdtError::reject(6, "sdt-reject-leaf", format!("block {block} is not the block the tree hashed (altered, swapped or damaged)")));
        }
        let key = self.suite.derive(&self.file_key, b"sdt1 block", &[&self.plain_hashes[at]])?;
        let plain = self.suite.open(&key, &[0u8; NONCE_BYTES], &[], &stored).map_err(|AuthFailed| SdtError::reject(5, "sdt-reject-block-tag", format!("the authentication tag of block {block} does not match")))?;
        if self.suite.digest(&[&plain]) != self.plain_hashes[at] {
            return Err(SdtError::reject(5, "sdt-reject-block-hash", format!("block {block} does not hash to its entry in the table")));
        }
        Ok(plain)
    }

    fn walk_block(&self, walk: &mut Walk, block: u64) -> Result<()> {
        if walk.last.as_ref().is_some_and(|(held, _)| *held == block) {
            return Ok(());
        }
        let plain = self.read_block(block)?;
        if let Some(seen) = usize::try_from(block).ok().and_then(|at| walk.seen.get_mut(at)) {
            *seen = true;
        }
        walk.last = Some((block, plain));
        Ok(())
    }

    fn body_with(&self, walk: &mut Walk, body: &Body) -> Result<Vec<u8>> {
        let block_bytes = self.prelude.block_bytes();
        let mut out = Vec::with_capacity(usize::try_from(body.length).unwrap_or(0));
        if body.length == 0 {
            // Nothing to read.
        } else if body.length <= block_bytes / 4 {
            self.walk_block(walk, body.block)?;
            if let Some((_, plain)) = &walk.last {
                let start = body.offset as usize;
                out.extend_from_slice(&plain[start..start + body.length as usize]);
            }
        } else {
            let blocks = body.length.div_ceil(block_bytes);
            for index in 0..blocks {
                self.walk_block(walk, body.block + index)?;
                if let Some((_, plain)) = &walk.last {
                    let take = (body.length - index * block_bytes).min(block_bytes) as usize;
                    out.extend_from_slice(&plain[..take]);
                }
            }
        }
        if self.suite.digest(&[&out]) != body.sha256 {
            return Err(SdtError::reject(5, "sdt-reject-body-hash", "a body does not hash to the hash in its row"));
        }
        Ok(out)
    }

    /// The bytes of one body, checked against the hash in its row.
    ///
    /// # Errors
    ///
    /// The errors of [`Container::read_block`] and `sdt-reject-body-hash`.
    pub fn read_body(&self, body: &Body) -> Result<Vec<u8>> {
        self.body_with(&mut Walk::default(), body)
    }

    /// The bytes `range` of one body, reading only the blocks they lie in (section 2.13): the block number
    /// `body.block + (offset + x) div B` to the block number `body.block + (offset + y) div B`. The blocks are
    /// checked; the hash of the whole body is not, since the rest of the body is not read.
    ///
    /// # Errors
    ///
    /// `sdt-range` for a range that is not inside the body, and the errors of [`Container::read_block`].
    pub fn read_range(&self, body: &Body, start: u64, end: u64) -> Result<Vec<u8>> {
        if start > end || end > body.length {
            return Err(SdtError::input("sdt-range", format!("the range {start}..{end} is not inside the body of {} bytes", body.length)));
        }
        let block_bytes = self.prelude.block_bytes();
        let mut out = Vec::with_capacity(usize::try_from(end - start).unwrap_or(0));
        let mut position = body.offset + start;
        let stop = body.offset + end;
        while position < stop {
            let block = body.block + position / block_bytes;
            let inside = position % block_bytes;
            let take = (stop - position).min(block_bytes - inside);
            let plain = self.read_block(block)?;
            out.extend_from_slice(&plain[inside as usize..(inside + take) as usize]);
            position += take;
        }
        Ok(out)
    }

    /// Calls `each` with every file row and its identity body, in the order of the manifest, one block
    /// read at a time. The walk checks the hash of every body.
    ///
    /// # Errors
    ///
    /// The errors of [`Container::read_body`], and what `each` returns.
    pub fn for_each_file(&self, mut each: impl FnMut(&FileRow, Vec<u8>) -> Result<()>) -> Result<()> {
        let mut walk = Walk { last: None, seen: Vec::new() };
        for row in &self.manifest.files {
            let body = row.identity().ok_or_else(|| SdtError::not_in_cut("sdt-not-in-cut", format!("the row of {} has no identity body", row.path)))?;
            each(row, self.body_with(&mut walk, body)?)?;
        }
        Ok(())
    }

    /// Checks everything a key holder can check: every block (leaf, tag, table hash), every body against
    /// its row. A block no body names is checked too.
    ///
    /// # Errors
    ///
    /// The first refusal.
    pub fn verify(&self) -> Result<Verified> {
        let mut walk = Walk { last: None, seen: vec![false; self.plain_hashes.len()] };
        let mut bytes = 0u64;
        for row in &self.manifest.files {
            for body in &row.bodies {
                bytes += self.body_with(&mut walk, body)?.len() as u64;
            }
        }
        let mut blocks = 0u64;
        for block in 0..self.plain_hashes.len() as u64 {
            if !walk.seen[block as usize] {
                self.read_block(block)?;
            }
            blocks += 1;
        }
        Ok(Verified { blocks, files: self.manifest.files.len(), bytes })
    }
}

/// Finds the slot for this secret and opens it.
fn unwrap_file_key(suite: Suite, prelude: &Prelude, slots: &[Slot], secret: &[u8; KEY_BYTES]) -> Result<(usize, Zeroizing<[u8; KEY_BYTES]>)> {
    let kid = Slot::kid_of(suite, &suite.slot_public(secret)?);
    let index = slots
        .iter()
        .position(|slot| slot.kind == SlotKind::Hpke && slot.kid == kid)
        .ok_or_else(|| SdtError::key("sdt-key-no-slot", "no key slot of this container is for this key"))?;
    let slot = &slots[index];
    let key = suite
        .unwrap_key(secret, &slot_info(&prelude.site_id, slot.epoch), &slot.wrap)
        .map_err(|AuthFailed| SdtError::key("sdt-key-unwrap", "the key slot for this key does not open (it is damaged, or it is for another site or epoch)"))?;
    Ok((index, key))
}

#[cfg(test)]
#[path = "reader_test.rs"]
mod tests;

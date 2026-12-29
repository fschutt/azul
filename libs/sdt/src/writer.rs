//! The writer: a folder's files into one `.sdt` container (sections 2.3 to 2.9 of the specification, the
//! cut of CUT.md).
//!
//! It works in two passes over the files, and holds one file and one block at a time:
//!
//! 1. Place every body (section 2.6, "Placement rule"), hash every plain block, and build the manifest.
//!    META then has its exact size, so the offsets of TREE, DATA and FOOTER are known.
//! 2. Place again, seal every block under its own key, write DATA, and keep the leaf of each stored block.
//!
//! The output is `Write + Seek`: DATA is written first, then TREE, META, FOOTER and HEAD. A file that
//! changed between the passes is refused with `sdt-input-changed`.

use std::io::{Seek, SeekFrom, Write};

use azul_crypto::rng::Rng;
use crate::{
    app::{self, Declared},
    error::{Result, SdtError},
    json,
    limits::{Limits, HARD_MANIFEST_BYTES},
    manifest::{self, Body, Context, Enc, FileRow, Manifest},
    meta::{self, KIND_BLOCK_TABLE, KIND_MANIFEST},
    path::{check_path, content_type, fold, secret_name},
    prelude::{encode_head, footer_bytes, head_bytes, slot_info, Footer, Prelude, Slot, SlotKind, BLOCK_TAG_BYTES, DEFAULT_BLOCK_LOG2, MAJOR, MAX_BLOCK_LOG2, MAX_SLOTS, MINOR, MIN_BLOCK_LOG2, SLOT_FOR_BRIDGE},
    source::Content,
    suite::{Suite, DIGEST_BYTES, KEY_BYTES, NONCE_BYTES},
    tree,
};

/// One file of the page: its path in the container and where its bytes come from.
pub struct Input {
    pub path: String,
    pub content: Box<dyn Content>,
}

/// A key slot to write: the public key it wraps the file key to ([`Suite::slot_public_bytes`] long).
#[derive(Clone, Debug)]
pub struct Recipient {
    pub public: Vec<u8>,
    /// Bit 0 of the slot's flags: the slot was made for a bridge.
    pub for_bridge: bool,
}

/// Everything about a build that is not the files.
#[derive(Clone, Debug)]
pub struct Build {
    pub suite: Suite,
    pub name: String,
    pub lang: Option<String>,
    pub generator: String,
    pub site_id: [u8; 16],
    pub container_id: [u8; 16],
    /// Rises with every build of one site.
    pub version: u64,
    /// Seconds since 1970. The caller says; the writer reads no clock.
    pub built_at: u64,
    pub epoch: u32,
    pub block_log2: u8,
    /// The front page. `None`: `/index.html` when there is one.
    pub entry: Option<String>,
    /// The 404 page. `None`: `/404.html` when there is one.
    pub not_found: Option<String>,
    /// The names a folder answers with. Empty: `index.html`.
    pub index: Vec<String>,
    pub recipients: Vec<Recipient>,
    /// The paths the owner names although they look like secrets (`.env`, `*.pem`, `id_*`, `.git/`).
    pub allow: Vec<String>,
    /// `sdt.app`, `sdt.runtimes` and `sdt.requires`. The sizes of the runtimes are counted here, whatever
    /// the caller put in them; the files of the runtimes are written `hot`.
    pub declared: Declared,
}

impl Build {
    /// A build of `suite` with the defaults: blocks of 1 MiB, epoch 0, no recipient yet.
    #[must_use]
    pub fn new(suite: Suite, name: &str, site_id: [u8; 16], container_id: [u8; 16], version: u64, built_at: u64) -> Build {
        Build {
            suite,
            name: name.to_string(),
            lang: None,
            generator: format!("azlin-sdt {}", env!("CARGO_PKG_VERSION")),
            site_id,
            container_id,
            version,
            built_at,
            epoch: 0,
            block_log2: DEFAULT_BLOCK_LOG2,
            entry: None,
            not_found: None,
            index: Vec::new(),
            recipients: Vec::new(),
            allow: Vec::new(),
            declared: Declared::default(),
        }
    }
}

/// The secrets of a build: the root key `SK` of the site and, to sign, the seed of the signing key.
pub struct Keys<'a> {
    pub root: &'a [u8; KEY_BYTES],
    pub signer: Option<&'a [u8; KEY_BYTES]>,
}

/// What a build made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub root: [u8; DIGEST_BYTES],
    pub meta_hash: [u8; DIGEST_BYTES],
    pub size_total: u64,
    pub block_count: u32,
    pub files: usize,
    pub site_id: [u8; 16],
    pub container_id: [u8; 16],
    pub version: u64,
    /// The id of the publisher that signed it ([`Suite::publisher_id`]), when it is signed.
    pub signer: Option<[u8; KEY_BYTES]>,
}

/// Where one body went.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placed {
    input: usize,
    sha256: [u8; DIGEST_BYTES],
    block: u64,
    offset: u64,
    length: u64,
}

fn io_error(error: &std::io::Error) -> SdtError {
    SdtError::io(format!("the container could not be written: {error}"))
}

fn align_up(value: u64, to: u64) -> u64 {
    value.div_ceil(to) * to
}

/// Pads the shared block to a whole block and hands it on.
fn flush(shared: &mut Vec<u8>, next_block: &mut u64, block_bytes: usize, emit: &mut dyn FnMut(u64, &[u8]) -> Result<()>) -> Result<()> {
    if !shared.is_empty() {
        shared.resize(block_bytes, 0);
        emit(*next_block, shared)?;
        *next_block += 1;
        shared.clear();
    }
    Ok(())
}

/// Places the bodies (section 2.6). The small bodies, a quarter of a block or less, come first, in path order:
/// they go into the shared block back to back whatever their folder, and never cross a block boundary; the
/// shared block closes when the next small body does not fit. The large bodies come after them, in path order:
/// each starts at a block boundary and fills whole blocks, the last padded with zeros. So only the last shared
/// block, and the last block of each large body, is padded. `emit` gets every plain block, in order, exactly `B`
/// bytes. The rows come back in path order.
fn pack(inputs: &[Input], order: &[usize], suite: Suite, block_log2: u8, limits: &Limits, emit: &mut dyn FnMut(u64, &[u8]) -> Result<()>) -> Result<Vec<Placed>> {
    let block_bytes = 1usize << block_log2;
    let small_most = block_bytes / 4;
    let too_large = |input: &Input, length: usize| SdtError::too_large("entry-bytes", &format!("the file {}", input.path), length as u64, limits.entry_bytes);
    let mut placed = Vec::with_capacity(order.len());
    let mut shared: Vec<u8> = Vec::new();
    let mut next_block = 0u64;
    let mut large: Vec<usize> = Vec::new();
    for &index in order {
        let input = &inputs[index];
        if input.content.len()? > small_most as u64 {
            large.push(index);
            continue;
        }
        let bytes = input.content.read()?;
        if bytes.len() as u64 > limits.entry_bytes {
            return Err(too_large(input, bytes.len()));
        }
        if bytes.len() > small_most {
            return Err(SdtError::input("sdt-input-changed", format!("the file {} grew while it was packed", input.path)));
        }
        let sha256 = suite.digest(&[&bytes]);
        let length = bytes.len() as u64;
        if bytes.is_empty() {
            placed.push(Placed { input: index, sha256, block: 0, offset: 0, length: 0 });
        } else {
            if !shared.is_empty() && shared.len() + bytes.len() > block_bytes {
                flush(&mut shared, &mut next_block, block_bytes, emit)?;
            }
            placed.push(Placed { input: index, sha256, block: next_block, offset: shared.len() as u64, length });
            shared.extend_from_slice(&bytes);
        }
    }
    flush(&mut shared, &mut next_block, block_bytes, emit)?;
    for index in large {
        let input = &inputs[index];
        let bytes = input.content.read()?;
        if bytes.len() as u64 > limits.entry_bytes {
            return Err(too_large(input, bytes.len()));
        }
        if bytes.len() <= small_most {
            return Err(SdtError::input("sdt-input-changed", format!("the file {} shrank while it was packed", input.path)));
        }
        let sha256 = suite.digest(&[&bytes]);
        placed.push(Placed { input: index, sha256, block: next_block, offset: 0, length: bytes.len() as u64 });
        for chunk in bytes.chunks(block_bytes) {
            if chunk.len() == block_bytes {
                emit(next_block, chunk)?;
            } else {
                let mut last = chunk.to_vec();
                last.resize(block_bytes, 0);
                emit(next_block, &last)?;
            }
            next_block += 1;
        }
    }
    let mut rank = vec![0usize; inputs.len()];
    for (position, &index) in order.iter().enumerate() {
        rank[index] = position;
    }
    placed.sort_by_key(|place| rank[place.input]);
    Ok(placed)
}

/// Refuses what no container may hold, before a file is read.
fn check_inputs(build: &Build, inputs: &[Input], order: &[usize], limits: &Limits) -> Result<u64> {
    if !(MIN_BLOCK_LOG2..=MAX_BLOCK_LOG2).contains(&build.block_log2) {
        return Err(SdtError::input("sdt-input-block-log2", format!("block_log2 is {}, it must be from {MIN_BLOCK_LOG2} to {MAX_BLOCK_LOG2}", build.block_log2)));
    }
    if build.recipients.is_empty() || build.recipients.len() > MAX_SLOTS {
        return Err(SdtError::input("sdt-input-recipients", format!("a container needs from 1 to {MAX_SLOTS} key slots, this build has {}", build.recipients.len())));
    }
    if let Some(at) = build.recipients.iter().position(|recipient| recipient.public.len() != build.suite.slot_public_bytes()) {
        return Err(SdtError::key(
            "sdt-key-recipient",
            format!("the key of recipient {} is {} bytes, and a key of suite {} is {}: it is a key of another suite", at + 1, build.recipients[at].public.len(), build.suite.id(), build.suite.slot_public_bytes()),
        ));
    }
    if build.name.is_empty() || build.name.len() > 256 {
        return Err(SdtError::input("sdt-input-name", "the name of the page is from 1 to 256 bytes"));
    }
    if inputs.len() > limits.entries {
        return Err(SdtError::too_large("entries", "the number of files", inputs.len() as u64, limits.entries as u64));
    }
    let mut total = 0u64;
    let mut previous: Option<&str> = None;
    let mut folded = std::collections::HashMap::with_capacity(inputs.len());
    for &index in order {
        let input = &inputs[index];
        check_path(&input.path, limits.path_bytes)?;
        if let Some(name) = secret_name(&input.path) {
            if !build.allow.contains(&input.path) {
                return Err(SdtError::secret_name(&input.path, name.pattern()));
            }
        }
        if previous == Some(input.path.as_str()) {
            return Err(SdtError::reject(9, "sdt-reject-path-duplicate", format!("the path {} is there twice", input.path)));
        }
        previous = Some(&input.path);
        if let Some(other) = folded.insert(fold(&input.path), &input.path) {
            return Err(SdtError::reject(9, "sdt-reject-path-case", format!("the paths {other} and {} are one path on a disk that folds case", input.path)));
        }
        let length = input.content.len()?;
        if length > limits.entry_bytes {
            return Err(SdtError::too_large("entry-bytes", &format!("the file {}", input.path), length, limits.entry_bytes));
        }
        total = total.saturating_add(length);
    }
    if total > limits.container_bytes {
        return Err(SdtError::too_large("container-bytes", "the files together", total, limits.container_bytes));
    }
    Ok(total)
}

/// Writes the container to `out`, which must be empty and at its start.
///
/// # Errors
///
/// `sdt-too-large` for a cap, `sdt-secret-name` for a path that looks like a secret and is not named,
/// `sdt-input-*` for an input that cannot be built, `sdt-reject-*` for what a reader would refuse (a
/// duplicate path, a path with `..`, an entry that is no file), `sdt-input-changed` for a file that changed
/// while it was packed, `sdt-io` for a read or write that failed.
pub fn write<W: Write + Seek>(out: &mut W, build: &Build, keys: &Keys<'_>, inputs: &[Input], limits: &Limits, rng: &mut dyn Rng) -> Result<Written> {
    let suite = build.suite;
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    order.sort_by(|a, b| inputs[*a].path.as_bytes().cmp(inputs[*b].path.as_bytes()));
    check_inputs(build, inputs, &order, limits)?;

    // Pass 1: placement, the hash of every plain block, the manifest.
    let mut plain_hashes: Vec<[u8; DIGEST_BYTES]> = Vec::new();
    let placed = pack(inputs, &order, suite, build.block_log2, limits, &mut |_, plain| {
        plain_hashes.push(suite.digest(&[plain]));
        Ok(())
    })?;
    let block_count = u32::try_from(plain_hashes.len()).map_err(|_| SdtError::too_large("container-bytes", "the number of blocks", plain_hashes.len() as u64, u64::from(u32::MAX)))?;
    let mut rows: Vec<FileRow> = placed
        .iter()
        .map(|place| {
            let path = inputs[place.input].path.clone();
            FileRow {
                content_type: content_type(&path).to_string(),
                bodies: vec![Body { enc: Enc::Identity, block: place.block, offset: place.offset, length: place.length, sha256: place.sha256 }],
                etag: FileRow::etag_of(&place.sha256),
                hot: false,
                immutable: false,
                path,
            }
        })
        .collect();
    let mut declared = build.declared.clone();
    for runtime in &mut declared.runtimes {
        runtime.size = rows.iter().find(|row| row.path == runtime.src).and_then(FileRow::identity).map_or(0, |body| body.length);
    }
    app::check(&declared, &rows).map_err(|problem| SdtError::input(problem.code, problem.detail))?;
    for row in &mut rows {
        row.hot = declared.runtimes.iter().any(|runtime| runtime.src == row.path);
    }
    let has = |wanted: &str| rows.iter().any(|row| row.path == wanted);
    let manifest = Manifest {
        name: build.name.clone(),
        lang: build.lang.clone(),
        start_url: "/".to_string(),
        scope: "/".to_string(),
        site_id: build.site_id,
        container_id: build.container_id,
        version: build.version,
        built_at: build.built_at,
        generator: build.generator.clone(),
        base: "any".to_string(),
        entry: build.entry.clone().or_else(|| has("/index.html").then(|| "/index.html".to_string())),
        not_found: build.not_found.clone().or_else(|| has("/404.html").then(|| "/404.html".to_string())),
        index: if build.index.is_empty() { vec!["index.html".to_string()] } else { build.index.clone() },
        block_log2: build.block_log2,
        block_count,
        epoch: build.epoch,
        icons: Vec::new(),
        declared,
        files: rows,
    };
    let text = json::to_text(&manifest.to_json());
    if text.len() > limits.manifest_bytes {
        return Err(if limits.manifest_bytes >= HARD_MANIFEST_BYTES {
            SdtError::not_in_cut(
                "sdt-not-in-cut",
                format!("the manifest of {} files is {} bytes, the most this first version writes is {}: a manifest in several sealed pages is not in it (CUT.md)", manifest.files.len(), text.len(), limits.manifest_bytes),
            )
        } else {
            SdtError::too_large("manifest-bytes", "the manifest", text.len() as u64, limits.manifest_bytes as u64)
        });
    }
    let context = Context { site_id: build.site_id, container_id: build.container_id, version: build.version, block_log2: build.block_log2, block_count };
    let reread = manifest::from_json(&json::parse(text.as_bytes(), limits.manifest_bytes)?, &context, limits)?;
    if reread != manifest {
        return Err(SdtError::input("sdt-internal", "the manifest this build wrote does not read back as the one it meant"));
    }

    // The keys, and META.
    let file_key = suite.derive(keys.root, b"sdt1 file", &[&build.site_id, &build.epoch.to_le_bytes()])?;
    let meta_key = meta::meta_key(suite, &file_key, &build.container_id)?;
    let mut meta_bytes = meta::seal_page(suite, &meta_key, &build.container_id, KIND_MANIFEST, 0, text.as_bytes(), rng)?;
    for (number, body) in meta::table_pages(&plain_hashes).iter().enumerate() {
        let number = u32::try_from(number + 1).map_err(|_| SdtError::input("sdt-meta-page", "too many pages of the block table"))?;
        meta_bytes.extend_from_slice(&meta::seal_page(suite, &meta_key, &build.container_id, KIND_BLOCK_TABLE, number, body, rng)?);
    }
    let meta_hash = suite.digest(&[&meta_bytes]);

    // The layout: HEAD, META, TREE, DATA, FOOTER.
    let block_bytes = 1u64 << build.block_log2;
    let meta_off = head_bytes(suite, build.recipients.len()) as u64;
    let meta_len = u32::try_from(meta_bytes.len()).map_err(|_| SdtError::input("sdt-meta-page", "META is too large"))?;
    let tree_off = meta_off + u64::from(meta_len);
    let tree_len = u32::try_from(tree::stored_hashes(u64::from(block_count)) * DIGEST_BYTES as u64).map_err(|_| SdtError::input("sdt-tree", "the tree is too large"))?;
    let data_off = align_up(tree_off + u64::from(tree_len), 4096);
    let footer_off = data_off + u64::from(block_count) * (block_bytes + BLOCK_TAG_BYTES);
    let size_total = footer_off + footer_bytes(suite, keys.signer.is_some()) as u64;
    if size_total > limits.container_bytes {
        return Err(SdtError::too_large("container-bytes", "the container", size_total, limits.container_bytes));
    }

    // Pass 2: seal the blocks into DATA.
    out.seek(SeekFrom::Start(data_off)).map_err(|error| io_error(&error))?;
    let mut leaves: Vec<[u8; DIGEST_BYTES]> = Vec::with_capacity(plain_hashes.len());
    let again = pack(inputs, &order, suite, build.block_log2, limits, &mut |index, plain| {
        let wanted = usize::try_from(index).ok().and_then(|at| plain_hashes.get(at)).ok_or_else(|| SdtError::input("sdt-input-changed", "a file grew while it was packed"))?;
        let hash = suite.digest(&[plain]);
        if hash != *wanted {
            return Err(SdtError::input("sdt-input-changed", "a file changed while it was packed"));
        }
        let key = suite.derive(&file_key, b"sdt1 block", &[&hash])?;
        let sealed = suite.seal(&key, &[0u8; NONCE_BYTES], &[], plain)?;
        leaves.push(suite.leaf(&sealed));
        out.write_all(&sealed).map_err(|error| io_error(&error))
    })?;
    if again != placed || leaves.len() != plain_hashes.len() {
        return Err(SdtError::input("sdt-input-changed", "the files changed while they were packed"));
    }
    let levels = tree::levels(suite, leaves);
    let root = tree::root(suite, &levels);
    let tree_bytes = tree::to_bytes(&levels);
    if tree_bytes.len() != tree_len as usize {
        return Err(SdtError::input("sdt-internal", "the tree has another size than the layout said"));
    }

    // The rest: TREE, META, FOOTER, HEAD.
    out.seek(SeekFrom::Start(tree_off)).map_err(|error| io_error(&error))?;
    out.write_all(&tree_bytes).map_err(|error| io_error(&error))?;
    out.seek(SeekFrom::Start(meta_off)).map_err(|error| io_error(&error))?;
    out.write_all(&meta_bytes).map_err(|error| io_error(&error))?;
    let mut footer = Footer { root, meta_hash, version: build.version, container_id: build.container_id, site_id: build.site_id, signature: None };
    let mut signer = None;
    if let Some(seed) = keys.signer {
        let public = suite.signer_public(seed)?;
        let signature = suite.sign(seed, &footer.signed_message(), rng)?;
        signer = Some(suite.publisher_id(&public));
        footer.signature = Some((public, signature));
    }
    let footer_blob = footer.to_bytes(suite);
    if footer_blob.len() as u64 != size_total - footer_off {
        return Err(SdtError::input("sdt-internal", "the footer has another size than the layout said"));
    }
    out.seek(SeekFrom::Start(footer_off)).map_err(|error| io_error(&error))?;
    out.write_all(&footer_blob).map_err(|error| io_error(&error))?;
    let info = slot_info(&build.site_id, build.epoch);
    let mut slots = Vec::with_capacity(build.recipients.len());
    for recipient in &build.recipients {
        let wrap = suite.wrap_key(&recipient.public, &info, &file_key, rng)?;
        slots.push(Slot { kind: SlotKind::Hpke, flags: if recipient.for_bridge { SLOT_FOR_BRIDGE } else { 0 }, kid: Slot::kid_of(suite, &recipient.public), epoch: build.epoch, wrap });
    }
    let prelude = Prelude {
        major: MAJOR,
        minor: MINOR,
        crit: 0,
        site_id: build.site_id,
        container_id: build.container_id,
        suite: suite.id(),
        block_log2: build.block_log2,
        nslots: u16::try_from(slots.len()).unwrap_or(u16::MAX),
        meta_off,
        meta_len,
        tree_off,
        tree_len,
        data_off,
        block_count,
        size_total,
        footer_off,
    };
    out.seek(SeekFrom::Start(0)).map_err(|error| io_error(&error))?;
    out.write_all(&encode_head(&prelude, &slots)).map_err(|error| io_error(&error))?;
    out.flush().map_err(|error| io_error(&error))?;
    Ok(Written { root, meta_hash, size_total, block_count, files: manifest.files.len(), site_id: build.site_id, container_id: build.container_id, version: build.version, signer })
}

#[cfg(test)]
#[path = "writer_test.rs"]
mod tests;

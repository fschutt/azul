//! What the tests of the writer, the reader and the vectors share: fixed keys and ids, a writer that
//! needs no randomness, and a forger that puts another manifest into a container and seals it again, so
//! that a test can hand the reader a container that is well made and says something it must refuse.

use std::io::Cursor;

use azul_crypto::rng::testing::SeqRng;

use crate::{
    keys::{BridgeKey, OwnerKeys},
    limits::Limits,
    meta::{self, KIND_BLOCK_TABLE, KIND_MANIFEST},
    prelude::{decode_head, encode_head, slot_info, Footer},
    reader::{Container, OpenOptions},
    suite::Suite,
    writer::{write, Build, Input, Keys, Recipient, Written},
};

pub const SITE_ID: [u8; 16] = [0xa1; 16];
pub const CONTAINER_ID: [u8; 16] = [0xc1; 16];
pub const BUILT_AT: u64 = 1_700_000_000;

/// The keys of the fixtures: the owner's and the bridge's.
pub struct Keyset {
    pub owner: OwnerKeys,
    pub bridge: BridgeKey,
}

/// The keys of suite 1, which the vectors and most of the tests pin: a fixture, since the keys of this build are of suite 3.
pub fn keyset() -> Keyset {
    Keyset {
        owner: OwnerKeys::generate(Suite::V1, &mut SeqRng::counting(1, 96)).unwrap(),
        bridge: BridgeKey::generate(Suite::V1, &mut SeqRng::counting(101, 32)).unwrap(),
    }
}

/// The same secrets under suite 3.
pub fn keyset_v3() -> Keyset {
    Keyset {
        owner: OwnerKeys::generate(Suite::V3, &mut SeqRng::counting(1, 96)).unwrap(),
        bridge: BridgeKey::generate(Suite::V3, &mut SeqRng::counting(101, 32)).unwrap(),
    }
}

/// The keys of both suites: what a container does, it does under each of them.
pub fn both() -> [Keyset; 2] {
    [keyset(), keyset_v3()]
}

/// A source of random bytes that is the same on every run: for a vector, never for a real build.
pub fn rng() -> SeqRng {
    SeqRng::counting(7, 1 << 16)
}

pub fn build(keys: &Keyset) -> Build {
    let mut build = Build::new(keys.owner.suite, "A page", SITE_ID, CONTAINER_ID, 1, BUILT_AT);
    build.generator = "azlin-sdt fixture".to_string();
    build.recipients = vec![Recipient { public: keys.bridge.slot_public(), for_bridge: true }, Recipient { public: keys.owner.slot_public(), for_bridge: false }];
    build
}

pub fn inputs(files: &[(&str, Vec<u8>)]) -> Vec<Input> {
    files.iter().map(|(path, bytes)| Input { path: (*path).to_string(), content: Box::new(bytes.clone()) }).collect()
}

pub fn owned_inputs(files: Vec<(String, Vec<u8>)>) -> Vec<Input> {
    files.into_iter().map(|(path, bytes)| Input { path, content: Box::new(bytes) }).collect()
}

/// Writes a container with the fixed random source. `signed`: with the owner's signing key.
pub fn make(build: &Build, keys: &Keyset, inputs: &[Input], signed: bool, limits: &Limits) -> crate::Result<(Vec<u8>, Written)> {
    let secrets = Keys { root: &keys.owner.root, signer: signed.then_some(&*keys.owner.signing_seed) };
    let mut out = Cursor::new(Vec::new());
    let written = write(&mut out, build, &secrets, inputs, limits, &mut rng())?;
    Ok((out.into_inner(), written))
}

pub fn quick(keys: &Keyset, files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    make(&build(keys), keys, &inputs(files), true, &Limits::default()).unwrap().0
}

pub fn open_with(bytes: Vec<u8>, secret: &[u8; 32], options: &OpenOptions) -> crate::Result<Container<Vec<u8>>> {
    Container::open(bytes, secret, options)
}

pub fn open_bridge(bytes: Vec<u8>, keys: &Keyset) -> crate::Result<Container<Vec<u8>>> {
    open_with(bytes, &keys.bridge.slot_secret, &OpenOptions::default())
}

/// A body of `len` bytes that depends on `seed` and on nothing else.
pub fn pseudo(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// Puts the manifest `edit` makes of the old one into the container, seals META again, and lays the
/// container out again (HEAD, META, TREE, DATA, FOOTER). The blocks and the tree stay as they were; the
/// footer is signed again with the owner's key when it was signed before.
pub fn forge(bytes: &[u8], keys: &Keyset, edit: impl FnOnce(&str) -> String) -> Vec<u8> {
    let (mut prelude, slots) = decode_head(bytes).unwrap();
    let suite = Suite::from_id(prelude.suite).unwrap();
    let meta_old = &bytes[prelude.meta_off as usize..(prelude.meta_off + u64::from(prelude.meta_len)) as usize];
    let file_key = suite.unwrap_key(&keys.owner.slot_secret, &slot_info(&prelude.site_id, 0), &slots[1].wrap).unwrap();
    let meta_key = meta::meta_key(suite, &file_key, &prelude.container_id).unwrap();
    let opened = meta::open_region(suite, &meta_key, &prelude.container_id, meta_old, prelude.block_count, 1 << 21).unwrap();
    let text = edit(std::str::from_utf8(&opened.manifest).unwrap());
    let mut nonces = SeqRng::counting(200, 4096);
    let mut meta_new = meta::seal_page(suite, &meta_key, &prelude.container_id, KIND_MANIFEST, 0, text.as_bytes(), &mut nonces).unwrap();
    for (number, body) in meta::table_pages(&opened.block_hashes).iter().enumerate() {
        meta_new.extend_from_slice(&meta::seal_page(suite, &meta_key, &prelude.container_id, KIND_BLOCK_TABLE, number as u32 + 1, body, &mut nonces).unwrap());
    }
    let tree_bytes = bytes[prelude.tree_off as usize..(prelude.tree_off + u64::from(prelude.tree_len)) as usize].to_vec();
    let data_len = u64::from(prelude.block_count) * prelude.stored_block_bytes();
    let data = bytes[prelude.data_off as usize..(prelude.data_off + data_len) as usize].to_vec();
    let old_footer = Footer::from_bytes(suite, &bytes[prelude.footer_off as usize..]).unwrap();

    prelude.meta_len = meta_new.len() as u32;
    prelude.tree_off = prelude.meta_off + u64::from(prelude.meta_len);
    prelude.data_off = (prelude.tree_off + u64::from(prelude.tree_len)).div_ceil(4096) * 4096;
    prelude.footer_off = prelude.data_off + data_len;
    let mut footer = Footer { meta_hash: suite.digest(&[&meta_new]), signature: None, ..old_footer.clone() };
    if old_footer.signature.is_some() {
        let message = footer.signed_message();
        let public = suite.signer_public(&keys.owner.signing_seed).unwrap();
        let signature = suite.sign(&keys.owner.signing_seed, &message, &mut nonces).unwrap();
        footer.signature = Some((public, signature));
    }
    let footer_blob = footer.to_bytes(suite);
    prelude.size_total = prelude.footer_off + footer_blob.len() as u64;
    let mut out = encode_head(&prelude, &slots);
    out.extend_from_slice(&meta_new);
    out.extend_from_slice(&tree_bytes);
    out.resize(prelude.data_off as usize, 0);
    out.extend_from_slice(&data);
    out.extend_from_slice(&footer_blob);
    out
}

/// Replaces every `from` with `to` in the manifest, and insists that there was one.
pub fn forge_replace(bytes: &[u8], keys: &Keyset, from: &str, to: &str) -> Vec<u8> {
    forge(bytes, keys, |text| {
        assert!(text.contains(from), "the manifest has no {from:?}: {text}");
        text.replace(from, to)
    })
}

/// The manifest's JSON, to see what a test is forging.
pub fn manifest_text(bytes: &[u8], keys: &Keyset) -> String {
    let mut seen = String::new();
    let _ = forge(bytes, keys, |text| {
        seen = text.to_string();
        text.to_string()
    });
    seen
}

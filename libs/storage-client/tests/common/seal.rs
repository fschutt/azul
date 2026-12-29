//! The seal of a space, for tests: real sealed packs, and a list that says what is in each of them.
//!
//! How a pack is opened is the business of `azlin-content` and has its tests there. Here it only
//! counts who can: the devices that share one [`Seals`].

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use azlin_content::{
    pack::{PackBuilder, PackGeometry, Padding, SealKey, SealedPack},
    seal_chunk, CompressPolicy, KChunk, PackClass, StoredOnly,
};
use azlin_seams::{Epoch, Secret, SpaceId};

use super::person::Random;

#[derive(Clone, Default)]
pub struct Seals(Arc<Mutex<BTreeMap<Vec<u8>, Vec<u8>>>>);

impl Seals {
    /// A sealed pack with these bytes in it. Two packs of the same bytes are two packs.
    pub fn seal(&self, space: SpaceId, plain: &[u8]) -> SealedPack {
        let pack = sealed(space, plain);
        self.0
            .lock()
            .unwrap()
            .insert(pack.bytes().to_vec(), plain.to_vec());
        pack
    }

    pub fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        self.0.lock().unwrap().get(sealed).cloned()
    }
}

pub fn sealed(space: SpaceId, plain: &[u8]) -> SealedPack {
    let cut = KChunk::from_secret(Secret::from_bytes([3; 32]));
    let policy = CompressPolicy::plan();
    let (meta, blob) = seal_chunk(&space, &cut, plain, &StoredOnly, policy).unwrap();
    let key = SealKey {
        epoch: Epoch::new(1).unwrap(),
        key: Secret::from_bytes([4; 32]),
    };
    let geometry = PackGeometry::default();
    let mut pack = PackBuilder::new(space, PackClass::Content, key, geometry, Padding::None);
    pack.add(meta.id, &blob).unwrap();
    pack.finish(true, &mut Random).unwrap()
}

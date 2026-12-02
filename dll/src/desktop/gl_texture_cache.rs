//! Thread-local OpenGL texture cache for WebRender external images.
//!
//! Stores textures as `DocumentId -> ExternalImageId -> TextureEntry`, where callers derive
//! deterministic `ExternalImageId` values (from `(DomId, NodeId)` or `ImageRefHash`) so
//! WebRender's cached display lists remain valid across frames. Old textures are evicted once
//! their epoch falls behind. Uses `thread_local!` because OpenGL contexts are single-threaded.

use std::cell::RefCell;

use azul_core::{
    dom::{DomId, NodeId},
    gl::Texture,
    hit_test::DocumentId,
    resources::{Epoch, ExternalImageId},
    OrderedMap,
};

/// Packs `(DomId, NodeId)` into the cache's `ExternalImageId` keyspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TextureSlotKey {
    pub dom_id: DomId,
    pub node_id: NodeId,
}

impl TextureSlotKey {
    pub(crate) fn new(dom_id: DomId, node_id: NodeId) -> Self {
        Self { dom_id, node_id }
    }

    /// Generate a deterministic `ExternalImageId` from this key.
    /// The same DOM node always gets the same `ExternalImageId`.
    pub(crate) fn to_external_image_id(&self) -> ExternalImageId {
        let dom = self.dom_id.inner as u64;
        let node = self.node_id.index() as u64;
        debug_assert!(dom <= u32::MAX as u64, "DomId exceeds 32-bit range");
        debug_assert!(node <= u32::MAX as u64, "NodeId exceeds 32-bit range");
        // High 32 bits: dom_id, Low 32 bits: node_id
        let combined = (dom << 32) | (node & 0xFFFFFFFF);
        ExternalImageId { inner: combined }
    }
}

/// Computes a stable `ExternalImageId` for a background layer's callback frames.
/// Sets bit 63 to stay disjoint from counter-based image IDs and `(DomId, NodeId)` slot keys.
pub(crate) fn background_texture_id(slot: &azul_core::resources::BackgroundSlot) -> ExternalImageId {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    slot.hash(&mut hasher);
    ExternalImageId {
        inner: hasher.finish() | (1 << 63),
    }
}

/// Entry for a texture in the cache, tracking the texture and when it was last updated.
struct TextureEntry {
    texture: Texture,
    epoch: Epoch,
}

/// Storage for OpenGL textures, keyed directly by the `ExternalImageId` they expose
/// to WebRender.
type GlTextureStorage = OrderedMap<ExternalImageId, TextureEntry>;

thread_local! {
    static TEXTURE_CACHE: RefCell<Option<OrderedMap<DocumentId, GlTextureStorage>>> = RefCell::new(None);
}

/// Insert or update a texture for `(dom_id, node_id)`, returning its deterministic `ExternalImageId`.
pub fn insert_texture_for_node(
    document_id: DocumentId,
    dom_id: DomId,
    node_id: NodeId,
    epoch: Epoch,
    texture: Texture,
) -> ExternalImageId {
    let external_image_id = TextureSlotKey::new(dom_id, node_id).to_external_image_id();
    insert_texture_by_id(document_id, external_image_id, epoch, texture);
    external_image_id
}

/// Insert or update a texture under a caller-supplied `ExternalImageId` (e.g. from `ImageRefHash`).
pub fn insert_texture_by_id(
    document_id: DocumentId,
    external_image_id: ExternalImageId,
    epoch: Epoch,
    texture: Texture,
) {
    TEXTURE_CACHE.with(|cell| {
        let mut cache_opt = cell.borrow_mut();
        let cache = cache_opt.get_or_insert_with(OrderedMap::new);
        let document_storage = cache.entry(document_id).or_default();
        document_storage.insert(external_image_id, TextureEntry { texture, epoch });
    });
}

/// The texture under `external_image_id` is drawn by a display list sent at
/// `epoch`: it stays until [`remove_old_epochs`] finds no list of the last
/// two epochs drew it. Returns whether the cache holds such a texture.
pub fn keep_alive(
    document_id: &DocumentId,
    external_image_id: &ExternalImageId,
    epoch: Epoch,
) -> bool {
    TEXTURE_CACHE.with(|cell| {
        let mut cache_opt = cell.borrow_mut();
        let Some(entry) = cache_opt
            .as_mut()
            .and_then(|cache| cache.get_mut(document_id))
            .and_then(|storage| storage.get_mut(external_image_id))
        else {
            return false;
        };
        if entry.epoch < epoch {
            entry.epoch = epoch;
        }
        true
    })
}

/// Remove textures from epochs older than the previous epoch, retaining the current and
/// previous epochs for double-buffering safety.
pub fn remove_old_epochs(document_id: &DocumentId, current_epoch: Epoch) {
    TEXTURE_CACHE.with(|cell| {
        let mut cache_opt = cell.borrow_mut();
        let cache = match cache_opt.as_mut() {
            Some(c) => c,
            None => return,
        };

        let document_storage = match cache.get_mut(document_id) {
            Some(s) => s,
            None => return,
        };

        let current = current_epoch.into_u32();
        let min_epoch_to_keep = if current >= 2 {
            Epoch::from(current - 1)
        } else {
            Epoch::new()
        };

        let keys_to_remove: Vec<ExternalImageId> = document_storage
            .iter()
            .filter(|(_, entry)| entry.epoch < min_epoch_to_keep)
            .map(|(key, _)| *key)
            .collect();

        for key in keys_to_remove {
            document_storage.remove(&key);
        }
    });
}

/// Remove a specific texture from the cache by its (DomId, NodeId) slot.
pub fn remove_texture_for_node(
    document_id: &DocumentId,
    dom_id: DomId,
    node_id: NodeId,
) -> Option<()> {
    let external_image_id = TextureSlotKey::new(dom_id, node_id).to_external_image_id();
    remove_texture_by_id(document_id, &external_image_id)
}

/// Remove a specific texture from the cache by its `ExternalImageId`.
pub fn remove_texture_by_id(
    document_id: &DocumentId,
    external_image_id: &ExternalImageId,
) -> Option<()> {
    TEXTURE_CACHE.with(|cell| {
        let mut cache_opt = cell.borrow_mut();
        let cache = cache_opt.as_mut()?;
        let document_storage = cache.get_mut(document_id)?;
        document_storage.remove(external_image_id);
        Some(())
    })
}

/// Remove all textures for a document.
pub fn remove_document(document_id: &DocumentId) {
    TEXTURE_CACHE.with(|cell| {
        let mut cache_opt = cell.borrow_mut();
        if let Some(cache) = cache_opt.as_mut() {
            let _: Option<GlTextureStorage> = cache.remove(document_id);
        }
    });
}

/// Look up a texture by its `ExternalImageId`.
pub fn get_texture(external_image_id: &ExternalImageId) -> Option<(u32, (f32, f32))> {
    TEXTURE_CACHE.with(|cell| {
        let cache_opt = cell.borrow();
        let cache = cache_opt.as_ref()?;

        for (_doc_id, doc_storage) in cache.iter() {
            if let Some(entry) = doc_storage.get(external_image_id) {
                return Some((
                    entry.texture.texture_id,
                    (
                        entry.texture.size.width as f32,
                        entry.texture.size.height as f32,
                    ),
                ));
            }
        }

        None
    })
}

/// Clear the entire texture cache.
pub fn clear_all() {
    TEXTURE_CACHE.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

#[cfg(test)]
mod tests {
    use azul_core::resources::IdNamespace;

    use super::*;

    fn create_test_document_id(id: u32) -> DocumentId {
        DocumentId {
            namespace_id: IdNamespace(0),
            id,
        }
    }

    #[test]
    fn test_stable_external_image_id() {
        let key1 = TextureSlotKey::new(DomId { inner: 0 }, NodeId::new(1));
        let key2 = TextureSlotKey::new(DomId { inner: 0 }, NodeId::new(1));
        let key3 = TextureSlotKey::new(DomId { inner: 0 }, NodeId::new(2));

        assert_eq!(key1.to_external_image_id(), key2.to_external_image_id());
        assert_ne!(key1.to_external_image_id(), key3.to_external_image_id());
    }

    #[test]
    fn test_cache_operations_without_gl() {
        clear_all();

        let doc_id = create_test_document_id(1);
        let epoch = Epoch::new();

        remove_old_epochs(&doc_id, epoch);
        remove_document(&doc_id);

        let fake_ext_id = ExternalImageId { inner: 999 };
        assert!(get_texture(&fake_ext_id).is_none());
    }
}
